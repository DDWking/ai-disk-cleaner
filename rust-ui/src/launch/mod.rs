use super::*;
use dashao_huo::tr;
use std::path::Path;

pub(super) fn open(cx: &mut App) {
    let initial = size(px(1040.), px(640.));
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
    gpui_kit::open_window(opts, cx, move |window, cx| {
        cx.new(|cx| Browser::new(window, cx, width))
    })
    .detach_and_log_err(cx);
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
    use super::{Ordering, Path, PathBuf, Scans};

    #[test]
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

    #[test]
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
