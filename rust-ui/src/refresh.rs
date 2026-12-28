use super::*;
use dashao_huo::tr;

/// Snapshot refresh progress, stored as data so the text follows the current
/// language even after a switch.
enum RefreshStatus {
    Stopped,
    Waiting(usize),
    Updating {
        root: PathBuf,
        index: usize,
        total: usize,
    },
    Updated {
        updated: usize,
        errors: usize,
        total: usize,
    },
}

#[derive(Default)]
pub(super) struct Refresh {
    cancel: Option<Arc<AtomicBool>>,
    status: Option<RefreshStatus>,
}

impl Refresh {
    pub(super) fn running(&self) -> bool {
        self.cancel.is_some()
    }

    pub(super) fn stop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
            self.status = Some(RefreshStatus::Stopped);
        }
    }

    pub(super) fn summary(&self) -> String {
        match &self.status {
            None => tr!("暂无待更新的快照").to_owned(),
            Some(RefreshStatus::Stopped) => tr!("已停止后台更新").to_owned(),
            Some(RefreshStatus::Waiting(total)) => tr!("等待更新 {} 个磁盘快照", total),
            Some(RefreshStatus::Updating { root, index, total }) => {
                tr!("正在更新 {} · {}/{}", root.display(), index, total)
            }
            Some(RefreshStatus::Updated {
                updated,
                errors,
                total,
            }) => {
                let mut summary = tr!("已更新 {} 个磁盘快照", updated);
                if *errors > 0 {
                    summary.push_str(&tr!(" · {} 个失败", errors));
                }
                if updated + errors < *total {
                    summary.push_str(&tr!(" · 跳过 {} 个", *total - updated - errors));
                }
                summary
            }
        }
    }
}

impl Drop for Refresh {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Browser {
    pub(super) fn start_refresh(&mut self, cx: &mut Context<Self>) {
        if self.refresh.running() || self.cleanup.busy() || self.page.sample() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let jobs: Vec<_> = std::iter::once(&self.page)
            .chain(&self.cache)
            .filter(|p| p.status == Status::Ready && p.stats.source == scan::Source::Snapshot)
            .filter_map(|p| {
                let target = p.stats.refresh_target.as_ref()?;
                if p.path != target.root() || !seen.insert(p.path.clone()) {
                    return None;
                }
                let old = self.indexes.find(&p.path).map(|v| Arc::downgrade(&v));
                Some((target.clone(), old))
            })
            .collect();
        let total = jobs.len();
        if total == 0 {
            self.refresh.status = None;
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.refresh.cancel = Some(cancel.clone());
        self.refresh.status = Some(RefreshStatus::Waiting(total));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let mut updated = 0;
            let mut errors = 0;
            for (i, (target, old)) in jobs.into_iter().enumerate() {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let root = target.root().to_owned();
                let shown = root.clone();
                if this
                    .update(cx, |browser, cx| {
                        browser.refresh.status = Some(RefreshStatus::Updating {
                            root: shown,
                            index: i + 1,
                            total,
                        });
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                let token = cancel.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { scan::refresh_snapshot(&target, &token) })
                    .await;
                if cancel.load(Ordering::Acquire) {
                    cx.background_executor()
                        .spawn(async move { drop(result) })
                        .detach();
                    return;
                }
                if this
                    .update(cx, |browser, cx| {
                        match result {
                            Ok(Some(new)) => {
                                updated += 1;
                                // Keep the last reference until the worker can dispose of
                                // the old directory map. Never rebuild the displayed page.
                                let previous = old.as_ref().and_then(|weak| weak.upgrade());
                                if let Some(old) = old {
                                    browser.indexes.replace_if_current(&old, new.clone());
                                }
                                // The refreshed snapshot has its own
                                // generation; findings from the previous
                                // scan must not project from it.
                                browser.findings.remove(&root);
                                cx.background_executor()
                                    .spawn(async move { drop((previous, new)) })
                                    .detach();
                                for page in
                                    std::iter::once(&mut browser.page).chain(&mut browser.cache)
                                {
                                    if page.path == root {
                                        page.stats.refresh_target = None;
                                    }
                                }
                            }
                            Ok(None) => (),
                            Err(_) => errors += 1,
                        }
                        if i + 1 == total {
                            browser.refresh.cancel = None;
                            browser.refresh.status = Some(RefreshStatus::Updated {
                                updated,
                                errors,
                                total,
                            });
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }
}
