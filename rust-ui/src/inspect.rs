//! Only the Suggested view requests content verification. Keep it off the
//! scan path; a history page owns its completed results, including zero hits.
use super::*;
use dashao_huo::duplicates;

#[derive(Default)]
pub(super) struct DuplicateCheck {
    cancel: Option<Arc<AtomicBool>>,
    pub(super) error: Option<String>,
}
impl DuplicateCheck {
    pub(super) fn running(&self) -> bool {
        self.cancel.is_some()
    }
    pub(super) fn reset(&mut self) {
        if let Some(stop) = self.cancel.take() {
            stop.store(true, Ordering::Release);
        }
        self.error = None;
    }
}

impl Browser {
    pub(super) fn sync_duplicates(&mut self, cx: &mut Context<Self>) {
        if !self.page.filter.active(Filter::Advice(Advice::Suggested)) {
            self.duplicate_check.reset();
            return;
        }
        if self.page.status != Status::Ready
            || self.page.sample()
            || self.page.duplicates_checked()
            || !self.keep_loaded
            || self.keep_busy
            || self.cleanup.executing()
            || self.duplicate_check.running()
            || self.duplicate_check.error.is_some()
        {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.duplicate_check.cancel = Some(stop.clone());
        let root = self.page.path.clone();
        let worker = stop.clone();
        let keep = self.keep.clone();
        let job = cx
            .background_executor()
            .spawn(async move { duplicates::find(&root, &keep, &worker, |_, _| {}) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                // A cancelled scan can finish after a rescan of the same path.
                if !this
                    .duplicate_check
                    .cancel
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &stop))
                {
                    return;
                }
                this.duplicate_check.cancel = None;
                match result {
                    Ok(groups) => {
                        let mut conflict = false;
                        for group in &groups {
                            conflict |= this.basket.remember_group(group.iter());
                        }
                        this.page.apply_duplicates(&groups, &this.keep);
                        this.suggestions.apply(&mut this.page, &this.keep);
                        this.cursor = None;
                        this.locations.hovered = None;
                        let manual_conflict = conflict && this.basket.has_unresolved_conflict();
                        let source = this.active_selection_source();
                        let suspended = match source {
                            crate::flow::SelectionSource::Manual if manual_conflict => {
                                this.basket.conflicted_picks()
                            }
                            crate::flow::SelectionSource::Plan => {
                                this.flow_plan_suspended_conflicts()
                            }
                            _ => Vec::new(),
                        };
                        if !suspended.is_empty() {
                            // Async check finished after a preview may already
                            // be open: invalidate only the affected source's
                            // preview and name its suspended pick. The pick is
                            // kept (see Basket suspend semantics), never
                            // silently deleted or moved into the other source.
                            this.cleanup.reset();
                            this.notify_briefly(
                                crate::cleanup::suspended_conflict_notice(&suspended),
                                cx,
                            );
                        }
                    }
                    Err(reason) => this.duplicate_check.error = Some(reason),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
