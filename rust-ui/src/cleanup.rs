use super::*;
use dashao_huo::tr;
use dashao_huo::{
    basket::Basket,
    duplicates,
    model::Entry,
    preflight::{self, Stamp},
    recycle,
};
use std::{
    fs::File,
    path::Path,
    sync::atomic::{AtomicU64, AtomicUsize},
};

#[derive(Default, PartialEq, Clone, Copy)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Ready,
    Running,
    Done,
}

#[derive(Default)]
struct Progress {
    index: AtomicUsize,
    shell: AtomicU64,
    stop: Arc<AtomicBool>,
}

/// Outcome of the per-item check or recycle step. Skipped items were never
/// touched (they failed the check or a later re-validation), while Failed and
/// Uncertain items were attempted; Uncertain means the shell reported an error
/// but the path is gone, so only the Recycle Bin can tell where it went.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Checked(Stamp),
    Recycled,
    Skipped(String),
    Failed(String),
    Uncertain(String),
}

#[derive(Default)]
pub struct Cleanup {
    pub phase: Phase,
    pub items: Arc<Vec<Entry>>,
    pub notes: Vec<Note>,
    pub message: Option<String>,
    pub reminders: Vec<String>,
    pub position: usize,
    pub percent: Option<u64>,
    /// The user explicitly confirmed the sensitive locations in this batch.
    pub sensitive_ack: bool,
    progress: Arc<Progress>,
}

impl Cleanup {
    pub fn idle(&self) -> bool {
        self.phase == Phase::Idle
    }
    pub fn executing(&self) -> bool {
        self.phase == Phase::Running
    }
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Running)
    }
    pub fn stop(&self) {
        self.progress.stop.store(true, Ordering::Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.progress.stop.load(Ordering::Relaxed)
    }
    pub fn reset(&mut self) {
        if self.executing() {
            return;
        }
        self.stop();
        *self = Self::default();
    }
    pub fn ready(&self) -> bool {
        self.phase == Phase::Ready
            && !self.stopped()
            && self.message.is_none()
            && !self.items.is_empty()
            && self.notes.len() == self.items.len()
            && self
                .notes
                .iter()
                .any(|note| matches!(note, Note::Checked(_)))
    }
    /// Number of items that passed the check and can be recycled when the user
    /// confirms. Items that are skipped are left alone instead of blocking the
    /// whole batch.
    pub fn executable(&self) -> usize {
        self.notes
            .iter()
            .filter(|note| matches!(note, Note::Checked(_)))
            .count()
    }
    /// Bytes the basket actually selected. `items` is the basket's
    /// deduplicated, outermost-only entry list, so parent/child pairs
    /// never double-count here.
    pub fn selected_bytes(&self) -> u64 {
        self.items
            .iter()
            .fold(0u64, |n, e| n.saturating_add(e.size))
    }
    pub fn checked_bytes(&self) -> u64 {
        self.items
            .iter()
            .zip(&self.notes)
            .filter(|(_, note)| matches!(note, Note::Checked(_)))
            .fold(0u64, |n, (e, _)| n.saturating_add(e.size))
    }
    pub fn skipped_count(&self) -> usize {
        self.items.len().saturating_sub(self.executable())
    }
    pub fn skipped_bytes(&self) -> u64 {
        self.selected_bytes().saturating_sub(self.checked_bytes())
    }
    /// Checked items that sit directly under a sensitive container (user
    /// profile, software directory, program data, performance logs).
    pub fn sensitive_count(&self) -> usize {
        self.items
            .iter()
            .enumerate()
            .filter(|(i, entry)| {
                matches!(self.notes.get(*i), Some(Note::Checked(_)))
                    && preflight::sensitive(&entry.path).is_some()
            })
            .count()
    }
    pub fn summary(&self) -> String {
        let total = self.items.len();
        let checked = self.executable();
        match self.phase {
            Phase::Idle => tr!("未选择项目").into(),
            Phase::Checking | Phase::Running if self.stopped() => tr!("正在停止…").into(),
            Phase::Checking => tr!("正在核对 {}/{}", self.position + 1, total),
            Phase::Ready if checked == total && checked > 0 && self.message.is_none() => {
                tr!("{} 项已通过检查", total)
            }
            Phase::Ready if checked > 0 && self.message.is_none() => {
                tr!("将回收 {} 项 · 跳过 {} 项", checked, total - checked)
            }
            Phase::Ready => tr!("通过 {} 项 · 暂不可回收 {} 项", checked, total - checked),
            Phase::Running => {
                let mut line = tr!("正在回收 {}/{}", self.position + 1, total);
                if let Some(p) = self.percent {
                    line.push_str(&format!(" · {p}%"));
                }
                line
            }
            Phase::Done => {
                let recycled = self
                    .notes
                    .iter()
                    .filter(|note| matches!(note, Note::Recycled))
                    .count();
                let uncertain = self
                    .notes
                    .iter()
                    .filter(|note| matches!(note, Note::Uncertain(_)))
                    .count();
                let remaining = total.saturating_sub(recycled + uncertain);
                if uncertain > 0 && remaining > 0 {
                    tr!(
                        "已完成，但有不确定项：已回收 {} 项 · 结果不确定 {} 项 · 未完成 {} 项",
                        recycled,
                        uncertain,
                        remaining
                    )
                } else if uncertain > 0 {
                    tr!(
                        "已完成，但有不确定项：已回收 {} 项 · 结果不确定 {} 项",
                        recycled,
                        uncertain
                    )
                } else {
                    tr!("已回收 {} 项 · 未完成 {} 项", recycled, remaining)
                }
            }
        }
    }
}

struct Reply {
    notes: Vec<Note>,
    message: Option<String>,
}

type ProgressReporter = Box<dyn Fn(u32, u32) + Send + Sync>;

/// Side effects of the cleanup worker, injected so the ordering and
/// cancellation rules in [`run`] can be exercised without touching the disk.
trait Hooks<H> {
    fn hold_survivors(&self, survivors: &[Vec<Entry>], stop: &AtomicBool) -> Result<H, String>;
    fn check_bin(&self, path: &Path) -> Result<(), String>;
    fn check(&self, entry: &Entry) -> Result<Stamp, String>;
    fn recheck(&self, entry: &Entry, stamp: &Stamp) -> Result<(), String>;
    fn recycle_one(
        &self,
        entry: &Entry,
        stop: Arc<AtomicBool>,
        progress: ProgressReporter,
    ) -> Result<(), String>;
    /// Whether the path is no longer present. Used to tell an ordinary failure
    /// (the item is still there) from an uncertain outcome after an error.
    fn gone(&self, path: &Path) -> bool;
    fn forget_volume(&self, path: &Path) -> bool;
}

fn run<H, K: Hooks<H>>(
    items: &[Entry],
    previous: Vec<Note>,
    survivors: Vec<Vec<Entry>>,
    job: Arc<Progress>,
    hooks: &K,
) -> Reply {
    let mut reply = Reply {
        notes: Vec::with_capacity(items.len()),
        message: None,
    };
    let execute = !previous.is_empty();
    let stop = &job.stop;
    let _held = match hooks.hold_survivors(&survivors, stop) {
        Ok(held) => held,
        Err(e) => {
            reply.message = Some(e);
            return reply;
        }
    };
    for (i, entry) in items.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        job.shell.store(0, Ordering::Relaxed);
        job.index.store(i, Ordering::Relaxed);
        let note = if execute {
            match previous.get(i) {
                // Items that were already skipped stay skipped, even when the
                // remaining ready items in the same batch are recycled.
                Some(Note::Skipped(message)) => Note::Skipped(message.clone()),
                Some(Note::Checked(stamp)) => {
                    if let Err(error) = hooks.recheck(entry, stamp) {
                        Note::Skipped(error)
                    } else {
                        let worker = job.clone();
                        match hooks.recycle_one(
                            entry,
                            stop.clone(),
                            Box::new(move |total, done| {
                                worker.shell.store(
                                    (u64::from(total) << 32) | u64::from(done),
                                    Ordering::Relaxed,
                                );
                            }),
                        ) {
                            // A successful shell call must also leave the path
                            // behind; if it is still there, treat it as failed.
                            Ok(()) if hooks.gone(&entry.path) => Note::Recycled,
                            Ok(()) => Note::Failed(
                                tr!("系统报告完成，但项目仍在原位置，请刷新后核对").into(),
                            ),
                            // An error after the path vanished is ambiguous: the
                            // shell may have recycled it before reporting an
                            // error, so only the Recycle Bin can confirm.
                            Err(error) if hooks.gone(&entry.path) => Note::Uncertain(error),
                            Err(error) => Note::Failed(error),
                        }
                    }
                }
                _ => Note::Skipped(tr!("请重新检查").into()),
            }
        } else {
            match hooks
                .check_bin(&entry.path)
                .and_then(|_| hooks.check(entry))
            {
                Ok(stamp) => Note::Checked(stamp),
                Err(error) => Note::Skipped(error),
            }
        };
        reply.notes.push(note);
    }
    if stop.load(Ordering::Relaxed) {
        reply.message = Some(tr!("已停止，未完成的项目不会继续处理。").into());
    }
    if execute {
        let mut volumes = std::collections::HashSet::new();
        let mut forget_failed = false;
        for (i, entry) in items.iter().enumerate().take(reply.notes.len()) {
            // Only attempted items can have changed the volume; skipped rows
            // (failed check/re-validation) never touched the disk.
            if !matches!(
                reply.notes[i],
                Note::Recycled | Note::Failed(_) | Note::Uncertain(_)
            ) {
                continue;
            }
            if volumes.insert(entry.path.ancestors().last()) && !hooks.forget_volume(&entry.path) {
                forget_failed = true;
            }
        }
        if forget_failed {
            let message = tr!("磁盘快照未能更新，请重新扫描。");
            reply.message = Some(match reply.message.take() {
                Some(previous) => format!("{previous} {message}"),
                None => message.into(),
            });
        }
    }
    reply
}

struct RealHooks {
    stop: Arc<AtomicBool>,
}

impl Hooks<Vec<File>> for RealHooks {
    fn hold_survivors(
        &self,
        survivors: &[Vec<Entry>],
        stop: &AtomicBool,
    ) -> Result<Vec<File>, String> {
        duplicates::hold_survivors(survivors, stop)
    }

    fn check_bin(&self, path: &Path) -> Result<(), String> {
        recycle::check_bin(path)
    }

    fn check(&self, entry: &Entry) -> Result<Stamp, String> {
        preflight::check(entry, &self.stop)
    }

    fn recheck(&self, entry: &Entry, stamp: &Stamp) -> Result<(), String> {
        preflight::recheck(entry, stamp, &self.stop)
    }

    fn recycle_one(
        &self,
        entry: &Entry,
        stop: Arc<AtomicBool>,
        progress: ProgressReporter,
    ) -> Result<(), String> {
        recycle::one(&entry.path, stop, progress)
    }

    fn gone(&self, path: &Path) -> bool {
        matches!(
            std::fs::symlink_metadata(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        )
    }

    fn forget_volume(&self, path: &Path) -> bool {
        scan::forget_volume(path)
    }
}

fn process(
    items: &[Entry],
    previous: Vec<Note>,
    survivors: Vec<Vec<Entry>>,
    job: Arc<Progress>,
) -> Reply {
    let hooks = RealHooks {
        stop: job.stop.clone(),
    };
    run(items, previous, survivors, job, &hooks)
}

/// Whether a stored Preview still belongs to the current selection source
/// and drive. A source switch (guide plan <-> file basket), drive switch or
/// manual takeover invalidates the old preview instead of submitting it
/// against another selection.
pub(crate) fn preview_binding_matches(
    stored_source: crate::flow::SelectionSource,
    stored_drive: Option<&Path>,
    live_source: crate::flow::SelectionSource,
    live_drive: Option<PathBuf>,
) -> bool {
    stored_source == live_source
        && stored_drive.is_none_or(|drive| live_drive.as_deref() == Some(drive))
}

/// The submitted/previewed item list must still match the live source
/// selection by path identity, size, kind, completeness and modified stamp.
/// A removed/undone item, a changed object or a different source snapshot
/// therefore cannot reuse an older Ready preview.
pub(crate) fn selection_matches_preview_items(items: &[Entry], selection: &Basket) -> bool {
    items.len() == selection.len()
        && items.iter().zip(selection.entries()).all(|(a, b)| {
            a.path == b.path
                && a.modified == b.modified
                && a.size == b.size
                && a.is_dir == b.is_dir
                && a.complete == b.complete
        })
}

/// Suspended picks that would delete every copy of a registered duplicate
/// group (see `Basket::has_unresolved_conflict`). Empty when no unresolved
/// conflict is known. The basket already excludes these from `entries()`,
/// but every preview build and final submission must still refuse while
/// this is non-empty: a preview snapshot taken before an async duplicate
/// check registered the group must never be submitted from.
pub(crate) fn suspended_conflict_picks(basket: &Basket) -> Vec<Entry> {
    if basket.has_unresolved_conflict() {
        basket.conflicted_picks()
    } else {
        Vec::new()
    }
}

/// User notice for a suspended-conflict refusal: names the suspended
/// selection(s), states that the pick was kept (not silently deleted) and
/// the old preview is invalid, and how to resolve it. Resolving (unchecking
/// the suspended pick) rebuilds and rechecks a fresh preview through
/// `selection_changed`, which must then be confirmed again.
pub(crate) fn suspended_conflict_notice(picks: &[Entry]) -> String {
    let names = picks
        .iter()
        .map(|e| {
            if e.name.is_empty() {
                e.path.display().to_string()
            } else {
                e.name.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("、");
    tr!(
        "{} 的勾选会删除整组相同副本，已暂停提交且旧预览已失效（勾选未被删除）。请取消对应勾选后重新检查，至少保留一份。",
        names
    )
}

/// Paths the user explicitly kept in the active walk ("留在原处"). Only an
/// explicit user `Choice::Keep` counts: groups merely excluded or reordered
/// by AI advice are not user keep decisions and stay on the ordinary path.
pub(crate) fn kept_paths(tour: &crate::proactive::Tour) -> Vec<PathBuf> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for group in &tour.groups {
        for entry in &group.items {
            if tour.item_kept(group, entry) && !kept.contains(&entry.path) {
                kept.push(entry.path.clone());
            }
        }
    }
    kept
}

/// Union of explicit user keeps across every drive's tour, so switching
/// drives or pausing a walk never drops a kept item's guard over the
/// still-global cleanup basket.
pub(crate) fn all_kept_paths<'a>(
    tours: impl Iterator<Item = &'a crate::proactive::Tour>,
) -> Vec<PathBuf> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for tour in tours {
        for path in kept_paths(tour) {
            if !kept.contains(&path) {
                kept.push(path);
            }
        }
    }
    kept
}

/// Remove basket picks that would put an explicitly kept item itself, a
/// parent covering it, or content inside a kept folder into the effective
/// cleanup selection. Unrelated manual picks stay untouched; suspended
/// duplicate-conflict picks are checked too so a kept child cannot be
/// covered by a hidden conflict pick. Whenever anything is removed the old
/// cleanup preview/confirmation is reset, so callers rebuild and recheck a
/// fresh preview from the returned basket instead of submitting a stale one.
pub(crate) fn prune_kept_conflicts(
    basket: &mut Basket,
    cleanup: &mut Cleanup,
    kept: &[PathBuf],
) -> Vec<PathBuf> {
    if kept.is_empty() {
        return Vec::new();
    }
    let mut removed: Vec<PathBuf> = Vec::new();
    loop {
        let mut hit: Option<PathBuf> = None;
        for entry in basket
            .entries()
            .iter()
            .chain(basket.conflicted_picks().iter())
        {
            let conflicts = kept.iter().any(|path| {
                crate::proactive::under_root(path, &entry.path)
                    || crate::proactive::under_root(&entry.path, path)
            });
            if conflicts {
                hit = Some(entry.path.clone());
                break;
            }
        }
        let Some(path) = hit else { break };
        if removed.iter().any(|prior| prior == &path) {
            break;
        }
        basket.remove(&path);
        removed.push(path);
    }
    if !removed.is_empty() {
        // A confirmation already running cannot be rewound, but stopping its
        // token prevents remaining stale items from being processed; a
        // preview/checking or ready state is reset and must be rechecked.
        cleanup.stop();
        cleanup.reset();
    }
    removed
}

/// Clear explanation for a keep-guard removal: states why the covering
/// picks could not enter cleanup and that unrelated picks were not changed.
pub(crate) fn kept_guard_notice(removed: &[PathBuf]) -> String {
    tr!(
        "已保留的项目及其上级目录不会进入清理；已移除覆盖它的 {} 项勾选，其他勾选保持不变。",
        removed.len()
    )
}

impl Browser {
    pub fn selection_changed(&mut self, cx: &mut Context<Self>) {
        let kept = all_kept_paths(self.tours.values());
        let removed = prune_kept_conflicts(&mut self.basket, &mut self.cleanup, &kept);
        let removed_plan = self.explicit_plan.prune_kept(&kept);
        let removed_rows = self.flow_prune_plan_against_current();
        if !removed.is_empty() {
            self.notify_briefly(kept_guard_notice(&removed), cx);
        } else if !removed_plan.is_empty() {
            self.notify_briefly(
                tr!(
                    "已保留的项目已移出清理方案（{} 项），其他选择保持不变。",
                    removed_plan.len()
                )
                .to_owned(),
                cx,
            );
        } else if removed_rows {
            self.notify_briefly(tr!("项目已变化，已移出清理方案").to_owned(), cx);
        }
        self.cleanup.reset();
        if self.panel_target && self.panel == Some(Panel::Preview) {
            self.begin_cleanup(false, cx);
        }
    }
    pub fn begin_cleanup(&mut self, execute: bool, cx: &mut Context<Self>) {
        if self.page.sample() || self.cleanup.busy() {
            return;
        }
        if self.panel_target
            && self.panel == Some(Panel::Preview)
            && !preview_binding_matches(
                self.preview_source,
                self.preview_drive.as_deref(),
                self.view_selection_source(),
                self.current_drive_root(),
            )
        {
            if !self.cleanup.executing() {
                self.cleanup.reset();
            }
            return;
        }
        // Keep guard at both preview-build and submission boundaries: a
        // manual re-pick after an explicit Keep (or a stale preview that
        // predates it) can never put the kept item / its covering parent
        // into a submittable preview. The same guard applies to the
        // independent explicit-plan snapshot. Removed picks invalidate the
        // old preview; an execute attempt stops here and must preview again.
        let kept = all_kept_paths(self.tours.values());
        if !kept.is_empty() {
            let removed = prune_kept_conflicts(&mut self.basket, &mut self.cleanup, &kept);
            let removed_plan = self.explicit_plan.prune_kept(&kept);
            if !removed.is_empty() || !removed_plan.is_empty() {
                if !removed.is_empty() {
                    self.notify_briefly(kept_guard_notice(&removed), cx);
                } else {
                    self.notify_briefly(
                        tr!(
                            "已保留的项目已移出清理方案（{} 项），其他选择保持不变。",
                            removed_plan.len()
                        )
                        .to_owned(),
                        cx,
                    );
                }
                if execute {
                    return;
                }
            }
        }
        if self.flow_prune_plan_against_current() {
            self.cleanup.reset();
            self.notify_briefly(tr!("项目已变化，请重新预览").to_owned(), cx);
            if execute {
                return;
            }
        }
        // F1 guard: while a duplicate-group conflict is known, neither
        // build a (submittable) preview nor execute a submission. This
        // covers a preview opened before the async duplicate check
        // suspended a pick (`inspect` also resets + notifies there), the
        // retry/recheck button, the recycle-confirm button, and the
        // selection-changed rebuild. The suspended pick stays in the
        // basket (never auto-deleted, last copy never recyclable); the
        // old preview is invalidated and the user is told which selection
        // is suspended and to uncheck it, after which a fresh preview is
        // rebuilt/rechecked and must be confirmed again (the execute
        // path's items-vs-selection match below remains as a second line).
        let selection = self.flow_selection_basket_for(self.preview_source);
        let suspended = suspended_conflict_picks(&selection);
        if !suspended.is_empty() {
            self.cleanup.reset();
            self.notify_briefly(suspended_conflict_notice(&suspended), cx);
            return;
        }
        if selection.is_empty() || !self.keep_loaded || self.keep_busy {
            return;
        }
        if execute
            && (!self.cleanup.ready()
                || !self.panel_target
                || self.panel != Some(Panel::Preview)
                || !preview_binding_matches(
                    self.preview_source,
                    self.preview_drive.as_deref(),
                    self.view_selection_source(),
                    self.current_drive_root(),
                )
                || !selection_matches_preview_items(self.cleanup.items.as_slice(), &selection)
                // Sensitive locations require an explicit confirmation step
                // before the recycle button becomes available.
                || (self.cleanup.sensitive_count() > 0 && !self.cleanup.sensitive_ack))
        {
            return;
        }
        self.ai.stop();
        self.refresh.stop();
        self.prefs.start_allowed = false;
        self.jump = None;
        self.duplicate_check.reset();
        let items = Arc::new(selection.entries().to_vec());
        let survivors = selection.survivors();
        let previous = if execute {
            std::mem::take(&mut self.cleanup.notes)
        } else {
            vec![]
        };
        let job = Arc::new(Progress::default());
        self.cleanup = Cleanup {
            phase: if execute {
                Phase::Running
            } else {
                Phase::Checking
            },
            items: items.clone(),
            progress: job.clone(),
            ..Default::default()
        };
        if !execute {
            self.start_reminders(cx);
        }
        let baseline = if execute {
            // 回收记录身份基线钩子：在系统回收开始前启动回收站现有承载
            // 路径快照；工作线程先等基线枚举完成，再执行任何删除。
            Some(self.recovery_start_cleanup_baseline())
        } else {
            None
        };
        let (tx, rx) = mpsc::channel();
        let worker = job.clone();
        std::thread::spawn(move || {
            if let Some(baseline) = baseline {
                baseline.wait();
            }
            let _ = tx.send(process(&items, previous, survivors, worker));
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(75))
                    .await;
                let done = this
                    .update_in(cx, |this, window, cx| {
                        let state = &mut this.cleanup;
                        if !Arc::ptr_eq(&job, &state.progress) {
                            return true;
                        }
                        let reply = match rx.try_recv() {
                            Ok(reply) => reply,
                            Err(mpsc::TryRecvError::Disconnected) => Reply {
                                notes: vec![],
                                message: Some(tr!("任务意外中断，请刷新并核对实际文件。").into()),
                            },
                            Err(mpsc::TryRecvError::Empty) => {
                                let index = job.index.load(Ordering::Relaxed);
                                let work = job.shell.load(Ordering::Relaxed);
                                let total = work >> 32;
                                let percent = (total != 0)
                                    .then(|| ((work & 0xffff_ffff).min(total) * 100) / total);
                                if (index, percent) != (state.position, state.percent) {
                                    state.position = index;
                                    state.percent = percent;
                                    cx.notify();
                                }
                                return false;
                            }
                        };
                        state.notes = reply.notes;
                        state.message = reply.message;
                        state.phase = if execute { Phase::Done } else { Phase::Ready };
                        if execute {
                            this.finish_cleanup(cx);
                        }
                        // The confirm / stop / retry buttons replace each other as
                        // the job advances; move focus to the button that now exists.
                        if this.panel == Some(Panel::Preview) && this.panel_target {
                            this.pending_focus = Some(if execute {
                                "dismiss-job"
                            } else if this.cleanup.ready() {
                                if this.cleanup.sensitive_count() > 0 && !this.cleanup.sensitive_ack
                                {
                                    "sensitive-ack"
                                } else {
                                    "recycle-confirm"
                                }
                            } else {
                                "retry-plan"
                            });
                        }
                        // The window close was deferred while the shell job ran;
                        // close it now that the result is persisted in memory.
                        let close = execute && this.close_when_idle;
                        cx.notify();
                        if close {
                            window.remove_window();
                        }
                        true
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
        if self.panel == Some(Panel::Preview) && self.panel_target {
            self.pending_focus = Some(if execute { "stop-job" } else { "close" });
        }
        cx.notify();
    }

    fn finish_cleanup(&mut self, cx: &mut Context<Self>) {
        if self
            .cleanup
            .notes
            .iter()
            .any(|note| matches!(note, Note::Uncertain(_) | Note::Failed(_)))
        {
            crate::diagnostics::record(crate::diagnostics::Fault::Recycle);
        }
        if self.wants_bin_stats(self.panel) {
            self.refresh_bin(cx);
        }
        let mut refresh = false;
        let mut volumes = std::collections::HashSet::new();
        let mut parent = self.page.path.clone();
        self.close_question();
        for (i, entry) in self.cleanup.items.iter().enumerate() {
            let note = self.cleanup.notes.get(i);
            let resolved = matches!(
                note,
                Some(Note::Recycled | Note::Uncertain(_) | Note::Failed(_))
            );
            // The item left its original path when it was recycled or when an
            // error was followed by the path vanishing; either way the choice
            // must not survive in the basket.
            if matches!(note, Some(Note::Recycled | Note::Uncertain(_))) {
                self.basket.invalidate(&entry.path);
                self.explicit_plan.invalidate_under(&entry.path);
                if parent.starts_with(&entry.path) {
                    parent = entry.path.parent().unwrap_or(&parent).to_owned();
                }
            }
            if !resolved {
                // Skipped rows were never touched; their branch and the
                // Recycle Bin on that volume are still current.
                continue;
            }
            // A Shell error may still have changed part of the subtree.
            // Re-read affected branches even when final confirmation was lost.
            self.suggestions.invalidate(&entry.path);
            self.tours.remove(&self.tour_drive_root(&entry.path));
            self.ai.invalidate(&entry.path);
            self.indexes.changed(&entry.path);
            for page in &self.cache {
                if scan::overlaps(&page.path, &entry.path) {
                    self.scans.cancel(&page.path);
                }
            }
            self.cache.retain(|p| !scan::overlaps(&p.path, &entry.path));
            // Field-disjoint inline form: this loop immutably borrows
            // `cleanup.items`, so a whole-`self` helper cannot run here.
            let cancelled = self.preloads.drop_overlapping(&entry.path);
            if !cancelled.is_empty() {
                self.cache.retain(|p| !cancelled.contains(&p.path));
            }
            refresh |= scan::overlaps(&self.page.path, &entry.path);
            if let Some(root) = entry.path.ancestors().last() {
                volumes.insert(root.to_owned());
            }
        }
        for root in volumes {
            let bin = root.join("$Recycle.Bin");
            self.ai.invalidate(&bin);
            self.indexes.changed(&bin);
            for page in &self.cache {
                if scan::overlaps(&page.path, &bin) {
                    self.scans.cancel(&page.path);
                }
            }
            self.cache.retain(|p| !scan::overlaps(&p.path, &bin));
            self.drop_preloads_overlapping(&bin);
            refresh |= scan::overlaps(&self.page.path, &bin);
        }
        self.preview_page = 0;
        if refresh {
            self.cancel(cx);
            if matches!(self.panel, Some(Panel::Item(_))) {
                self.panel = None;
                self.panel_target = false;
            }
            let mut next = Page::new(parent);
            if next.path == self.page.path {
                next.offset = self.scroll.0.borrow().base_handle.offset().y.into();
            }
            next.query = self.page.query.clone();
            next.filter = self.page.filter;
            next.sort = self.page.sort;
            next.ascending = self.page.ascending;
            self.page = next;
            self.locations.hovered = None;
            self.page_id = self.page_id.wrapping_add(1);
            let full_reload = self.indexes.find(&self.page.path).is_none();
            self.load(full_reload, cx);
        }
        // 回收后记录钩子：仅把已确认回收（Note::Recycled）的项写入本机
        // 回收记录（原路径/容量/时刻），供回收记录页单项还原。不确定项
        // 不记，只保留在清理结果与系统回收站明细中核对。记录失败不
        // 影响本次清理结果（回收岗内部提示）。
        let recycled: Vec<crate::recovery::NewRecord> = self
            .cleanup
            .items
            .iter()
            .zip(self.cleanup.notes.iter())
            .filter(|(_, note)| matches!(note, Note::Recycled))
            .map(|(entry, _)| crate::recovery::NewRecord {
                original_path: entry.path.clone(),
                name: entry.name.clone(),
                is_dir: entry.is_dir,
                size: entry.size,
                size_complete: entry.complete,
            })
            .collect();
        // Confirmed cleanup success: recheck surviving explicit-plan
        // identities so anything replaced/past its snapshot cannot stay
        // silently submittable after the batch completes.
        let _ = self.flow_prune_plan_against_current();
        self.recovery_absorb_recycled(recycled, cx);
        self.schedule_preloads(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Cleanup, Hooks, Note, Phase, Progress, ProgressReporter, kept_paths, prune_kept_conflicts,
        run, suspended_conflict_notice, suspended_conflict_picks,
    };
    use dashao_huo::model::{Advice, Entry, Kind};
    use dashao_huo::preflight::{self, Stamp};
    use std::{
        cell::RefCell,
        collections::{HashMap, HashSet},
        fs,
        path::{Path, PathBuf},
        sync::{
            Arc, OnceLock,
            atomic::{AtomicBool, Ordering},
        },
    };

    const STOPPED: &str = "已停止，未完成的项目不会继续处理。";
    const RECHECK_NEEDED: &str = "请重新检查";
    const SNAPSHOT_STALE: &str = "磁盘快照未能更新，请重新扫描。";
    const STILL_PRESENT: &str = "系统报告完成，但项目仍在原位置，请刷新后核对";

    fn job() -> Arc<Progress> {
        Arc::new(Progress::default())
    }

    fn entry(path: &str) -> Entry {
        Entry {
            path: PathBuf::from(path),
            name: Path::new(path)
                .file_name()
                .expect("test path has a file name")
                .to_string_lossy()
                .into_owned(),
            is_dir: true,
            size: 0,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }

    fn sample_items() -> Vec<Entry> {
        vec![
            entry(r"D:\data\a"),
            entry(r"D:\data\b"),
            entry(r"D:\data\c"),
        ]
    }

    fn checked(count: usize) -> Vec<Note> {
        (0..count).map(|_| Note::Checked(stamp())).collect()
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    // Stamp values cannot be constructed outside preflight, so the tests
    // reuse one real stamp taken from a throwaway file in the temp directory.
    fn stamp() -> Stamp {
        static SAMPLE: OnceLock<Stamp> = OnceLock::new();
        SAMPLE
            .get_or_init(|| {
                let path = std::env::temp_dir().join(format!(
                    "dashao-huo-cleanup-test-{}.txt",
                    std::process::id()
                ));
                fs::write(&path, b"stamp").expect("write stamp sample");
                let metadata = fs::metadata(&path).expect("stat stamp sample");
                let sample = Entry {
                    path: path.clone(),
                    name: "stamp-sample.txt".into(),
                    is_dir: false,
                    size: 5,
                    complete: true,
                    modified: metadata.modified().ok(),
                    kind: Kind::Other,
                    advice: Advice::Review,
                };
                let result = preflight::check(&sample, &AtomicBool::new(false))
                    .expect("temp sample passes preflight check");
                let _ = fs::remove_file(&path);
                result
            })
            .clone()
    }

    struct Mock {
        job: Arc<Progress>,
        stamp: Stamp,
        log: RefCell<Vec<String>>,
        hold_error: RefCell<Option<String>>,
        check_bin_errors: RefCell<HashMap<PathBuf, String>>,
        check_errors: RefCell<HashMap<PathBuf, String>>,
        recheck_errors: RefCell<HashMap<PathBuf, String>>,
        recycle_errors: RefCell<HashMap<PathBuf, String>>,
        forget_results: RefCell<HashMap<PathBuf, bool>>,
        progress: RefCell<HashMap<PathBuf, (u32, u32)>>,
        stop_on_recycle: RefCell<Option<PathBuf>>,
        still_present: RefCell<HashSet<PathBuf>>,
    }

    impl Mock {
        fn new(job: Arc<Progress>, stamp: Stamp) -> Self {
            Self {
                job,
                stamp,
                log: RefCell::new(Vec::new()),
                hold_error: RefCell::new(None),
                check_bin_errors: RefCell::new(HashMap::new()),
                check_errors: RefCell::new(HashMap::new()),
                recheck_errors: RefCell::new(HashMap::new()),
                recycle_errors: RefCell::new(HashMap::new()),
                forget_results: RefCell::new(HashMap::new()),
                progress: RefCell::new(HashMap::new()),
                stop_on_recycle: RefCell::new(None),
                still_present: RefCell::new(HashSet::new()),
            }
        }

        fn record(&self, event: String) {
            self.log.borrow_mut().push(event);
        }

        fn events(&self) -> Vec<String> {
            self.log.borrow().clone()
        }

        fn calls(&self, prefix: &str) -> Vec<String> {
            self.events()
                .into_iter()
                .filter(|event| event.starts_with(prefix))
                .collect()
        }

        fn fail_check_bin(&self, path: &str, error: &str) {
            self.check_bin_errors
                .borrow_mut()
                .insert(PathBuf::from(path), error.to_owned());
        }

        fn fail_check(&self, path: &str, error: &str) {
            self.check_errors
                .borrow_mut()
                .insert(PathBuf::from(path), error.to_owned());
        }

        fn fail_recheck(&self, path: &str, error: &str) {
            self.recheck_errors
                .borrow_mut()
                .insert(PathBuf::from(path), error.to_owned());
        }

        fn fail_recycle(&self, path: &str, error: &str) {
            self.recycle_errors
                .borrow_mut()
                .insert(PathBuf::from(path), error.to_owned());
        }

        fn fail_forget(&self, path: &str) {
            self.forget_results
                .borrow_mut()
                .insert(PathBuf::from(path), false);
        }

        fn stop_on_recycle(&self, path: &str) {
            *self.stop_on_recycle.borrow_mut() = Some(PathBuf::from(path));
        }

        fn report_progress(&self, path: &str, total: u32, done: u32) {
            self.progress
                .borrow_mut()
                .insert(PathBuf::from(path), (total, done));
        }

        /// Simulate a path that is still on disk after the shell call.
        fn still_present(&self, path: &str) {
            self.still_present.borrow_mut().insert(PathBuf::from(path));
        }
    }

    impl Hooks<()> for Mock {
        fn hold_survivors(
            &self,
            _survivors: &[Vec<Entry>],
            _stop: &AtomicBool,
        ) -> Result<(), String> {
            self.record("hold".into());
            match self.hold_error.borrow().clone() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }

        fn check_bin(&self, path: &Path) -> Result<(), String> {
            self.record(format!("check_bin:{}", path.display()));
            match self.check_bin_errors.borrow().get(path) {
                Some(error) => Err(error.clone()),
                None => Ok(()),
            }
        }

        fn check(&self, entry: &Entry) -> Result<Stamp, String> {
            self.record(format!("check:{}", entry.path.display()));
            match self.check_errors.borrow().get(&entry.path) {
                Some(error) => Err(error.clone()),
                None => Ok(self.stamp.clone()),
            }
        }

        fn recheck(&self, entry: &Entry, _stamp: &Stamp) -> Result<(), String> {
            self.record(format!("recheck:{}", entry.path.display()));
            match self.recheck_errors.borrow().get(&entry.path) {
                Some(error) => Err(error.clone()),
                None => Ok(()),
            }
        }

        fn recycle_one(
            &self,
            entry: &Entry,
            stop: Arc<AtomicBool>,
            progress: ProgressReporter,
        ) -> Result<(), String> {
            let index = self.job.index.load(Ordering::Relaxed);
            self.record(format!("recycle:{}@{index}", entry.path.display()));
            if let Some((total, done)) = self.progress.borrow().get(&entry.path).copied() {
                progress(total, done);
            }
            if self.stop_on_recycle.borrow().as_ref() == Some(&entry.path) {
                stop.store(true, Ordering::Relaxed);
            }
            match self.recycle_errors.borrow().get(&entry.path) {
                Some(error) => Err(error.clone()),
                None => Ok(()),
            }
        }

        fn gone(&self, path: &Path) -> bool {
            !self.still_present.borrow().contains(path)
        }

        fn forget_volume(&self, path: &Path) -> bool {
            self.record(format!("forget:{}", path.display()));
            self.forget_results
                .borrow()
                .get(path)
                .copied()
                .unwrap_or(true)
        }
    }

    fn cleanup(phase: Phase, items: Vec<Entry>, notes: Vec<Note>) -> Cleanup {
        Cleanup {
            phase,
            items: Arc::new(items),
            notes,
            message: None,
            reminders: Vec::new(),
            position: 0,
            percent: None,
            sensitive_ack: false,
            progress: Arc::new(Progress::default()),
        }
    }

    #[core::prelude::v1::test]
    fn conflict_after_preview_invalidates_old_preview_until_resolved_and_rechecked() {
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;
        let sized = |path: &str, size: u64, is_dir: bool| {
            let mut e = entry(path);
            e.size = size;
            e.is_dir = is_dir;
            e
        };
        let keep = KeepList::default();
        let u1 = sized(r"D:\Videos\movie.mkv", 400, false);
        let p = sized(r"D:\Downloads", 230, true);
        let i1 = sized(r"D:\Downloads\setup.zip", 100, false);
        let i2 = sized(r"D:\Downloads\old\setup.zip", 100, false);
        let mut basket = Basket::default();
        basket.toggle(&u1, &keep);
        basket.toggle(&p, &keep);
        assert_eq!(basket.bytes(), 630);
        // Preview snapshot built before the async duplicate check runs.
        let stale_paths: Vec<PathBuf> = basket.entries().iter().map(|e| e.path.clone()).collect();
        let mut preview = cleanup(
            Phase::Ready,
            basket.entries().to_vec(),
            checked(stale_paths.len()),
        );
        assert!(preview.ready());
        // Async inspect registers the group: the covering parent pick is
        // suspended (kept, never silently deleted) and the guard in
        // `begin_cleanup` refuses both rebuild and submission.
        assert!(basket.remember_group([&i1, &i2].into_iter()));
        let suspended = suspended_conflict_picks(&basket);
        assert_eq!(suspended.len(), 1);
        assert_eq!(suspended[0].path, p.path);
        let notice = suspended_conflict_notice(&suspended);
        assert!(notice.contains("Downloads"), "{notice}");
        assert!(notice.contains("至少保留一份"), "{notice}");
        preview.reset(); // the guard's invalidation of the old preview
        assert!(!preview.ready() && preview.items.is_empty());
        assert!(basket.contains(&p.path), "parent pick must not be deleted");
        assert!(!basket.entries().iter().any(|e| e.path == p.path));
        // The stale snapshot no longer matches the actual selection, so
        // the execute path's items-vs-basket match would also refuse it.
        let now_paths: Vec<PathBuf> = basket.entries().iter().map(|e| e.path.clone()).collect();
        assert_ne!(stale_paths, now_paths);
        assert_eq!(basket.bytes(), 400); // unrelated pick survives intact
        // Resolution: uncheck the suspended pick. A fresh preview is then
        // rebuilt/rechecked (Checked notes) and only that may be confirmed.
        basket.toggle(&p, &keep);
        assert!(suspended_conflict_picks(&basket).is_empty());
        let fresh = basket.entries().to_vec();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].path, u1.path);
        let preview2 = cleanup(Phase::Ready, fresh, checked(1));
        assert!(preview2.ready());
        // Cross-drive same-name group: only the C: copy is suspended; the
        // D: copy and the unrelated pick stay submittable, and resolving
        // by unpicking D: re-admits C: exactly as picked.
        let c1 = sized(r"C:\DL\setup.zip", 100, false);
        let d1 = sized(r"D:\DL\setup.zip", 100, false);
        let mut b2 = Basket::default();
        b2.toggle(&c1, &keep);
        b2.toggle(&d1, &keep);
        b2.toggle(&u1, &keep);
        assert!(b2.remember_group([&c1, &d1].into_iter()));
        let suspended2 = suspended_conflict_picks(&b2);
        assert_eq!(suspended2.len(), 1);
        assert_eq!(suspended2[0].path, c1.path);
        assert_eq!(b2.bytes(), 500);
        assert!(!b2.entries().iter().any(|e| e.path == c1.path));
        b2.toggle(&d1, &keep);
        assert!(suspended_conflict_picks(&b2).is_empty());
        assert_eq!(b2.bytes(), 500);
        assert!(b2.entries().iter().any(|e| e.path == c1.path));
    }

    #[core::prelude::v1::test]
    fn preview_breakdown_separates_selected_checked_and_skipped() {
        let items = sample_items();
        let total: u64 = items.iter().map(|e| e.size).sum();
        let partial = cleanup(
            Phase::Ready,
            items.clone(),
            vec![
                Note::Checked(stamp()),
                Note::Skipped("文件正在使用，请关闭相关程序后重试".into()),
                Note::Checked(stamp()),
            ],
        );
        assert!(partial.ready());
        assert_eq!(partial.selected_bytes(), total);
        assert_eq!(partial.checked_bytes(), total - items[1].size);
        assert_eq!(partial.skipped_count(), 1);
        assert_eq!(partial.skipped_bytes(), items[1].size);
        assert_eq!(partial.executable(), 2);
        // Zero passes: no confirmation path opens.
        let blocked = cleanup(
            Phase::Ready,
            items,
            vec![
                Note::Skipped("项目或其中的内容受保护，已跳过".into()),
                Note::Skipped("检查失败".into()),
                Note::Skipped("检查失败".into()),
            ],
        );
        assert!(!blocked.ready());
        assert_eq!(blocked.checked_bytes(), 0);
        assert_eq!(blocked.skipped_bytes(), total);
    }

    #[core::prelude::v1::test]
    fn check_mode_mixed_results_continue_after_inspection_error() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.fail_check(r"D:\data\b", "检查失败");
        let reply = run(&items, Vec::new(), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![
                Note::Checked(stamp()),
                Note::Skipped("检查失败".to_string()),
                Note::Checked(stamp()),
            ]
        );
        assert_eq!(reply.message, None);
        assert!(!job.stop.load(Ordering::Relaxed));
        assert_eq!(
            mock.events(),
            strings(&[
                "hold",
                r"check_bin:D:\data\a",
                r"check:D:\data\a",
                r"check_bin:D:\data\b",
                r"check:D:\data\b",
                r"check_bin:D:\data\c",
                r"check:D:\data\c",
            ])
        );
        assert!(mock.calls("recheck:").is_empty());
        assert!(mock.calls("recycle:").is_empty());
        assert!(mock.calls("forget:").is_empty());
    }

    #[core::prelude::v1::test]
    fn check_mode_recycle_bin_error_skips_inspection() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.fail_check_bin(r"D:\data\b", "回收站不可用");
        let reply = run(&items, Vec::new(), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![
                Note::Checked(stamp()),
                Note::Skipped("回收站不可用".to_string()),
                Note::Checked(stamp()),
            ]
        );
        assert_eq!(reply.message, None);
        assert_eq!(
            mock.calls("check:"),
            strings(&[r"check:D:\data\a", r"check:D:\data\c"])
        );
        assert_eq!(
            mock.calls("check_bin:"),
            strings(&[
                r"check_bin:D:\data\a",
                r"check_bin:D:\data\b",
                r"check_bin:D:\data\c",
            ])
        );
    }

    #[core::prelude::v1::test]
    fn execute_mode_mixed_results_continue_after_recycle_error() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.fail_recycle(r"D:\data\b", "回收失败");
        mock.still_present(r"D:\data\b");
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![
                Note::Recycled,
                Note::Failed("回收失败".to_string()),
                Note::Recycled,
            ]
        );
        assert_eq!(reply.message, None);
        assert!(!job.stop.load(Ordering::Relaxed));
        assert_eq!(
            mock.events(),
            strings(&[
                "hold",
                r"recheck:D:\data\a",
                r"recycle:D:\data\a@0",
                r"recheck:D:\data\b",
                r"recycle:D:\data\b@1",
                r"recheck:D:\data\c",
                r"recycle:D:\data\c@2",
                r"forget:D:\data\a",
            ])
        );
    }

    #[core::prelude::v1::test]
    fn vanished_path_after_recycle_error_is_uncertain() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.fail_recycle(r"D:\data\b", "回收失败");
        // The path is gone even though the shell reported an error.
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![
                Note::Recycled,
                Note::Uncertain("回收失败".to_string()),
                Note::Recycled,
            ]
        );
        assert_eq!(reply.message, None);
        assert_eq!(mock.calls("forget:"), strings(&[r"forget:D:\data\a"]));
    }

    #[core::prelude::v1::test]
    fn shell_success_but_path_still_present_is_failed() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.still_present(r"D:\data\a");
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![
                Note::Failed(STILL_PRESENT.to_string()),
                Note::Recycled,
                Note::Recycled,
            ]
        );
        assert_eq!(reply.message, None);
        assert_eq!(mock.calls("forget:"), strings(&[r"forget:D:\data\a"]));
    }

    #[core::prelude::v1::test]
    fn execute_mode_requires_an_ok_previous_stamp_for_every_item() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        let previous = vec![Note::Checked(stamp()), Note::Skipped("检查已过期".into())];
        let reply = run(&items, previous, Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![
                Note::Recycled,
                Note::Skipped("检查已过期".to_string()),
                Note::Skipped(RECHECK_NEEDED.to_string()),
            ]
        );
        assert_eq!(reply.message, None);
        assert_eq!(
            mock.events(),
            strings(&[
                "hold",
                r"recheck:D:\data\a",
                r"recycle:D:\data\a@0",
                r"forget:D:\data\a",
            ])
        );
        assert_eq!(mock.calls("recheck:"), strings(&[r"recheck:D:\data\a"]));
        assert_eq!(mock.calls("recycle:"), strings(&[r"recycle:D:\data\a@0"]));
    }

    #[core::prelude::v1::test]
    fn execute_mode_recheck_error_is_reported_without_recycling() {
        let job = job();
        let items = vec![entry(r"D:\data\a"), entry(r"D:\data\b")];
        let mock = Mock::new(job.clone(), stamp());
        mock.fail_recheck(r"D:\data\b", "项目已变化");
        let reply = run(&items, checked(2), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![Note::Recycled, Note::Skipped("项目已变化".to_string())]
        );
        assert_eq!(reply.message, None);
        assert_eq!(
            mock.events(),
            strings(&[
                "hold",
                r"recheck:D:\data\a",
                r"recycle:D:\data\a@0",
                r"recheck:D:\data\b",
                r"forget:D:\data\a",
            ])
        );
        assert_eq!(mock.calls("recycle:"), strings(&[r"recycle:D:\data\a@0"]));
    }

    #[core::prelude::v1::test]
    fn mixed_batch_recycles_ready_items_and_skips_the_rest() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        let previous = vec![
            Note::Checked(stamp()),
            Note::Skipped("文件正在使用，请关闭相关程序后重试".into()),
            Note::Checked(stamp()),
        ];
        let reply = run(&items, previous, Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![
                Note::Recycled,
                Note::Skipped("文件正在使用，请关闭相关程序后重试".to_string()),
                Note::Recycled,
            ]
        );
        assert_eq!(reply.message, None);
        assert!(!job.stop.load(Ordering::Relaxed));
        assert_eq!(
            mock.events(),
            strings(&[
                "hold",
                r"recheck:D:\data\a",
                r"recycle:D:\data\a@0",
                r"recheck:D:\data\c",
                r"recycle:D:\data\c@2",
                r"forget:D:\data\a",
            ])
        );
    }

    #[core::prelude::v1::test]
    fn cancelled_before_start_processes_nothing() {
        let job = job();
        job.stop.store(true, Ordering::Relaxed);
        let mock = Mock::new(job.clone(), stamp());
        let reply = run(&sample_items(), Vec::new(), Vec::new(), job, &mock);
        assert!(reply.notes.is_empty());
        assert_eq!(reply.message.as_deref(), Some(STOPPED));
        assert_eq!(mock.events(), strings(&["hold"]));
        assert!(mock.calls("check_bin:").is_empty());
        assert!(mock.calls("check:").is_empty());
        assert!(mock.calls("recycle:").is_empty());
        assert!(mock.calls("forget:").is_empty());
    }

    #[core::prelude::v1::test]
    fn cancelled_before_start_execute_skips_forget_volume() {
        let job = job();
        job.stop.store(true, Ordering::Relaxed);
        let mock = Mock::new(job.clone(), stamp());
        let reply = run(&sample_items(), checked(3), Vec::new(), job, &mock);
        assert!(reply.notes.is_empty());
        assert_eq!(reply.message.as_deref(), Some(STOPPED));
        assert_eq!(mock.events(), strings(&["hold"]));
        assert!(mock.calls("recheck:").is_empty());
        assert!(mock.calls("recycle:").is_empty());
        assert!(mock.calls("forget:").is_empty());
    }

    #[core::prelude::v1::test]
    fn cancellation_during_recycle_stops_remaining_items() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.stop_on_recycle(r"D:\data\a");
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(reply.notes, vec![Note::Recycled]);
        assert_eq!(reply.message.as_deref(), Some(STOPPED));
        assert!(job.stop.load(Ordering::Relaxed));
        assert_eq!(
            mock.events(),
            strings(&[
                "hold",
                r"recheck:D:\data\a",
                r"recycle:D:\data\a@0",
                r"forget:D:\data\a",
            ])
        );
    }

    #[core::prelude::v1::test]
    fn stop_message_is_kept_when_volume_forget_fails() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.stop_on_recycle(r"D:\data\a");
        mock.fail_forget(r"D:\data\a");
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(reply.notes, vec![Note::Recycled]);
        let message = reply.message.expect("stop and snapshot messages");
        assert!(message.contains(STOPPED), "{message}");
        assert!(message.contains(SNAPSHOT_STALE), "{message}");
        assert_eq!(
            mock.events(),
            strings(&[
                "hold",
                r"recheck:D:\data\a",
                r"recycle:D:\data\a@0",
                r"forget:D:\data\a",
            ])
        );
    }

    #[core::prelude::v1::test]
    fn hold_survivors_error_aborts_before_any_item() {
        let job = job();
        let mock = Mock::new(job.clone(), stamp());
        let hold_error = "保留的副本已变化，请重新查重";
        *mock.hold_error.borrow_mut() = Some(hold_error.to_string());
        let reply = run(&sample_items(), Vec::new(), Vec::new(), job.clone(), &mock);
        assert!(reply.notes.is_empty());
        assert_eq!(reply.message.as_deref(), Some(hold_error));
        assert_eq!(mock.events(), strings(&["hold"]));
        assert!(mock.calls("check_bin:").is_empty());
        assert!(mock.calls("check:").is_empty());
        assert!(mock.calls("recycle:").is_empty());
        assert!(mock.calls("forget:").is_empty());
    }

    #[core::prelude::v1::test]
    fn execute_forgets_each_distinct_volume_once_in_first_appearance_order() {
        let job = job();
        let items = vec![
            entry(r"D:\data\a"),
            entry(r"D:\data\b"),
            entry(r"C:\data\x"),
        ];
        let mock = Mock::new(job.clone(), stamp());
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![Note::Recycled, Note::Recycled, Note::Recycled]
        );
        assert_eq!(reply.message, None);
        assert_eq!(
            mock.calls("forget:"),
            strings(&[r"forget:D:\data\a", r"forget:C:\data\x"])
        );
    }

    #[core::prelude::v1::test]
    fn stale_snapshot_after_forget_failure_reports_error() {
        for failing in [r"D:\data\a", r"C:\data\x"] {
            let job = job();
            let items = vec![
                entry(r"D:\data\a"),
                entry(r"D:\data\b"),
                entry(r"C:\data\x"),
            ];
            let mock = Mock::new(job.clone(), stamp());
            mock.fail_forget(failing);
            let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
            assert_eq!(
                reply.notes,
                vec![Note::Recycled, Note::Recycled, Note::Recycled],
                "failing volume: {failing}"
            );
            assert_eq!(
                reply.message.as_deref(),
                Some(SNAPSHOT_STALE),
                "failing volume: {failing}"
            );
            assert_eq!(
                mock.calls("forget:"),
                strings(&[r"forget:D:\data\a", r"forget:C:\data\x"]),
                "failing volume: {failing}"
            );
        }
    }

    #[core::prelude::v1::test]
    fn check_mode_success_never_forgets_volumes() {
        let job = job();
        let items = vec![entry(r"D:\data\a"), entry(r"C:\data\x")];
        let mock = Mock::new(job.clone(), stamp());
        let reply = run(&items, Vec::new(), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![Note::Checked(stamp()), Note::Checked(stamp())]
        );
        assert_eq!(reply.message, None);
        assert!(mock.calls("forget:").is_empty());
        assert!(mock.calls("recheck:").is_empty());
        assert!(mock.calls("recycle:").is_empty());
    }

    #[core::prelude::v1::test]
    fn recycle_progress_is_forwarded_to_shell_and_index_tracks_item() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.report_progress(r"D:\data\c", 150, 65);
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(
            reply.notes,
            vec![Note::Recycled, Note::Recycled, Note::Recycled]
        );
        assert_eq!(reply.message, None);
        assert_eq!(job.shell.load(Ordering::Relaxed), (150_u64 << 32) | 65);
        assert_eq!(job.index.load(Ordering::Relaxed), 2);
        assert_eq!(
            mock.calls("recycle:"),
            strings(&[
                r"recycle:D:\data\a@0",
                r"recycle:D:\data\b@1",
                r"recycle:D:\data\c@2",
            ])
        );
    }

    #[core::prelude::v1::test]
    fn shell_progress_resets_before_each_item() {
        let job = job();
        let items = sample_items();
        let mock = Mock::new(job.clone(), stamp());
        mock.report_progress(r"D:\data\a", 90, 30);
        let reply = run(&items, checked(3), Vec::new(), job.clone(), &mock);
        assert_eq!(reply.notes.len(), 3);
        assert_eq!(job.shell.load(Ordering::Relaxed), 0);
        assert_eq!(job.index.load(Ordering::Relaxed), 2);
    }

    #[core::prelude::v1::test]
    fn summary_and_ready_reflect_mixed_notes() {
        let stamp = stamp();
        let items = sample_items();
        let done = cleanup(
            Phase::Done,
            items.clone(),
            vec![
                Note::Recycled,
                Note::Recycled,
                Note::Failed("回收失败".to_string()),
            ],
        );
        assert!(!done.ready());
        assert_eq!(done.summary(), "已回收 2 项 · 未完成 1 项");

        let ready = cleanup(Phase::Ready, items.clone(), checked(3));
        assert!(ready.ready());
        assert_eq!(ready.executable(), 3);
        assert_eq!(ready.summary(), "3 项已通过检查");

        let mixed = cleanup(
            Phase::Ready,
            items.clone(),
            vec![
                Note::Checked(stamp.clone()),
                Note::Skipped("检查失败".to_string()),
                Note::Checked(stamp.clone()),
            ],
        );
        assert!(mixed.ready());
        assert_eq!(mixed.executable(), 2);
        assert_eq!(mixed.summary(), "将回收 2 项 · 跳过 1 项");

        let blocked = cleanup(
            Phase::Ready,
            items.clone(),
            vec![
                Note::Skipped("检查失败".to_string()),
                Note::Skipped("文件正在使用".to_string()),
                Note::Skipped("检查失败".to_string()),
            ],
        );
        assert!(!blocked.ready());
        assert_eq!(blocked.executable(), 0);
        assert_eq!(blocked.summary(), "通过 0 项 · 暂不可回收 3 项");

        let uncertain = cleanup(
            Phase::Done,
            items.clone(),
            vec![
                Note::Recycled,
                Note::Uncertain("回收失败".to_string()),
                Note::Skipped("检查失败".to_string()),
            ],
        );
        assert_eq!(
            uncertain.summary(),
            "已完成，但有不确定项：已回收 1 项 · 结果不确定 1 项 · 未完成 1 项"
        );

        let only_uncertain = cleanup(
            Phase::Done,
            items.clone(),
            vec![
                Note::Recycled,
                Note::Uncertain("回收失败".to_string()),
                Note::Recycled,
            ],
        );
        assert_eq!(
            only_uncertain.summary(),
            "已完成，但有不确定项：已回收 2 项 · 结果不确定 1 项"
        );
    }

    #[core::prelude::v1::test]
    fn sensitive_count_only_counts_items_that_passed_the_check() {
        let items = vec![
            entry(r"C:\Users\Alice"),
            entry(r"C:\Program Files\Vendor"),
            entry(r"C:\Users\Alice\Documents"),
            entry(r"C:\Users"),
            entry(r"D:\ProgramData\Vendor"),
            entry(r"D:\data\plain"),
        ];
        let notes = vec![
            Note::Checked(stamp()),
            Note::Checked(stamp()),
            Note::Checked(stamp()),
            Note::Checked(stamp()),
            Note::Checked(stamp()),
            Note::Skipped("检查失败".to_string()),
        ];
        let state = cleanup(Phase::Ready, items, notes);
        assert_eq!(state.sensitive_count(), 3);
        assert_eq!(state.executable(), 5);
        assert!(state.ready());
    }

    fn guard_entry(path: &str, size: u64, is_dir: bool, advice: Advice) -> Entry {
        let mut e = entry(path);
        e.size = size;
        e.is_dir = is_dir;
        e.advice = advice;
        e
    }

    fn complete_decision(purpose: &str, advice: Advice) -> dashao_huo::ai::Decision {
        dashao_huo::ai::Decision {
            purpose: purpose.into(),
            advice: Some(advice),
            reason: "依据".into(),
            impact: "无".into(),
            ..Default::default()
        }
    }

    #[core::prelude::v1::test]
    fn keep_guard_invalidates_ready_preview_and_fresh_recheck_excludes_kept_cover() {
        use crate::proactive::{Choice, build_tour, under_root};
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;
        use dashao_huo::page::Page;
        use dashao_huo::scan::Update;

        let root = PathBuf::from(r"Q:\");
        let parent = guard_entry(r"Q:\GPUCache", 300, true, Advice::Clean);
        let child = guard_entry(r"Q:\GPUCache\GPUCache", 100, true, Advice::Clean);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(
            parent.path.clone(),
            complete_decision("缓存", Advice::Clean),
        );
        decisions.insert(
            child.path.clone(),
            complete_decision("保留子项", Advice::Clean),
        );
        let keep_list = KeepList::default();
        page.apply_recognition(&decisions, &keep_list);
        let mut tour = build_tour(root, 1, &[&page]).expect("tour");
        let child_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == child.path))
            .expect("child group")
            .key
            .clone();
        assert!(
            tour.plan_items().is_empty(),
            "published Clean is not pre-added to the explicit plan"
        );

        let unrelated = guard_entry(r"Q:\Other\manual.tmp", 7, false, Advice::Review);
        let mut basket = Basket::default();
        basket.toggle(&parent, &keep_list);
        basket.toggle(&unrelated, &keep_list);
        assert_eq!((basket.len(), basket.bytes()), (2, 307));

        // The old preview already passed its check and could be confirmed.
        let mut preview = cleanup(
            Phase::Ready,
            basket.entries().to_vec(),
            checked(basket.entries().len()),
        );
        assert!(preview.ready());

        // User explicitly keeps the child; this is the production guard
        // called from selection_changed / begin_cleanup.
        tour.choose(&child_key, Choice::Keep);
        let kept = kept_paths(&tour);
        assert_eq!(kept, vec![child.path.clone()]);
        let removed = prune_kept_conflicts(&mut basket, &mut preview, &kept);
        assert_eq!(removed, vec![parent.path.clone()]);

        // Old preview/confirmation is invalidated, not just its numbers.
        assert!(!preview.ready());
        assert!(preview.idle());
        assert!(preview.items.is_empty());
        assert!(!basket.contains(&parent.path));
        assert!(basket.contains(&unrelated.path));
        let fresh: Vec<PathBuf> = basket.entries().iter().map(|e| e.path.clone()).collect();
        assert_eq!(fresh, vec![unrelated.path.clone()]);
        assert_eq!((basket.len(), basket.bytes()), (1, 7));
        assert!(
            fresh
                .iter()
                .all(|e| !under_root(e, &child.path) && !under_root(&child.path, e))
        );
        let fresh_preview = cleanup(Phase::Ready, basket.entries().to_vec(), checked(1));
        assert!(fresh_preview.ready());
        assert!(
            fresh_preview
                .items
                .iter()
                .all(|e| !under_root(&e.path, &child.path))
        );

        // A manual re-pick of the parent after Keep is rejected at preview
        // again (and still leaves the unrelated pick alone).
        basket.toggle(&parent, &keep_list);
        assert!(basket.contains(&parent.path));
        let mut stale2 = cleanup(Phase::Ready, basket.entries().to_vec(), checked(2));
        assert!(stale2.ready());
        let removed_again = prune_kept_conflicts(&mut basket, &mut stale2, &kept);
        assert_eq!(removed_again, vec![parent.path.clone()]);
        assert!(stale2.idle() && stale2.items.is_empty());
        assert_eq!(
            basket
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![unrelated.path.clone()]
        );
    }

    #[core::prelude::v1::test]
    fn keep_guard_distinguishes_explicit_keep_from_ai_reclassification() {
        use crate::proactive::{Choice, build_tour, under_root};
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;
        use dashao_huo::page::Page;
        use dashao_huo::scan::Update;

        let root = PathBuf::from(r"Q:\");
        let parent = guard_entry(r"Q:\Cache", 300, true, Advice::Clean);
        let child = guard_entry(r"Q:\Cache\kept", 100, true, Advice::Suggested);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(
            parent.path.clone(),
            complete_decision("缓存", Advice::Clean),
        );
        decisions.insert(
            child.path.clone(),
            complete_decision("AI 改判", Advice::Suggested),
        );
        let keep_list = KeepList::default();
        page.apply_recognition(&decisions, &keep_list);
        let mut tour = build_tour(root, 1, &[&page]).expect("tour");
        let child_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == child.path))
            .expect("child group")
            .key
            .clone();
        let mut basket = Basket::default();
        basket.toggle(&parent, &keep_list);
        let unrelated = guard_entry(r"Q:\Other\manual.tmp", 7, false, Advice::Review);
        basket.toggle(&unrelated, &keep_list);
        let mut preview = cleanup(Phase::Ready, basket.entries().to_vec(), checked(2));
        assert!(preview.ready());

        // Pure AI reclassification (no explicit user Keep) does not activate
        // the user-keep guard and does not silently clear manual picks.
        assert!(kept_paths(&tour).is_empty());
        let mut untouched = Basket::default();
        let keep_list2 = KeepList::default();
        untouched.toggle(&parent, &keep_list2);
        untouched.toggle(&unrelated, &keep_list2);
        let mut p2 = cleanup(Phase::Ready, untouched.entries().to_vec(), checked(2));
        let removed = prune_kept_conflicts(&mut untouched, &mut p2, &[]);
        assert!(removed.is_empty());
        assert!(p2.ready());
        assert!(untouched.contains(&parent.path));
        assert!(untouched.contains(&unrelated.path));

        // Once the user actively chooses Keep, the same parent is removed.
        tour.choose(&child_key, Choice::Keep);
        let kept = kept_paths(&tour);
        assert_eq!(kept, vec![child.path.clone()]);
        let removed = prune_kept_conflicts(&mut basket, &mut preview, &kept);
        assert_eq!(removed, vec![parent.path.clone()]);
        assert!(!preview.ready());
        assert!(!basket.contains(&parent.path));
        assert!(basket.contains(&unrelated.path));
        assert!(
            basket
                .entries()
                .iter()
                .all(|e| !under_root(&e.path, &child.path) && !under_root(&child.path, &e.path))
        );
    }

    #[core::prelude::v1::test]
    fn keep_guard_handles_path_boundaries_same_name_and_suspended_conflicts() {
        use crate::proactive::{Choice, build_tour};
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;
        use dashao_huo::page::Page;
        use dashao_huo::scan::Update;

        let root = PathBuf::from(r"Q:\");
        let parent = guard_entry(r"Q:\Cache", 300, true, Advice::Clean);
        let child = guard_entry(r"Q:\Cache\kept", 100, true, Advice::Clean);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(
            parent.path.clone(),
            complete_decision("缓存", Advice::Clean),
        );
        decisions.insert(
            child.path.clone(),
            complete_decision("保留子组", Advice::Clean),
        );
        let keep_list = KeepList::default();
        page.apply_recognition(&decisions, &keep_list);
        let mut tour = build_tour(root, 1, &[&page]).expect("tour");
        let child_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == child.path))
            .expect("child group")
            .key
            .clone();
        tour.choose(&child_key, Choice::Keep);
        let kept = kept_paths(&tour);
        assert_eq!(kept, vec![child.path.clone()]);

        let mut basket = Basket::default();
        let boundary = guard_entry(r"Q:\Cache-other", 11, true, Advice::Review);
        let same_name = guard_entry(r"Q:\Elsewhere\Cache", 13, true, Advice::Review);
        let kept_sibling = guard_entry(r"Q:\Cache\kept2", 17, true, Advice::Review);
        let child_inside = guard_entry(r"Q:\Cache\kept\sub", 19, true, Advice::Review);
        for e in [&parent, &boundary, &same_name, &kept_sibling, &child_inside] {
            basket.toggle(e, &keep_list);
        }
        let mut preview = cleanup(
            Phase::Ready,
            basket.entries().to_vec(),
            checked(basket.entries().len()),
        );
        assert!(preview.ready());
        let removed = prune_kept_conflicts(&mut basket, &mut preview, &kept);
        assert_eq!(removed.len(), 2, "{removed:?}");
        assert!(!basket.contains(&parent.path));
        assert!(!basket.contains(&child_inside.path));
        assert!(basket.contains(&boundary.path));
        assert!(basket.contains(&same_name.path));
        assert!(basket.contains(&kept_sibling.path));
        assert!(!preview.ready());

        // Suspended duplicate-conflict picks: the one covering the kept child
        // is removed; the unrelated suspended pick stays suspended (not
        // silently deselected and not converted to a submittable pick).
        let mut b = Basket::default();
        let c_parent = guard_entry(r"Q:\Cache", 300, true, Advice::Clean);
        let o_parent = guard_entry(r"Q:\Other", 200, true, Advice::Clean);
        let c1 = guard_entry(r"Q:\Cache\a.zip", 50, false, Advice::Review);
        let c2 = guard_entry(r"Q:\Cache\b.zip", 50, false, Advice::Review);
        let o1 = guard_entry(r"Q:\Other\a.zip", 40, false, Advice::Review);
        let o2 = guard_entry(r"Q:\Other\b.zip", 40, false, Advice::Review);
        for e in [&c_parent, &o_parent] {
            b.toggle(e, &keep_list);
        }
        // A submittable preview snapshot from before the async duplicate
        // check registered the groups (frozen items, checked stamps).
        let mut c_preview = cleanup(Phase::Ready, b.entries().to_vec(), checked(2));
        assert!(c_preview.ready());
        assert!(b.remember_group([&c1, &c2].into_iter()));
        assert!(b.remember_group([&o1, &o2].into_iter()));
        let suspended_before = b.conflicted_picks();
        assert!(
            suspended_before.iter().any(|e| e.path == c_parent.path)
                && suspended_before.iter().any(|e| e.path == o_parent.path)
        );
        let removed_suspended = prune_kept_conflicts(&mut b, &mut c_preview, &kept);
        assert_eq!(removed_suspended, vec![c_parent.path.clone()]);
        assert!(!b.contains(&c_parent.path));
        assert!(b.contains(&o_parent.path));
        let suspended_after = b.conflicted_picks();
        assert_eq!(suspended_after.len(), 1);
        assert_eq!(suspended_after[0].path, o_parent.path);
        assert!(b.has_unresolved_conflict());
        assert!(!c_preview.ready());
        assert_eq!(
            b.entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            Vec::<PathBuf>::new()
        );
    }

    #[core::prelude::v1::test]
    fn explicit_keep_guard_normalizes_verbatim_paths_and_undo_does_not_reselect() {
        use crate::proactive::{Choice, build_tour};
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;
        use dashao_huo::page::Page;
        use dashao_huo::scan::Update;

        let root = PathBuf::from(r"Q:\");
        let parent = guard_entry(r"Q:\Cache", 300, true, Advice::Clean);
        let child = guard_entry(r"\\?\Q:\Cache\kept", 100, true, Advice::Clean);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(
            parent.path.clone(),
            complete_decision("缓存", Advice::Clean),
        );
        decisions.insert(
            child.path.clone(),
            complete_decision("保留子组", Advice::Clean),
        );
        let keep_list = KeepList::default();
        page.apply_recognition(&decisions, &keep_list);
        let mut tour = build_tour(root, 1, &[&page]).expect("tour");
        let child_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == child.path))
            .expect("child group")
            .key
            .clone();
        let unrelated = guard_entry(r"Q:\Other\manual.tmp", 7, false, Advice::Review);
        let mut basket = Basket::default();
        basket.toggle(&parent, &keep_list);
        basket.toggle(&unrelated, &keep_list);

        tour.choose(&child_key, Choice::Keep);
        let kept = kept_paths(&tour);
        assert_eq!(kept, vec![child.path.clone()]);
        let mut old = cleanup(Phase::Ready, basket.entries().to_vec(), checked(2));
        assert!(old.ready());
        let removed = prune_kept_conflicts(&mut basket, &mut old, &kept);
        assert_eq!(removed, vec![parent.path.clone()]);
        assert!(!basket.contains(&parent.path));
        assert!(basket.contains(&unrelated.path));
        assert!(!old.ready());

        // Undo returns the plan to the original choice, but must not silently
        // re-check the parent that the explicit Keep had removed.
        assert!(tour.undo());
        assert!(kept_paths(&tour).is_empty());
        let mut after_undo = cleanup(Phase::Ready, basket.entries().to_vec(), checked(1));
        let removed_after_undo = prune_kept_conflicts(&mut basket, &mut after_undo, &[]);
        assert!(removed_after_undo.is_empty());
        assert!(!basket.contains(&parent.path));
        assert!(basket.contains(&unrelated.path));
        assert_eq!(
            basket
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![unrelated.path.clone()]
        );
    }

    #[core::prelude::v1::test]
    fn keep_guard_unions_paused_and_other_drive_tours_for_preview_and_submit() {
        use crate::proactive::{Choice, build_tour};
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;
        use dashao_huo::page::Page;
        use dashao_huo::scan::Update;

        let keep_list = KeepList::default();
        let build = |root: PathBuf,
                     parent_path: &str,
                     child_path: &str,
                     parent_size: u64,
                     child_size: u64,
                     keep_list: &KeepList|
         -> (crate::proactive::Tour, Entry, Entry) {
            let parent = guard_entry(parent_path, parent_size, true, Advice::Clean);
            let child = guard_entry(child_path, child_size, true, Advice::Clean);
            let mut page = Page::new(root.clone());
            page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
            page.apply(Update::Done);
            let mut decisions = HashMap::new();
            decisions.insert(
                parent.path.clone(),
                complete_decision("缓存", Advice::Clean),
            );
            decisions.insert(
                child.path.clone(),
                complete_decision("保留子项", Advice::Clean),
            );
            page.apply_recognition(&decisions, keep_list);
            let mut tour = build_tour(root, 1, &[&page]).expect("tour");
            let child_key = tour
                .groups
                .iter()
                .find(|g| g.items.iter().any(|e| e.path == child.path))
                .expect("child group")
                .key
                .clone();
            tour.choose(&child_key, Choice::Keep);
            (tour, parent, child)
        };
        let (mut q_tour, q_parent, q_child) = build(
            PathBuf::from(r"Q:\"),
            r"Q:\Cache",
            r"Q:\Cache\kept",
            300,
            100,
            &keep_list,
        );
        // Manual takeover pauses the walk, but its explicit Keep must keep
        // guarding the shared basket.
        q_tour.paused = true;
        let (r_tour, r_parent, r_child) = build(
            PathBuf::from(r"R:\"),
            r"R:\Cache",
            r"R:\Cache\kept",
            200,
            50,
            &keep_list,
        );
        let kept = crate::cleanup::all_kept_paths([&q_tour, &r_tour].into_iter());
        assert_eq!(kept.len(), 2);
        assert!(kept.contains(&q_child.path));
        assert!(kept.contains(&r_child.path));

        let unrelated = guard_entry(r"Q:\Other\manual.tmp", 7, false, Advice::Review);
        let mut basket = Basket::default();
        for entry in [&q_parent, &r_parent, &unrelated] {
            basket.toggle(entry, &keep_list);
        }
        let mut preview = cleanup(Phase::Ready, basket.entries().to_vec(), checked(3));
        assert!(preview.ready());
        let removed = prune_kept_conflicts(&mut basket, &mut preview, &kept);
        assert_eq!(removed.len(), 2, "{removed:?}");
        assert!(!basket.contains(&q_parent.path));
        assert!(!basket.contains(&r_parent.path));
        assert!(basket.contains(&unrelated.path));
        assert!(!preview.ready());
        assert!(preview.idle() && preview.items.is_empty());
        assert_eq!((basket.len(), basket.bytes()), (1, 7));
    }

    #[test]
    fn preview_rejects_identity_expiry_source_switch_and_drive_switch() {
        use crate::cleanup::{preview_binding_matches, selection_matches_preview_items};
        use crate::flow::SelectionSource;
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;

        let keep = KeepList::default();
        let installer = guard_entry(r"Q:\Downloads\setup.msi", 17, false, Advice::Suggested);
        let selection =
            Basket::default().isolated_snapshot(std::slice::from_ref(&installer), &keep);
        let old_items = selection.entries().to_vec();
        assert!(selection_matches_preview_items(&old_items, &selection));

        // Object replacement expires the identity snapshot; the old Ready
        // item list can no longer satisfy the execute comparison.
        let replaced = guard_entry(r"Q:\Downloads\setup.msi", 18, false, Advice::Suggested);
        let expired = Basket::default().isolated_snapshot(&[replaced], &keep);
        assert!(!selection_matches_preview_items(&old_items, &expired));

        // Undo/removal leaves an empty plan snapshot: the old items fail.
        let removed = Basket::default().isolated_snapshot(&[], &keep);
        assert!(!selection_matches_preview_items(&old_items, &removed));

        // Source or drive changes invalidate the preview binding even when
        // path strings/items happen to look similar.
        let drive = Path::new(r"Q:\");
        assert!(preview_binding_matches(
            SelectionSource::Plan,
            Some(drive),
            SelectionSource::Plan,
            Some(PathBuf::from(r"Q:\")),
        ));
        assert!(!preview_binding_matches(
            SelectionSource::Plan,
            Some(drive),
            SelectionSource::Manual,
            Some(PathBuf::from(r"Q:\")),
        ));
        assert!(!preview_binding_matches(
            SelectionSource::Manual,
            Some(drive),
            SelectionSource::Plan,
            Some(PathBuf::from(r"Q:\")),
        ));
        assert!(!preview_binding_matches(
            SelectionSource::Plan,
            Some(drive),
            SelectionSource::Plan,
            Some(PathBuf::from(r"R:\")),
        ));
    }

    #[test]
    fn plan_preview_rejects_known_duplicate_conflict_and_protected_rows() {
        use crate::flow::SelectionSource;
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;

        let keep = KeepList::default();
        let a = guard_entry(r"Q:\Downloads\a.zip", 100, false, Advice::Suggested);
        let b = guard_entry(r"Q:\Downloads\b.zip", 100, false, Advice::Suggested);
        let mut manual = Basket::default();
        manual.toggle(&b, &keep);
        assert!(!manual.remember_group([&a, &b].into_iter()));

        // The isolated plan snapshot keeps the known duplicate-group
        // registry instead of starting blind from an empty Basket: picking
        // every copy (or their covering folder) suspends and blocks submit.
        let plan = manual.isolated_snapshot(&[a.clone(), b.clone()], &keep);
        assert!(plan.has_unresolved_conflict());
        let suspended = suspended_conflict_picks(&plan);
        assert_eq!(
            suspended.first().map(|e| e.path.clone()),
            Some(a.path.clone())
        );
        let mut stale_preview = cleanup(Phase::Ready, plan.entries().to_vec(), checked(1));
        assert!(stale_preview.ready());
        stale_preview.reset();
        assert!(!stale_preview.ready());

        let dir = guard_entry(r"Q:\Downloads", 200, true, Advice::Suggested);
        let covering = manual.isolated_snapshot(std::slice::from_ref(&dir), &keep);
        assert!(covering.has_unresolved_conflict());
        assert!(covering.is_empty());
        assert_eq!(
            suspended_conflict_picks(&covering)
                .first()
                .map(|e| e.path.clone()),
            Some(dir.path)
        );
        assert_eq!((manual.len(), manual.bytes()), (1, 100));

        let protected = guard_entry(r"Q:\Downloads\protected.dat", 50, false, Advice::Protected);
        let mut incomplete = guard_entry(r"Q:\Downloads\partial.bin", 50, false, Advice::Review);
        incomplete.complete = false;
        let filtered = manual.isolated_snapshot(&[protected.clone(), incomplete.clone()], &keep);
        assert!(filtered.is_empty());
        assert!(!filtered.contains(&protected.path));
        assert!(!filtered.contains(&incomplete.path));
        let _ = SelectionSource::Plan;
    }
}
