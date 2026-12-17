use super::*;
use dashao_huo::tr;
use dashao_huo::{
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

impl Browser {
    pub fn selection_changed(&mut self, cx: &mut Context<Self>) {
        self.cleanup.reset();
        if self.panel_target && self.panel == Some(Panel::Preview) {
            self.begin_cleanup(false, cx);
        }
    }
    pub fn begin_cleanup(&mut self, execute: bool, cx: &mut Context<Self>) {
        if self.page.sample()
            || self.cleanup.busy()
            || self.basket.is_empty()
            || !self.keep_loaded
            || self.keep_busy
        {
            return;
        }
        if execute
            && (!self.cleanup.ready()
                || !self.panel_target
                || self.panel != Some(Panel::Preview)
                || self.cleanup.items.len() != self.basket.len()
                || self
                    .cleanup
                    .items
                    .iter()
                    .zip(self.basket.entries())
                    .any(|(a, b)| {
                        a.path != b.path
                            || a.modified != b.modified
                            || a.size != b.size
                            || a.is_dir != b.is_dir
                    })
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
        let items = Arc::new(self.basket.entries().to_vec());
        let survivors = self.basket.survivors();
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
        let (tx, rx) = mpsc::channel();
        let worker = job.clone();
        std::thread::spawn(move || {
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
            self.ai.invalidate(&entry.path);
            self.indexes.changed(&entry.path);
            for page in &self.cache {
                if scan::overlaps(&page.path, &entry.path) {
                    self.scans.cancel(&page.path);
                }
            }
            self.cache.retain(|p| !scan::overlaps(&p.path, &entry.path));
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
    }
}

#[cfg(test)]
mod tests {
    use super::{Cleanup, Hooks, Note, Phase, Progress, ProgressReporter, run};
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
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
}
