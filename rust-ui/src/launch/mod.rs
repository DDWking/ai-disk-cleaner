mod splash;

use super::*;
use dashao_huo::startup::{Event as StartupEvent, scan_all};
use dashao_huo::tr;
use std::path::Path;
use std::rc::Rc;

fn main_options(cx: &App) -> (WindowOptions, f32) {
    let mut initial = size(px(1360.), px(820.));
    if let Some(display) = cx.primary_display() {
        let avail = display.visible_bounds().size;
        initial = initial.min(&size(
            (avail.width - px(84.)).max(px(960.)),
            (avail.height - px(74.)).max(px(620.)),
        ));
    }
    let mut opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, initial, cx))),
        window_min_size: Some(size(px(800.), px(500.))),
        titlebar: Some(TitlebarOptions {
            title: Some(tr!("大扫货").into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let width = placement::restore(&mut opts, cx);
    // Never start fullscreen/maximized on launch: always open as a crisp centered/restored window.
    if let Some(WindowBounds::Maximized(normal) | WindowBounds::Fullscreen(normal)) =
        opts.window_bounds
    {
        opts.window_bounds = Some(WindowBounds::Windowed(normal));
    }
    (opts, width)
}

pub(super) fn open(cx: &mut App) {
    let targets = Targets::discover();
    if targets.first.as_os_str().is_empty() {
        splash::open_sample(cx, targets);
    } else {
        splash::open_with_scan(cx, targets);
    }
}

/// Scan results handed from the launch window to the workspace: ready
/// pages in scan order, their resident indexes and shared findings,
/// the loaded whitelist and the per-drive launch report.
#[derive(Default)]
pub(super) struct Prepared {
    pub(super) drives: Vec<PathBuf>,
    pub(super) first: PathBuf,
    pub(super) automatic: bool,
    pub(super) pages: VecDeque<Page>,
    pub(super) indexes: scan::IndexCache,
    pub(super) findings: HashMap<PathBuf, scan::FindingRows>,
    pub(super) keep: Arc<KeepList>,
    pub(super) keep_error: Option<String>,
    pub(super) report: Vec<(String, String)>,
    /// Roots never started before the workspace expanded. The browser's
    /// startup queue scans them in the background, in order.
    pub(super) pending: VecDeque<PathBuf>,
    pub(super) cancelled: bool,
    pub(super) user_stopped: bool,
}

enum LaunchMessage {
    Keep(Result<KeepList, String>),
    Scan(StartupEvent),
}

/// Determinate stage of the current drive. The bar only ever fills
/// within a stage: listing has no known total, MFT reports real
/// records read against the stream's record count, and measuring /
/// snapshot reuse report completed root branches against the branch
/// count known from the root listing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Listing,
    Mft,
    Branches,
}

#[derive(Default)]
struct DriveProgress {
    stage: Stage,
    mft_done: u64,
    mft_total: u64,
    branches_done: u64,
    branches_total: u64,
    shown_stage: Option<Stage>,
    shown: f32,
}

fn stage_fraction(done: u64, total: u64) -> f32 {
    if total == 0 {
        0.
    } else {
        (done as f32 / total as f32).clamp(0., 1.)
    }
}

impl DriveProgress {
    fn started(&mut self) {
        *self = Self::default();
    }
    fn mft(&mut self, done: u64, total: u64) {
        self.stage = Stage::Mft;
        self.mft_done = done;
        self.mft_total = total;
    }
    fn branches(&mut self, total: u64) {
        self.stage = Stage::Branches;
        self.branches_total = total;
        self.branches_done = 0;
    }
    fn branch_done(&mut self) {
        self.stage = Stage::Branches;
        self.branches_done = self.branches_done.saturating_add(1);
        if self.branches_total > 0 {
            self.branches_done = self.branches_done.min(self.branches_total);
        }
    }
    fn complete(&mut self) {
        self.stage = Stage::Branches;
        if self.branches_total > 0 {
            self.branches_done = self.branches_total;
        }
    }
    /// Monotonic within the current stage even if an engine count were
    /// to repeat; a stage switch (e.g. MFT falling back to directory
    /// measuring) starts its own labeled scale instead of jumping back
    /// silently.
    fn fraction(&mut self) -> f32 {
        let (done, total) = match self.stage {
            Stage::Listing => (0, 0),
            Stage::Mft => (self.mft_done, self.mft_total),
            Stage::Branches => (self.branches_done, self.branches_total),
        };
        let frac = stage_fraction(done, total);
        if self.shown_stage == Some(self.stage) {
            self.shown = self.shown.max(frac);
        } else {
            self.shown_stage = Some(self.stage);
            self.shown = frac;
        }
        self.shown
    }
}

pub(super) fn name(root: &Path) -> String {
    root.file_name()
        .unwrap_or(root.as_os_str())
        .to_string_lossy()
        .trim_end_matches('\\')
        .to_owned()
}

pub(super) struct Targets {
    pub drives: Vec<PathBuf>,
    pub first: PathBuf,
    pub pending: VecDeque<PathBuf>,
    pub automatic: bool,
}

impl Targets {
    pub fn discover() -> Self {
        let args: Vec<_> = elevation::paths().collect();
        if args.first().is_some_and(|arg| arg == "--sample") {
            return Self {
                drives: disks().0,
                first: PathBuf::new(),
                pending: VecDeque::new(),
                automatic: false,
            };
        }
        let mut folders = Vec::new();
        for arg in args {
            if let Ok(path) = std::path::absolute(arg)
                && !folders.contains(&path)
            {
                folders.push(path);
            }
        }
        let automatic = folders.len() != 1;
        let (drives, roots) = match folders.len() {
            0 => disks(),
            1 => (disks().0, folders),
            _ => (folders.clone(), folders),
        };
        let mut pending: VecDeque<_> = roots.into();
        let first = pending
            .pop_front()
            .or_else(|| drives.first().cloned())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        Self {
            drives,
            first,
            pending,
            automatic,
        }
    }
}

/// Jobs follow drive pages into history and back. Opening a queued disk
/// starts it immediately and removes it from the sequential startup queue.
#[derive(Default)]
pub(super) struct Scans {
    pub pending: VecDeque<PathBuf>,
    pub running: HashMap<PathBuf, Arc<AtomicBool>>,
    pub startup: bool,
}

impl Scans {
    pub fn begin(&mut self, path: &Path) -> Option<Arc<AtomicBool>> {
        if self.running.contains_key(path) {
            return None;
        }
        self.pending.retain(|p| p != path);
        let token = Arc::new(AtomicBool::new(false));
        self.running.insert(path.to_owned(), token.clone());
        Some(token)
    }

    pub fn cancel(&mut self, path: &Path) {
        if let Some(stop) = self.running.remove(path) {
            stop.store(true, Ordering::Release);
        }
    }

    pub fn next(&mut self) -> Option<PathBuf> {
        if self.running.is_empty() {
            self.pending.pop_front()
        } else {
            None
        }
    }
}

impl Drop for Scans {
    fn drop(&mut self) {
        for token in self.running.values() {
            token.store(true, Ordering::Release);
        }
    }
}

impl Browser {
    pub(super) fn scan_next(&mut self, cx: &mut Context<Self>) {
        if !self.scans.startup || !self.scans.running.is_empty() || self.page.busy() {
            return;
        }
        while let Some(dir) = self.scans.next() {
            if dir == self.page.path
                || self
                    .cache
                    .iter()
                    .any(|p| p.path == dir && p.status == Status::Ready)
            {
                continue;
            }
            self.cache.retain(|p| p.path != dir);
            self.cache.push_back(Page::new(dir.clone()));
            self.load_path(dir, false, cx);
            return;
        }
        self.scans.startup = false;
        if self.prefs.start_allowed && self.prefs.background {
            self.start_refresh(cx);
        }
    }

    pub(super) fn record_scan(&mut self, path: &Path, status: String) {
        let disk = name(path);
        if let Some(row) = self
            .launch_report
            .iter_mut()
            .find(|(label, _)| label == &disk)
        {
            row.1 = status;
        } else {
            self.launch_report.push((disk, status));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DriveProgress, Ordering, Path, PathBuf, Scans, Stage, stage_fraction};

    #[core::prelude::v1::test]
    fn progress_is_monotonic_within_each_labeled_stage() {
        assert_eq!(stage_fraction(0, 0), 0.);
        assert_eq!(stage_fraction(1, 4), 0.25);
        assert_eq!(stage_fraction(9, 4), 1.);
        let mut p = DriveProgress::default();
        assert_eq!(p.stage, Stage::Listing);
        assert_eq!(p.fraction(), 0.);
        // Listed arrives before MFT traffic; MFT then owns the bar.
        p.branches(21);
        p.mft(50, 200);
        assert_eq!(p.stage, Stage::Mft);
        assert_eq!(p.fraction(), 0.25);
        p.mft(40, 200); // a repeated/lower engine count never moves back
        assert_eq!(p.fraction(), 0.25);
        p.mft(200, 200);
        assert_eq!(p.fraction(), 1.);
        // Directory fallback / snapshot reuse: real branch units.
        p.branch_done();
        assert_eq!(p.stage, Stage::Branches);
        assert!((p.fraction() - 1. / 21.).abs() < f32::EPSILON);
        for _ in 0..30 {
            p.branch_done();
        }
        assert_eq!(p.branches_done, 21);
        assert_eq!(p.fraction(), 1.);
        p.started();
        assert_eq!(p.stage, Stage::Listing);
        assert_eq!(p.fraction(), 0.);
        p.branches(0);
        p.complete();
        assert_eq!(p.fraction(), 0.);
    }

    #[core::prelude::v1::test]
    fn switching_to_a_queued_drive_promotes_only_that_drive() {
        let mut scans = Scans::default();
        let [a, b, c] = ["first", "second", "third"].map(PathBuf::from);
        scans.pending.extend([b.clone(), c.clone()]);
        let first = scans.begin(&a).unwrap();
        assert!(scans.next().is_none());
        let second = scans.begin(&b).unwrap();
        assert!(scans.begin(&a).is_none());
        assert!(!first.load(Ordering::Acquire));
        scans.cancel(&b);
        assert!(second.load(Ordering::Acquire));
        assert!(scans.next().is_none());
        scans.cancel(&a);
        assert_eq!(scans.next(), Some(c));
        assert_eq!(scans.next(), None);
    }

    #[core::prelude::v1::test]
    fn closing_or_rescanning_invalidates_only_the_old_generation() {
        let mut scans = Scans::default();
        let disk = Path::new("first");
        let old = scans.begin(disk).unwrap();
        scans.cancel(disk);
        let new = scans.begin(disk).unwrap();
        assert!(old.load(Ordering::Acquire));
        assert!(!new.load(Ordering::Acquire));
        drop(scans);
        assert!(new.load(Ordering::Acquire));
    }
}
