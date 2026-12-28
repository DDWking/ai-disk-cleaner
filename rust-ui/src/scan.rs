use crate::index::{Total, ticks};
mod batch;
mod insights;
mod quality;
pub use quality::Diagnostics;
mod suggestions;
pub use suggestions::FolderHint;
mod timing;
pub use crate::index::{Index, IndexCache, RefreshTarget, overlaps};
use crate::model::{Entry, classify};
use crate::tr;
use std::sync::Arc;
use std::{
    fs::{self, Metadata, ReadDir},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, UNIX_EPOCH},
};
pub use timing::{local_log_root, scan_report};

/// Bounded deep findings (direct rows with facts plus actionable
/// descendants) collected once by a whole-drive scan. Shared by every
/// projected subfolder page of that volume instead of re-walking the
/// subtree — and re-probing its winners on disk — on each click.
pub type FindingRows = Arc<Vec<(Entry, crate::insight::Facts)>>;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Source {
    #[default]
    Directory,
    Mft,
    Cached,
    Incremental,
    Snapshot,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Directory => tr!("目录扫描"),
            Self::Mft => tr!("NTFS 快速扫描"),
            Self::Cached => tr!("目录索引"),
            Self::Incremental => tr!("USN 增量扫描"),
            Self::Snapshot => tr!("磁盘快照"),
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Stats {
    pub diagnostics: Diagnostics,
    /// Direct files omitted from rows. Nested files are already in folder totals.
    pub hidden_file_bytes: u64,
    pub inside_application: bool,
    pub source: Source,
    pub elapsed: Duration,
    pub mft_elapsed: Duration,
    pub measure_elapsed: Duration,
    pub insights_elapsed: Duration,
    pub journal_elapsed: Duration,
    pub snapshot_elapsed: Duration,
    pub reused: usize,
    pub changed_dirs: usize,
    pub indexed_dirs: usize,
    pub truncated: bool,
    /// Direct listing only: sizes/facts projected from a resident whole
    /// drive index plus its shared findings, no subtree measurement.
    pub projected: bool,
    pub fallback: Option<&'static str>,
    pub journal_fallback: bool,
    pub cache_error: bool,
    pub refresh_target: Option<RefreshTarget>,
}

impl Stats {
    pub fn duration_label(&self) -> String {
        match self.elapsed.as_millis() {
            0 => "<1 ms".into(),
            ms => format!("{ms} ms"),
        }
    }

    pub fn stage_label(&self, duration: Duration) -> String {
        match duration.as_millis() {
            0 => "<1 ms".into(),
            ms => format!("{ms} ms"),
        }
    }
}

fn affected_by_delta(path: &Path, changed_parents: &[PathBuf], replaced: &[PathBuf]) -> bool {
    changed_parents
        .iter()
        .any(|parent| parent == path || parent.starts_with(path))
        || replaced
            .iter()
            .any(|item| item.starts_with(path) || path.starts_with(item))
}

#[derive(Clone, Copy)]
struct ReusePlan<'a> {
    cached: Option<&'a Index>,
    incremental: bool,
    changed_parents: &'a [PathBuf],
    replaced: &'a [PathBuf],
}

pub enum Update {
    Listed(Vec<Entry>),
    /// Index in Listed, logical bytes, all descendants readable.
    Size(usize, u64, bool),
    /// Entries visited (including skips), entries skipped.
    Progress(u64, u64),
    /// Determinate stage work: units completed, total units in this stage.
    /// Currently the MFT record stream (records read, total records);
    /// directory measuring has no known total and stays with Progress.
    Work(u64, u64),
    Stats(Box<Stats>),
    Indexed(Arc<Index>),
    /// Folder sizes and the complete index are ready; deep suggestions continue.
    CapacityReady,
    /// Additional evidence for listed directories, followed by ranked descendants.
    /// Descendant sizes are already included in their listed ancestors.
    Insights(Vec<(Entry, crate::insight::Facts)>),
    Identities(Vec<(PathBuf, crate::identity::Role)>),
    Previous(Vec<(PathBuf, u64)>),
    Suggestions(Vec<(PathBuf, FolderHint)>),
    Legacy(crate::legacy::Labels),
    Done,
    Error(String),
}

#[cfg(windows)]
pub(crate) fn is_link(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
pub(crate) fn is_link(meta: &Metadata) -> bool {
    meta.is_symlink()
}

pub(crate) fn open_dir(path: &Path) -> io::Result<ReadDir> {
    // Recheck queued directories: the first listing may be minutes old.
    let meta = fs::symlink_metadata(path)?;
    if is_link(&meta) || !meta.is_dir() {
        return Err(io::Error::other(tr!("已跳过链接或非目录项")));
    }
    fs::read_dir(path)
}

pub(crate) fn open_root(path: &Path) -> io::Result<ReadDir> {
    // A folder supplied on the command line can itself be below a junction.
    let absolute = std::path::absolute(path)?;
    for parent in absolute
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if is_link(&fs::symlink_metadata(parent)?) {
            return Err(io::Error::other(tr!("路径经过链接，已停止扫描")));
        }
    }
    open_dir(&absolute)
}

struct Walker<'a, F> {
    cancel: &'a AtomicBool,
    send: F,
    visited: u64,
    skipped: u64,
    diagnostics: Diagnostics,
    reused: usize,
    reported: Instant,
}

impl<F: FnMut(Update)> Walker<'_, F> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn next_item(&mut self, dir: &mut ReadDir) -> Option<(fs::DirEntry, Metadata)> {
        while !self.cancelled() {
            let item = dir.next()?;
            self.visited += 1;
            if self.visited.is_multiple_of(128)
                && self.reported.elapsed() >= Duration::from_millis(80)
            {
                (self.send)(Update::Progress(self.visited, self.skipped));
                self.reported = Instant::now();
                if self.cancelled() {
                    return None;
                }
            }
            if let Some(entry) = self.diagnostics.entry(item) {
                return Some(entry);
            }
            self.skipped += 1;
        }
        None
    }

    fn measure(
        &mut self,
        path: &Path,
        index: &mut Index,
        id: Option<usize>,
        plan: ReusePlan<'_>,
    ) -> Total {
        let Some(dir) = self.diagnostics.open(path) else {
            self.skipped += 1;
            return Total {
                skipped: 1,
                ..Total::default()
            };
        };
        // Keep only the current chain of iterators, never a list of all files.
        let mut stack = vec![(dir, id, Total::default(), self.skipped)];
        while let Some((dir, parent, sum, _)) = stack.last_mut() {
            if self.cancelled() {
                break;
            }
            match self.next_item(dir) {
                Some((item, meta)) if meta.is_dir() => {
                    let child_path = item.path();
                    let name = item.file_name();
                    let modified = meta.modified().ok();
                    sum.facts.observe(&name, true, modified);
                    if let Some(total) = plan
                        .cached
                        .filter(|_| {
                            !plan.incremental
                                || !affected_by_delta(
                                    &child_path,
                                    plan.changed_parents,
                                    plan.replaced,
                                )
                        })
                        .and_then(|index| index.get(&child_path))
                    {
                        if plan.incremental
                            && let (Some(parent), Some(source)) = (parent.as_ref(), plan.cached)
                        {
                            // Copy a clean cached branch into the new index so
                            // the committed snapshot remains complete.
                            let _ =
                                index.copy_subtree_from(source, &child_path, *parent, self.cancel);
                        }
                        sum.add(total);
                        self.reused += 1;
                        self.diagnostics.cached =
                            self.diagnostics.cached.saturating_add(total.skipped);
                        self.skipped = self.skipped.saturating_add(total.skipped);
                        continue;
                    }
                    match self.diagnostics.open(&child_path) {
                        Some(child) => {
                            let id = parent.and_then(|p| index.insert(p, name));
                            let total = Total {
                                modified: ticks(modified),
                                ..Total::default()
                            };
                            stack.push((child, id, total, self.skipped));
                        }
                        None => self.skipped += 1,
                    }
                }
                Some((item, meta)) => {
                    sum.facts
                        .observe(&item.file_name(), false, meta.modified().ok());
                    sum.bytes = sum.bytes.saturating_add(meta.len());
                }
                None => {
                    let (_, id, mut total, before) = stack.pop().unwrap();
                    total.skipped = self.skipped - before;
                    if let Some(id) = id {
                        index.set(id, total);
                    }
                    if let Some((_, _, parent, _)) = stack.last_mut() {
                        parent.add(total);
                    } else {
                        return total;
                    }
                }
            }
        }
        Total::default()
    }
}

/// Run on a worker thread. Cancelled and failed scans never emit Done, so a
/// partial snapshot cannot be mistaken for a finished cache entry.
pub fn scan(path: &Path, cancel: &AtomicBool, mut send: impl FnMut(Update)) {
    scan_indexed(path, cancel, None, |msg| {
        if !matches!(
            msg,
            Update::Indexed(_)
                | Update::Stats(_)
                | Update::Insights(_)
                | Update::Previous(_)
                | Update::Suggestions(_)
                | Update::Identities(_)
                | Update::CapacityReady
        ) {
            send(msg);
        }
    });
}

pub fn scan_indexed(
    path: &Path,
    cancel: &AtomicBool,
    cached: Option<Arc<Index>>,
    send: impl FnMut(Update),
) {
    scan_with_mode(path, cancel, cached, false, true, None, send);
}

/// Prepare a missing drive index for AI without rebuilding a browser page.
/// The scan still validates a saved snapshot and uses the normal scan limits.
pub fn recognition_index(
    root: &Path,
    resident: Option<Arc<Index>>,
    cancel: &AtomicBool,
) -> Result<Option<Arc<Index>>, String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let mut wide: Vec<_> = root.as_os_str().encode_wide().collect();
        // GetDriveTypeW only recognizes subdirectory paths reliably
        // with a trailing backslash; folder scopes have none.
        if wide.last().copied() != Some(0x5C) {
            wide.push(0x5C);
        }
        wide.push(0);
        // SAFETY: wide is the NUL-terminated drive root.
        if !matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, 2 | 3) {
            return Err(tr!("仅支持本机磁盘识别").into());
        }
    }
    if cancel.load(Ordering::Acquire) || resident.is_some() {
        return Ok(resident);
    }
    let cached = Index::load(root, true).map(|(index, _)| Arc::new(index));
    let mut index = None;
    let mut error = None;
    let mut done = false;
    scan_with_mode(root, cancel, cached, true, true, None, |msg| match msg {
        Update::Indexed(snapshot) => index = Some(snapshot),
        Update::Error(reason) => error = Some(reason),
        Update::Done => done = true,
        _ => (),
    });
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    if let Some(reason) = error {
        return Err(reason);
    }
    index
        .filter(|_| done)
        .map(Some)
        .ok_or_else(|| tr!("未能建立完整的磁盘目录索引").into())
}

/// A real virtual environment layout (pyvenv.cfg with Scripts and Lib) is
/// structural evidence, independent of the folder name.
pub(crate) fn python_env_root(path: &Path, stop: &AtomicBool) -> bool {
    if path.parent().is_none() || stop.load(Ordering::Relaxed) {
        return false;
    }
    let Ok(items) = open_dir(path) else {
        return false;
    };
    let (mut cfg, mut scripts, mut lib) = (false, false, false);
    for item in items.take(96).flatten() {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let name = item.file_name();
        let name = name.to_string_lossy();
        if name.eq_ignore_ascii_case("pyvenv.cfg") {
            cfg = true;
        } else if name.eq_ignore_ascii_case("Scripts") {
            scripts = true;
        } else if name.eq_ignore_ascii_case("Lib") {
            lib = true;
        }
        if cfg && scripts && lib {
            return true;
        }
    }
    false
}

fn sibling_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// Structural protection for a directory selected as an ancestor or
/// parent. Reads only bounded direct metadata; never reads file
/// contents. The high-risk verdicts (game save,
/// database, disk image) are charged only to `target` itself when it is a
/// direct child of `path`. Unrelated siblings must not condemn a target:
/// a whole `Downloads` folder containing one stray `.sav` used to block
/// every archive beside it, and an app folder's own `.db` used to block
/// its sibling `Crashpad`/`Cache` children. The application-layout
/// verdict still uses every sibling, because that is the evidence that
/// `path` is an installation root. Selecting a parent tree that contains
/// a save/database is still caught during the recursive walk, and a
/// target that *is* the save/database (or sits directly under the folder
/// holding it) is still charged here.
pub(crate) fn protected_directory_for(
    path: &Path,
    target: Option<&Path>,
    stop: &AtomicBool,
) -> Option<&'static str> {
    if path.parent().is_none() || stop.load(Ordering::Relaxed) {
        return None;
    }
    let Ok(items) = open_dir(path) else {
        return None;
    };
    let target_key = target.map(sibling_key);
    let mut facts = crate::insight::Facts::default();
    let mut target_facts = crate::insight::Facts::default();
    for item in items.take(256).flatten() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(ty) = item.file_type() else { continue };
        if ty.is_file() || ty.is_dir() {
            facts.observe(&item.file_name(), ty.is_dir(), None);
            if target_key
                .as_deref()
                .is_some_and(|key| sibling_key(&item.path()) == key)
            {
                target_facts.observe(&item.file_name(), ty.is_dir(), None);
            }
        }
    }
    if facts.application(path) {
        return Some(crate::model::component().2);
    }
    let facts = &target_facts;
    let lower = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    if facts.game_save() {
        return Some(tr!(
            "包含游戏存档或玩家资料。请先通过游戏内备份或云同步核对进度。"
        ));
    }
    if facts.database()
        && [
            "appdata",
            "programdata",
            "database",
            "databases",
            "storage",
            "knowledgebase",
        ]
        .iter()
        .any(|part| lower.split('\\').any(|s| s == *part))
    {
        return Some(tr!(
            "包含应用或知识库数据库，删除可能丢失用户数据。请通过所属软件备份或管理。"
        ));
    }
    if facts.disk_image()
        && ["android", "sdk", "system-images", "emulator"]
            .iter()
            .any(|part| lower.split('\\').any(|s| s == *part))
    {
        return Some(tr!(
            "Android SDK 或模拟器系统镜像，请通过 SDK Manager 管理。"
        ));
    }
    None
}

/// Check a custom installation when entering it without a drive index, or
/// validating an old selection. Only inspect bounded names/metadata, never
/// file contents. A shallow component-layout probe catches bin/lib/jbr/...
/// roots such as JetBrains, Qt, Visual Studio and Windows Kits that keep
/// executables one or two directories below the installation root.
pub(crate) fn application_root(path: &Path, stop: &AtomicBool) -> bool {
    if path.parent().is_none() || stop.load(Ordering::Relaxed) {
        return false;
    }
    let Ok(items) = open_dir(path) else {
        return false;
    };
    let mut facts = crate::insight::Facts::default();
    let mut children = Vec::new();
    for item in items.take(512).flatten() {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(ty) = item.file_type() else { continue };
        if ty.is_file() || ty.is_dir() {
            facts.observe(&item.file_name(), ty.is_dir(), None);
            if ty.is_dir() && children.len() < 16 {
                let lower = item.file_name().to_string_lossy().to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "bin"
                        | "lib"
                        | "libs"
                        | "jbr"
                        | "plugins"
                        | "resources"
                        | "locales"
                        | "apps"
                        | "runtime"
                        | "runtimes"
                        | "engine"
                        | "common7"
                        | "ide"
                        | "tools"
                        | "x64"
                        | "x86"
                        | "win64"
                ) || crate::insight::version(&lower).is_some()
                {
                    children.push(item.path());
                }
            }
        }
    }
    if facts.application(path) {
        return true;
    }
    // A shallow second level (version/bin or Tools/bin) without reading file
    // data. Budgets keep preflight responsive on unusual directory trees.
    let mut queue: Vec<(PathBuf, u8)> = children.into_iter().map(|p| (p, 1)).collect();
    let mut visited = 0usize;
    while let Some((parent, depth)) = queue.pop() {
        if stop.load(Ordering::Relaxed) || visited >= 24 {
            break;
        }
        visited += 1;
        let Ok(dir) = open_dir(&parent) else { continue };
        let mut child_facts = crate::insight::Facts::default();
        let mut next = Vec::new();
        for item in dir.take(128).flatten() {
            let Ok(ty) = item.file_type() else { continue };
            if ty.is_file() || ty.is_dir() {
                child_facts.observe(&item.file_name(), ty.is_dir(), None);
                if ty.is_dir() && depth < 2 && next.len() < 8 {
                    let lower = item.file_name().to_string_lossy().to_ascii_lowercase();
                    if matches!(
                        lower.as_str(),
                        "bin" | "lib" | "libs" | "jbr" | "plugins" | "tools" | "x64" | "x86"
                    ) {
                        next.push(item.path());
                    }
                }
            }
        }
        // A component leaf with binaries contributes executable/library
        // evidence to the installation root without exporting names.
        if child_facts.has_public_binaries() {
            facts.absorb_component();
        }
        for child in next {
            queue.push((child, depth + 1));
        }
    }
    facts.application(path)
}

fn scan_with_mode(
    path: &Path,
    cancel: &AtomicBool,
    mut cached: Option<Arc<Index>>,
    background: bool,
    allow_fresh_snapshot: bool,
    project: Option<(Arc<Index>, FindingRows)>,
    mut send: impl FnMut(Update),
) {
    let started = Instant::now();
    let mut stats = Stats::default();
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let volume_root = path.parent().is_none();
    // Projection serves subfolders only: a complete resident drive index
    // plus the findings from that same scan. The volume root itself
    // always goes through the ordinary snapshot/journal path.
    let (project_index, project_rows) = match project {
        Some((index, rows)) if !volume_root => (Some(index), Some(rows)),
        _ => (None, None),
    };
    if let Some(index) = &project_index {
        cached = Some(index.clone());
        stats.projected = true;
        stats.source = Source::Cached;
    }
    if volume_root {
        cached = cached.filter(|index| index.root() == path && index.is_complete());
    }
    let index_root = cached.as_ref().is_none_or(|index| index.root() == path);
    let journal_started = Instant::now();
    let scan_cursor = if volume_root {
        crate::index::journal::capture(path)
    } else {
        None
    };
    let mut changed_dirs = Vec::new();
    let mut replaced_dirs = Vec::new();
    let mut incremental = false;
    if volume_root && let Some(previous) = cached.as_ref() {
        let fresh_snapshot = previous.snapshot_fresh();
        match (previous.cursor(), scan_cursor) {
            (Some(since), Some(until)) => {
                if let Some(delta) = crate::index::journal::changes(path, since, until, cancel) {
                    if !delta.parents.is_empty() || !delta.replaced.is_empty() {
                        changed_dirs = delta.parents;
                        replaced_dirs = delta.replaced;
                        incremental = true;
                        stats.source = Source::Incremental;
                    } else {
                        stats.source = Source::Cached;
                    }
                } else if fresh_snapshot && allow_fresh_snapshot {
                    stats.source = Source::Snapshot;
                    stats.journal_fallback = true;
                } else {
                    cached = None;
                    stats.journal_fallback = true;
                }
            }
            _ if fresh_snapshot && allow_fresh_snapshot => {
                // A recent snapshot without a USN cursor retains the same
                // bounded freshness guarantee as older releases.
                stats.source = Source::Snapshot;
                stats.journal_fallback = true;
            }
            _ => {
                cached = None;
                stats.journal_fallback = true;
            }
        }
    }
    stats.journal_elapsed = journal_started.elapsed();
    stats.changed_dirs = changed_dirs.len() + replaced_dirs.len();
    if cached.is_some() && !volume_root {
        stats.source = Source::Cached;
    }
    let mut fresh = Index::new(path);
    fresh.set_cursor(scan_cursor);
    let mut root = match open_root(path) {
        Ok(dir) => dir,
        Err(error) => {
            stats.diagnostics.record_error(&error);
            stats.elapsed = started.elapsed();
            send(Update::Stats(Box::new(stats)));
            send(Update::Progress(0, 1));
            send(Update::Error(error.to_string()));
            return;
        }
    };
    let mut walker = Walker {
        cancel,
        send,
        visited: 0,
        skipped: 0,
        diagnostics: Diagnostics::default(),
        reused: 0,
        reported: Instant::now(),
    };
    let mut entries = Vec::new();
    let mut folders = Vec::new();
    let mut scope_facts = crate::insight::Facts::default();
    while let Some((item, meta)) = walker.next_item(&mut root) {
        let path = item.path();
        let is_dir = meta.is_dir();
        if !volume_root {
            scope_facts.observe(&item.file_name(), is_dir, None);
        }
        // NTFS directory enumeration can lag the directory handle after a
        // child has been added. Refresh visible directories only.
        let modified = if is_dir {
            fs::symlink_metadata(&path)
                .ok()
                .filter(|m| m.is_dir() && !is_link(m))
                .and_then(|m| m.modified().ok())
        } else {
            meta.modified().ok()
        };
        if !is_dir
            && crate::model::hidden_file(&path)
            && !crate::model::historical_installer(&path, modified, meta.len())
        {
            stats.hidden_file_bytes = stats.hidden_file_bytes.saturating_add(meta.len());
            continue;
        }
        if is_dir {
            folders.push((entries.len(), path.clone(), modified));
        }
        let (kind, advice) = classify(&path, is_dir, modified);
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            path,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            complete: !is_dir,
            modified,
            kind,
            advice,
        });
    }
    drop(root);
    if walker.cancelled() {
        return;
    }
    // Keep the same component lock when opening a subfolder directly. The
    // normal navigation path uses the in-memory index for every ancestor.
    stats.inside_application = !volume_root
        && (scope_facts.application(path)
            || path
                .ancestors()
                .skip(1)
                .take_while(|p| p.parent().is_some())
                .any(|p| {
                    cached
                        .as_deref()
                        .and_then(|index| index.get(p))
                        .map_or_else(|| application_root(p, cancel), |t| t.facts.application(p))
                }));
    if walker.cancelled() {
        return;
    }
    if stats.hidden_file_bytes > 0 || stats.inside_application {
        (walker.send)(Update::Stats(Box::new(stats.clone())));
    }
    (walker.send)(Update::Listed(entries));
    if walker.cancelled() {
        return;
    }
    let mut mft_index = None;
    #[cfg(windows)]
    if cached.is_none() && volume_root && !folders.is_empty() {
        let mft_started = Instant::now();
        let mut reported = Instant::now();
        let result = crate::mft::scan(
            path,
            cancel,
            &mut walker.diagnostics.mft_orphans,
            |done, total| {
                if reported.elapsed() >= Duration::from_millis(80) {
                    stats.source = Source::Mft;
                    stats.mft_elapsed = mft_started.elapsed();
                    stats.elapsed = started.elapsed();
                    (walker.send)(Update::Stats(Box::new(stats.clone())));
                    (walker.send)(Update::Progress(done, walker.skipped));
                    (walker.send)(Update::Work(done, total));
                    reported = Instant::now();
                }
            },
        );
        if walker.cancelled() {
            return;
        }
        match result {
            Ok((index, count)) if index.is_complete() => {
                let mut index = index;
                index.set_cursor(scan_cursor);
                stats.source = Source::Mft;
                stats.mft_elapsed = mft_started.elapsed();
                walker.visited = count;
                let index = Arc::new(index);
                cached = Some(index.clone());
                mft_index = Some(index);
            }
            Ok(_) => {
                stats.source = Source::Directory;
                stats.fallback = Some(tr!("目录索引超出预算"));
                stats.mft_elapsed = mft_started.elapsed();
                (walker.send)(Update::Progress(walker.visited, walker.skipped));
            }
            Err(reason) => {
                stats.source = Source::Directory;
                stats.fallback = Some(reason);
                stats.mft_elapsed = mft_started.elapsed();
                (walker.send)(Update::Progress(walker.visited, walker.skipped));
            }
        }
    }
    stats.diagnostics = walker.diagnostics;
    (walker.send)(Update::Stats(Box::new(stats.clone())));
    // Allocate the top level before descending so one large subtree cannot
    // evict later siblings from the snapshot budget.
    let measure_started = Instant::now();
    let pending: Vec<_> = folders
        .iter()
        .map(|(row, path, modified)| {
            let total = cached.as_ref().and_then(|snapshot| {
                (!incremental || !affected_by_delta(path, &changed_dirs, &replaced_dirs))
                    .then(|| snapshot.get(path))
                    .flatten()
            });
            let id = if total.is_none() {
                let id = path.file_name().and_then(|s| fresh.insert(0, s.to_owned()));
                if let Some(id) = id {
                    fresh.set_modified(id, ticks(*modified));
                }
                id
            } else {
                None
            };
            (*row, path, id, total)
        })
        .collect();
    let mut work = Vec::new();
    for (index, folder, id, total) in pending {
        if walker.cancelled() {
            return;
        }
        if let Some(total) = total {
            if mft_index.is_none() {
                walker.reused += 1;
                walker.diagnostics.cached = walker.diagnostics.cached.saturating_add(total.skipped);
            } else {
                // The validated MFT index excludes only reparse points.
                walker.diagnostics.links = walker.diagnostics.links.saturating_add(total.skipped);
            }
            walker.skipped = walker.skipped.saturating_add(total.skipped);
            if volume_root
                && incremental
                && mft_index.is_none()
                && let Some(source) = cached.as_deref()
            {
                let _ = fresh.copy_subtree_from(source, folder, 0, cancel);
            }
            (walker.send)(Update::Size(index, total.bytes, total.skipped == 0));
        } else {
            work.push((index, folder.clone(), id));
        }
    }
    if cached.is_none() && volume_root && !work.is_empty() {
        // Background refreshes still fan out, with a smaller reader pool.
        batch::measure(&mut walker, &mut fresh, work, background);
    } else {
        for (row, folder, id) in work {
            if walker.cancelled() {
                return;
            }
            let total = walker.measure(
                &folder,
                &mut fresh,
                id,
                ReusePlan {
                    cached: cached.as_deref(),
                    incremental,
                    changed_parents: &changed_dirs,
                    replaced: &replaced_dirs,
                },
            );
            if walker.cancelled() {
                return;
            }
            if let Some(id) = id {
                fresh.set(id, total);
            }
            (walker.send)(Update::Size(row, total.bytes, total.skipped == 0));
        }
    }
    stats.diagnostics = walker.diagnostics;
    stats.measure_elapsed = measure_started.elapsed();
    if cached.is_some() && mft_index.is_none() {
        stats.reused = walker.reused;
    }
    if walker.cancelled() {
        return;
    }
    let fresh = Arc::new(fresh);
    // A projected page never replaces the resident whole-drive index with
    // its partial subfolder map; the shared index stays authoritative.
    let publish_index = if project_index.is_some() {
        None
    } else if let Some(index) = mft_index {
        Some(index)
    } else if index_root && !incremental && cached.is_some() {
        cached.clone()
    } else if index_root && fresh.is_complete() {
        Some(fresh.clone())
    } else {
        None
    };
    stats.truncated = if let Some(index) = &project_index {
        !index.is_complete()
    } else {
        !fresh.is_complete()
            || publish_index
                .as_ref()
                .is_some_and(|index| !index.is_complete())
    };
    if let Some(index) = &project_index {
        stats.indexed_dirs = index.directories();
    } else if let Some(index) = &publish_index {
        stats.indexed_dirs = index.directories();
    }
    stats.elapsed = started.elapsed();
    (walker.send)(Update::Stats(Box::new(stats.clone())));
    if let Some(index) = &publish_index {
        (walker.send)(Update::Indexed(index.clone()));
    }
    if !walker.cancelled() {
        (walker.send)(Update::CapacityReady);
    }
    if !walker.cancelled() {
        (walker.send)(Update::Progress(walker.visited, walker.skipped));
    }
    if walker.cancelled() {
        return;
    }
    let analysis_started = Instant::now();
    if !background && stats.inside_application {
        // Installed applications don't collect cleanup findings. Still identify
        // their direct Python runtimes from the in-memory directory structure.
        let mut roles = Vec::new();
        for (_, folder, _) in &folders {
            if !folder
                .file_name()
                .is_some_and(crate::model::python_env_name)
            {
                continue;
            }
            let index = if fresh.get(folder).is_some() {
                &*fresh
            } else if let Some(index) = cached.as_deref() {
                index
            } else {
                continue;
            };
            if let Some(role) = crate::identity::python_runtime(folder, index) {
                roles.push((folder.clone(), role));
            }
        }
        if !roles.is_empty() {
            (walker.send)(Update::Identities(roles));
        }
    }
    if !background && !folders.is_empty() && !stats.inside_application {
        if let (Some(index), Some(findings)) = (&project_index, &project_rows) {
            // Direct projection: facts/sizes come from the shared index,
            // deep rows are filtered from the shared findings. No subtree
            // traversal and no per-winner live probes on this click; only
            // direct folders absent from the index were measured above.
            let (rows, roles) =
                insights::projected(path, &folders, index, &fresh, findings, cancel);
            if walker.cancelled() {
                return;
            }
            (walker.send)(Update::Identities(roles));
            let suggestions = suggestions::collect(path, &rows, index, Some(index), cancel);
            if walker.cancelled() {
                return;
            }
            if !suggestions.is_empty() {
                (walker.send)(Update::Suggestions(suggestions));
            }
            (walker.send)(Update::Insights(rows));
            if walker.cancelled() {
                return;
            }
        } else {
            let (rows, roles) = if let Some(index) = publish_index.as_deref() {
                insights::collect(folders, index, None, &[], &[], volume_root, cancel)
            } else {
                insights::collect(
                    folders,
                    &fresh,
                    cached.as_deref(),
                    &changed_dirs,
                    &replaced_dirs,
                    volume_root,
                    cancel,
                )
            };
            if walker.cancelled() {
                return;
            }
            (walker.send)(Update::Identities(roles));
            let suggestions = suggestions::collect(
                path,
                &rows,
                publish_index.as_deref().unwrap_or(&fresh),
                cached.as_deref(),
                cancel,
            );
            if walker.cancelled() {
                return;
            }
            if !suggestions.is_empty() {
                (walker.send)(Update::Suggestions(suggestions));
            }
            (walker.send)(Update::Insights(rows));
            if walker.cancelled() {
                return;
            }
        }
    }
    stats.insights_elapsed = analysis_started.elapsed();
    stats.elapsed = started.elapsed();
    (walker.send)(Update::Stats(Box::new(stats.clone())));
    if !walker.cancelled() {
        (walker.send)(Update::Done);
    }
}

// Serialize writes and invalidation across worker generations. A cancelled
// worker must never replace an explicit refresh with an older snapshot.
pub(crate) static SNAPSHOT_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Rescan a previously restored volume on a worker, preserving the old snapshot
/// until a complete replacement is available. Explicit refresh invalidates it.
pub fn refresh_snapshot(
    target: &RefreshTarget,
    stop: &AtomicBool,
) -> Result<Option<Arc<Index>>, String> {
    // Rapidly toggling the preference must never run two scans concurrently.
    static WORKER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _worker = WORKER.lock().unwrap_or_else(|p| p.into_inner());
    if stop.load(Ordering::Acquire) || !target.current() {
        return Ok(None);
    }
    let cached = Index::load(target.root(), true).map(|(index, _)| Arc::new(index));
    let mut index = None;
    let mut done = false;
    let mut error = None;
    scan_with_mode(
        target.root(),
        stop,
        cached,
        true,
        false,
        None,
        |msg| match msg {
            Update::Progress(..) => std::thread::sleep(Duration::from_millis(20)),
            Update::Indexed(snapshot) => index = Some(snapshot),
            Update::Done => done = true,
            Update::Error(reason) => error = Some(reason),
            _ => (),
        },
    );
    if let Some(reason) = error {
        return Err(reason);
    }
    let Some(index) = index.filter(|v| done && v.directories() != 0) else {
        return Ok(None);
    };
    target
        .replace(&index, stop)
        .map(|ok| ok.then_some(index))
        .map_err(|e| e.to_string())
}

pub fn forget_volume(path: &Path) -> bool {
    let _guard = SNAPSHOT_GATE.lock().unwrap_or_else(|p| p.into_inner());
    path.ancestors()
        .last()
        .is_some_and(|root| Index::forget(root).is_ok())
}

pub fn browse(
    path: &Path,
    cancel: &AtomicBool,
    mut cached: Option<Arc<Index>>,
    refresh: bool,
    mut send: impl FnMut(Update),
) {
    let started = Instant::now();
    let snapshot_started = Instant::now();
    let mut target = None;
    let volume_root = path.parent().is_none();
    let mut cache_error = false;
    if refresh || (cached.is_none() && volume_root) {
        let _guard = SNAPSHOT_GATE.lock().unwrap_or_else(|p| p.into_inner());
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        cached = None;
        if volume_root {
            // Decode once. Only the fresh-snapshot fallback below gets a
            // refresh ticket; stale indexes must pass journal verification.
            if let Some((index, ticket)) = Index::load(path, true) {
                cached = Some(Arc::new(index));
                target = Some(ticket);
            }
        } else if let Some(root) = path.ancestors().last() {
            // A subtree refresh can't update all cached ancestor totals.
            cache_error = Index::forget(root).is_err();
        }
    }
    // A verified snapshot can serve as the previous baseline even if its
    // directory contents must be rescanned. Do not clone the entire index.
    let mut previous = if volume_root {
        cached.as_ref().filter(|old| old.root() == path).map(|old| {
            old.children_of(path)
                .filter(|(_, total)| total.skipped == 0)
                .take(4096)
                .map(|(name, total)| (path.join(name), total.bytes))
                .collect::<Vec<_>>()
        })
    } else {
        None
    };
    let snapshot_load_elapsed = snapshot_started.elapsed();
    let mut snapshot = None;
    let mut stats = Stats::default();
    let mut counts = (0, 0);
    scan_with_mode(
        path,
        cancel,
        cached,
        false,
        !refresh,
        None,
        |msg| match msg {
            Update::Progress(visited, skipped) => {
                counts = (visited, skipped);
                send(Update::Progress(visited, skipped));
            }
            Update::Indexed(index) => {
                snapshot = Some(index.clone());
                send(Update::Indexed(index));
            }
            Update::Stats(mut current) => {
                if current.source == Source::Snapshot {
                    current.refresh_target = target.clone();
                }
                current.snapshot_elapsed = current
                    .snapshot_elapsed
                    .saturating_add(snapshot_load_elapsed);
                current.cache_error = cache_error;
                stats = (*current).clone();
                send(Update::Stats(current));
            }
            Update::Done => {
                if let Some(index) = snapshot.take() {
                    if volume_root {
                        let persist_started = Instant::now();
                        let _guard = SNAPSHOT_GATE.lock().unwrap_or_else(|p| p.into_inner());
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let measured = !matches!(stats.source, Source::Cached | Source::Snapshot);
                        if measured {
                            stats.cache_error |= index.persist().is_err();
                        }
                        match index.growth_history(
                            measured,
                            previous.as_deref().unwrap_or_default(),
                            cancel,
                        ) {
                            Ok(rows) => previous = Some(rows),
                            Err(_) => stats.cache_error = true,
                        }
                        stats.snapshot_elapsed = stats
                            .snapshot_elapsed
                            .saturating_add(persist_started.elapsed());
                        if measured {
                            stats.refresh_target = None;
                        }
                    }
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                }
                let labels = crate::legacy::Labels::load(path);
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(prior) = previous.take().filter(|items| !items.is_empty()) {
                    send(Update::Previous(prior));
                }
                send(Update::Legacy(labels));
                stats.elapsed = started.elapsed();
                send(Update::Stats(Box::new(stats.clone())));
                send(Update::Done);
                timing::record(path, cancel, refresh, &stats, counts);
            }
            other => send(other),
        },
    );
}

/// Present one already-indexed folder from the scan snapshot that covered
/// it: only this folder's direct listing is read from disk. Directory
/// sizes and subtree facts come from the shared whole-volume index, deep
/// rows are filtered from the findings that same scan collected, and only
/// direct folders the index does not cover (created since) are measured.
/// Callers must use `browse` instead when the index is incomplete, does
/// not cover `path`, or no findings are available for its volume.
pub fn browse_projected(
    path: &Path,
    cancel: &AtomicBool,
    index: Arc<Index>,
    findings: FindingRows,
    mut send: impl FnMut(Update),
) {
    let started = Instant::now();
    let mut stats = Stats::default();
    let mut counts = (0, 0);
    scan_with_mode(
        path,
        cancel,
        Some(index.clone()),
        false,
        false,
        Some((index, findings)),
        |msg| match msg {
            Update::Progress(visited, skipped) => {
                counts = (visited, skipped);
                send(Update::Progress(visited, skipped));
            }
            Update::Stats(current) => {
                stats = (*current).clone();
                send(Update::Stats(current));
            }
            Update::Done => {
                let labels = crate::legacy::Labels::load(path);
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                send(Update::Legacy(labels));
                stats.elapsed = started.elapsed();
                send(Update::Stats(Box::new(stats.clone())));
                send(Update::Done);
                timing::record(path, cancel, false, &stats, counts);
            }
            other => send(other),
        },
    );
}

/// Synthetic file rows use a non-filesystem namespace on Windows. No scan,
/// directory creation or real path lookup is needed to populate the table.
pub fn sample() -> Vec<Entry> {
    const TYPES: [(&str, &str); 8] = [
        ("会议纪要", "docx"),
        ("桌面录制", "mp4"),
        ("项目归档", "zip"),
        ("故障转储", "dmp"),
        ("旅行照片", "jpg"),
        ("工作笔记", "txt"),
        ("产品原型", "pdf"),
        ("播客音频", "mp3"),
    ];
    (0..100_000_u64)
        .map(|n| {
            let (label, ext) = TYPES[n as usize % TYPES.len()];
            let name = format!("{label}-{:06}.{ext}", n + 1);
            let path = PathBuf::from("<示例>").join(&name);
            let modified =
                Some(UNIX_EPOCH + Duration::from_secs(1_796_601_600 - n * 379 % 63_072_000));
            let (kind, advice) = classify(&path, false, modified);
            Entry {
                name,
                path,
                is_dir: false,
                size: 1024 + (n * 2_654_435_761 % 268_435_399),
                complete: true,
                modified,
                kind,
                advice,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_after_listing_never_completes_or_measures_children() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let cancel = AtomicBool::new(false);
        scan(&root, &cancel, |msg| match msg {
            Update::Listed(_) => cancel.store(true, Ordering::Relaxed),
            Update::Progress(..) => (),
            _ => panic!("unexpected scan result"),
        });
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn directory_link_is_not_traversed_or_accepted_as_a_root() {
        let root = std::env::temp_dir().join(format!("scan-link-{}", std::process::id()));
        let link = root.join("alias");
        let target = root.join("target");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&target).unwrap();
        #[cfg(windows)]
        let result = std::os::windows::fs::symlink_dir(&target, &link);
        #[cfg(not(windows))]
        let result = std::os::unix::fs::symlink(&target, &link);
        if let Err(err) = result {
            fs::remove_dir(target).unwrap();
            fs::remove_dir(root).unwrap();
            // Creating symlinks on Windows can require Developer Mode.
            if cfg!(windows) && err.raw_os_error() == Some(1314) {
                return;
            }
            panic!("{err}");
        }
        let mut counts = (0, 0);
        scan(&root, &AtomicBool::new(false), |update| {
            if let Update::Progress(visited, skipped) = update {
                counts = (visited, skipped);
            }
        });
        let rejected = open_root(&link).is_err();
        #[cfg(windows)]
        fs::remove_dir(link).unwrap();
        #[cfg(not(windows))]
        fs::remove_file(link).unwrap();
        fs::remove_dir(target).unwrap();
        fs::remove_dir(root).unwrap();
        assert!(rejected);
        assert_eq!(counts, (2, 1));
    }

    #[test]
    fn after_cleanup_recounts_ancestors_and_recreated_folder_but_reuses_siblings() {
        let root = std::env::temp_dir().join(format!("index-delta-{}", std::process::id()));
        let parent = root.join("parent");
        let changed = parent.join("changed");
        let clean = parent.join("clean");
        let other = root.join("other");
        let bin = root.join("$Recycle.Bin");
        fs::create_dir(&root).unwrap();
        for dir in [&parent, &changed, &clean, &other, &bin] {
            fs::create_dir(dir).unwrap();
        }
        for dir in [&changed, &clean, &other] {
            fs::write(dir.join("data"), b"1234567").unwrap();
        }
        let stop = AtomicBool::new(false);
        let mut cache = IndexCache::default();
        scan_indexed(&root, &stop, None, |event| {
            if let Update::Indexed(index) = event {
                cache.remember(index)
            }
        });
        fs::rename(changed.join("data"), bin.join("old")).unwrap();
        fs::remove_dir(&changed).unwrap();
        fs::create_dir(&changed).unwrap();
        fs::write(changed.join("data"), b"12").unwrap();
        cache.changed(&changed);
        cache.changed(&bin);
        assert!(cache.find(&changed).is_none());
        assert!(cache.find(&parent).unwrap().get(&parent).is_none());
        let mut rows = vec![];
        let mut visited = 0;
        let mut reused = 0;
        scan_indexed(&root, &stop, cache.find(&root), |event| match event {
            Update::Listed(entries) => rows = entries,
            Update::Size(i, n, true) => rows[i].size = n,
            Update::Progress(n, _) => visited = n,
            Update::Stats(stats) => reused = stats.reused,
            _ => (),
        });
        let size = |p: &Path| rows.iter().find(|r| r.path == p).unwrap().size;
        assert_eq!((size(&parent), size(&bin), size(&other)), (9, 7, 7));
        // Root: 3 entries, parent: 2, changed and bin: 1 each. No clean subtree reads.
        assert_eq!(visited, 7);
        // Both root/other and parent/clean are reused, at different depths.
        assert_eq!(reused, 2);
        for dir in [&changed, &clean, &other] {
            fs::remove_file(dir.join("data")).unwrap();
        }
        fs::remove_file(bin.join("old")).unwrap();
        for dir in [&changed, &clean, &parent, &other, &bin, &root] {
            fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn cached_subfolder_reads_immediate_entries_without_rewalking_grandchildren() {
        let root = std::env::temp_dir().join(format!("index-scan-{}", std::process::id()));
        let parent = root.join("parent");
        let child = parent.join("child");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&parent).unwrap();
        fs::create_dir(&child).unwrap();
        fs::write(child.join("core.dll"), b"1234567").unwrap();
        let mut snapshot = None;
        let stop = AtomicBool::new(false);
        scan_indexed(&root, &stop, None, |event| {
            if let Update::Indexed(index) = event {
                snapshot = Some(index);
            }
        });
        let mut result = None;
        let mut visited = 0;
        let mut reused = 0;
        scan_indexed(&parent, &stop, snapshot, |event| match event {
            Update::Size(_, size, complete) => result = Some((size, complete)),
            Update::Progress(count, _) => visited = count,
            Update::Stats(stats) => reused = stats.reused,
            _ => (),
        });
        scan_indexed(&root, &stop, None, |event| match event {
            Update::Size(..) => stop.store(true, Ordering::Relaxed),
            Update::Indexed(_) | Update::Done => panic!("cancelled scans must not publish"),
            _ => (),
        });
        fs::remove_file(child.join("core.dll")).unwrap();
        for dir in [child, parent, root] {
            fs::remove_dir(dir).unwrap();
        }
        assert_eq!(result, Some((7, true)));
        assert_eq!((visited, reused), (1, 1));
    }

    #[test]
    fn incremental_measure_recounts_changed_branch_and_copies_clean_sibling() {
        let root = std::env::temp_dir().join(format!("incremental-scan-{}", std::process::id()));
        let changed = root.join("changed");
        let nested = changed.join("nested");
        let stable = changed.join("stable");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&stable).unwrap();
        fs::write(nested.join("data"), b"123").unwrap();
        fs::write(stable.join("data"), b"1234567").unwrap();

        let mut cached = Index::new(&root);
        let changed_id = cached.insert(0, "changed".into()).unwrap();
        let nested_id = cached.insert(changed_id, "nested".into()).unwrap();
        let stable_id = cached.insert(changed_id, "stable".into()).unwrap();
        cached.set(
            nested_id,
            Total {
                bytes: 3,
                ..Total::default()
            },
        );
        cached.set(
            stable_id,
            Total {
                bytes: 7,
                ..Total::default()
            },
        );
        cached.set(
            changed_id,
            Total {
                bytes: 10,
                ..Total::default()
            },
        );

        fs::write(nested.join("data"), b"12345").unwrap();
        let changed_parents = [nested.clone()];
        let stop = AtomicBool::new(false);
        let mut walker = Walker {
            cancel: &stop,
            send: |_| (),
            visited: 0,
            skipped: 0,
            diagnostics: Diagnostics::default(),
            reused: 0,
            reported: Instant::now(),
        };
        let mut fresh = Index::new(&root);
        let fresh_changed = fresh.insert(0, "changed".into()).unwrap();
        let total = walker.measure(
            &changed,
            &mut fresh,
            Some(fresh_changed),
            ReusePlan {
                cached: Some(&cached),
                incremental: true,
                changed_parents: &changed_parents,
                replaced: &[],
            },
        );
        fresh.set(fresh_changed, total);

        fs::remove_file(nested.join("data")).unwrap();
        fs::remove_file(stable.join("data")).unwrap();
        fs::remove_dir(&nested).unwrap();
        fs::remove_dir(&stable).unwrap();
        fs::remove_dir(&changed).unwrap();
        fs::remove_dir(&root).unwrap();

        assert_eq!(total.bytes, 12);
        assert_eq!(walker.visited, 3);
        assert_eq!(walker.reused, 1);
        assert_eq!(fresh.get(&nested).unwrap().bytes, 5);
        assert_eq!(fresh.get(&stable).unwrap().bytes, 7);
    }

    #[test]
    fn incremental_rename_delete_and_same_name_replacement_match_full_scan() {
        let root = std::env::temp_dir().join(format!("delta-replace-{}", std::process::id()));
        let parent = root.join("projects");
        let original = parent.join("current");
        let moved = parent.join("archived");
        let deleted = parent.join("obsolete");
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(original.join("src")).unwrap();
        fs::create_dir(&deleted).unwrap();
        fs::write(original.join("src/data"), b"old").unwrap();
        fs::write(deleted.join("data"), b"gone").unwrap();
        let stop = AtomicBool::new(false);
        let baseline = || {
            let mut result = None;
            scan_indexed(&root, &stop, None, |event| {
                if let Update::Indexed(index) = event {
                    result = Some(index);
                }
            });
            result.unwrap()
        };
        let cached = baseline();
        fs::rename(&original, &moved).unwrap();
        fs::remove_file(deleted.join("data")).unwrap();
        fs::remove_dir(&deleted).unwrap();
        fs::create_dir_all(original.join("src")).unwrap();
        fs::write(original.join("src/data"), b"new content").unwrap();
        let expected = baseline();
        let mut fresh = Index::new(&root);
        let id = fresh.insert(0, "projects".into()).unwrap();
        let mut walker = Walker {
            cancel: &stop,
            send: |_| (),
            visited: 0,
            skipped: 0,
            diagnostics: Diagnostics::default(),
            reused: 0,
            reported: Instant::now(),
        };
        let total = walker.measure(
            &parent,
            &mut fresh,
            Some(id),
            ReusePlan {
                cached: Some(&cached),
                incremental: true,
                changed_parents: std::slice::from_ref(&parent),
                replaced: &[original.clone(), moved.clone()],
            },
        );
        fresh.set(id, total);
        for dir in [&original, &moved] {
            fs::remove_file(dir.join("src/data")).unwrap();
            fs::remove_dir(dir.join("src")).unwrap();
            fs::remove_dir(dir).unwrap();
        }
        fs::remove_dir(&parent).unwrap();
        fs::remove_dir(&root).unwrap();
        assert_eq!(total.bytes, 14);
        assert_eq!(fresh.directories(), expected.directories());
        for path in [parent, original.join("src"), moved.join("src"), deleted] {
            assert_eq!(
                fresh.get(&path).map(|t| t.bytes),
                expected.get(&path).map(|t| t.bytes),
                "{path:?}"
            );
        }
    }

    #[test]
    fn hidden_direct_files_contribute_once_without_becoming_actions() {
        use crate::{
            basket::Basket,
            keep::KeepList,
            model::Advice,
            page::{Filter, Page},
        };
        let root = std::env::temp_dir().join(format!("file-visibility-{}", std::process::id()));
        let folder = root.join("work.log");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&folder).unwrap();
        let files = [
            "pagefile.sys",
            "hiberfil.SYS",
            "swapfile.Sys",
            "DumpStack.log.TmP",
            "session.temp",
            "AMFTrace.log",
            "debug.LoG",
            ".log",
            "app.exe",
            "app.DLL",
        ];
        for name in files {
            let f = fs::File::create(root.join(name)).unwrap();
            f.set_len(10).unwrap();
            f.set_modified(UNIX_EPOCH).unwrap();
        }
        fs::write(folder.join("nested.tmp"), [1; 5]).unwrap();
        fs::write(root.join("notes.log.txt"), [1; 3]).unwrap();
        let mut page = Page::new(root.clone());
        // The browser consumes scan statistics, unlike the listing-only scan helper.
        scan_indexed(&root, &AtomicBool::new(false), None, |msg| page.apply(msg));
        for name in files {
            fs::remove_file(root.join(name)).unwrap();
        }
        fs::remove_file(root.join("notes.log.txt")).unwrap();
        fs::remove_file(folder.join("nested.tmp")).unwrap();
        fs::remove_dir(folder).unwrap();
        fs::remove_dir(root).unwrap();
        let expected_bytes = files.len() as u64 * 10 + 5 + 3;
        assert_eq!(page.direct_count(), 2);
        assert_eq!(page.entries[page.visible[0]].name, "work.log");
        assert_eq!(page.entries[page.visible[1]].name, "notes.log.txt");
        assert_eq!(page.totals[&Filter::All], expected_bytes);
        let mut basket = Basket::default();
        page.batch_clean(&mut basket, &KeepList::default());
        assert!(basket.is_empty());
        for filter in [
            Filter::All,
            Filter::Advice(Advice::Protected),
            Filter::Advice(Advice::Clean),
        ] {
            page.filter = filter;
            page.query = "dumpstack".into();
            page.rebuild();
            assert!(page.visible.is_empty());
            assert_eq!(page.totals[&Filter::All], expected_bytes);
        }
    }

    #[test]
    fn hidden_binaries_still_contribute_to_parent_sizes() {
        let root = std::env::temp_dir().join(format!("disk-scan-{}", std::process::id()));
        let folder = root.join("资料");
        let nested = folder.join("工具");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&nested).unwrap();
        fs::write(root.join("app.ExE"), b"123").unwrap();
        fs::write(root.join("notes.txt"), b"12").unwrap();
        fs::write(folder.join("core.DLL"), b"1234").unwrap();
        fs::write(nested.join("setup.exe"), b"12345").unwrap();

        let mut rows = vec![];
        let mut measured = None;
        let mut counts = (0, 0);
        let mut done = false;
        scan(&root, &AtomicBool::new(false), |update| match update {
            Update::Listed(list) => rows = list,
            Update::Size(index, bytes, complete) => measured = Some((index, bytes, complete)),
            Update::Progress(visited, skipped) => counts = (visited, skipped),
            Update::Done => done = true,
            Update::Error(err) => panic!("{err}"),
            Update::Stats(_)
            | Update::Indexed(_)
            | Update::Legacy(_)
            | Update::Insights(_)
            | Update::Previous(_)
            | Update::Suggestions(_)
            | Update::Identities(_)
            | Update::Work(..)
            | Update::CapacityReady => unreachable!(),
        });

        let stop = AtomicBool::new(false);
        scan(&root, &stop, |update| match update {
            Update::Listed(_) => stop.store(true, Ordering::Relaxed),
            Update::Progress(..) => (),
            _ => panic!("received a result after cancellation"),
        });

        fs::remove_file(nested.join("setup.exe")).unwrap();
        fs::remove_file(folder.join("core.DLL")).unwrap();
        fs::remove_file(root.join("notes.txt")).unwrap();
        fs::remove_file(root.join("app.ExE")).unwrap();
        fs::remove_dir(nested).unwrap();
        fs::remove_dir(&folder).unwrap();
        fs::remove_dir(&root).unwrap();

        assert!(done && stop.load(Ordering::Relaxed));
        assert_eq!(rows.len(), 2);
        let (index, bytes, complete) = measured.unwrap();
        assert_eq!(rows[index].path, folder);
        assert_eq!((bytes, complete), (9, true));
        assert!(rows.iter().any(|e| e.name == "notes.txt" && e.size == 2));
        assert_eq!(counts, (6, 0));
    }

    #[test]
    fn projected_subfolder_matches_legacy_without_rewalking_subtree() {
        use crate::model::Advice;
        use crate::page::{Filter, Page};
        let root = std::env::temp_dir().join(format!("scan-project-{}", std::process::id()));
        let branch = root.join("br7");
        fs::create_dir_all(&branch).unwrap();
        for i in 0..24 {
            let sub = branch.join(format!("sub{i}"));
            let leaf = sub.join("GPUCache/Code Cache");
            fs::create_dir_all(&leaf).unwrap();
            fs::write(leaf.join("data"), b"123").unwrap();
            let deep = sub.join("deep");
            fs::create_dir(&deep).unwrap();
            fs::write(deep.join("leaf.txt"), b"12").unwrap();
        }
        fs::write(branch.join("notes.txt"), b"1234").unwrap();

        // One whole-volume scan: resident index + shared findings.
        let mut root_page = Page::new(root.clone());
        let mut index = None;
        scan_indexed(&root, &AtomicBool::new(false), None, |msg| match msg {
            Update::Indexed(value) => index = Some(value),
            other => root_page.apply(other),
        });
        let index = index.unwrap();
        let findings: FindingRows = Arc::new(root_page.finding_rows());
        assert!(index.get(&branch).is_some());

        let mut legacy = Page::new(branch.clone());
        scan_indexed(
            &branch,
            &AtomicBool::new(false),
            Some(index.clone()),
            |msg| legacy.apply(msg),
        );
        let mut cold = Page::new(branch.clone());
        scan_indexed(&branch, &AtomicBool::new(false), None, |msg| {
            cold.apply(msg)
        });
        let mut projected_page = Page::new(branch.clone());
        browse_projected(
            &branch,
            &AtomicBool::new(false),
            index.clone(),
            findings.clone(),
            |msg| projected_page.apply(msg),
        );
        assert_eq!(legacy.status, crate::page::Status::Ready);
        assert_eq!(projected_page.status, crate::page::Status::Ready);
        assert!(projected_page.stats.projected);
        // No subtree measurement on the projected click: visited counts
        // only this folder's direct listing, while the cold no-index
        // browse had to walk every descendant item.
        assert_eq!(projected_page.visited, projected_page.direct_count() as u64);
        assert!(cold.visited > projected_page.visited * 2);
        // Same entries, totals and flattened visible sets as the legacy
        // indexed browse, for every advice facet including 待看.
        projected_page.mark_ai_analyzed();
        legacy.mark_ai_analyzed();
        let key = |p: &Page| -> Vec<(PathBuf, u64)> {
            let mut rows: Vec<_> = p.entries.iter().map(|e| (e.path.clone(), e.size)).collect();
            rows.sort();
            rows
        };
        assert_eq!(key(&projected_page), key(&legacy));
        for advice in Advice::ALL {
            let filter = Filter::Advice(advice);
            projected_page.filter = filter;
            projected_page.rebuild();
            legacy.filter = filter;
            legacy.rebuild();
            assert_eq!(
                projected_page.totals[&filter], legacy.totals[&filter],
                "{filter:?}"
            );
            let shown = |p: &Page| -> Vec<PathBuf> {
                let mut v: Vec<_> = p
                    .visible
                    .iter()
                    .map(|&i| p.entries[i].path.clone())
                    .collect();
                v.sort();
                v
            };
            assert_eq!(shown(&projected_page), shown(&legacy), "{filter:?}");
        }
        // A new direct file is listed live; a branch created after the
        // scan is not covered by the index, so the browser's projection
        // gate rejects it and falls back to an ordinary browse.
        fs::write(branch.join("newcomer.txt"), b"x").unwrap();
        let mut again = Page::new(branch.clone());
        browse_projected(
            &branch,
            &AtomicBool::new(false),
            index.clone(),
            findings,
            |msg| again.apply(msg),
        );
        assert!(again.entries.iter().any(|e| e.name == "newcomer.txt"));
        let new_branch = root.join("newbr");
        fs::create_dir(&new_branch).unwrap();
        fs::write(new_branch.join("f.txt"), b"x").unwrap();
        assert!(index.get(&new_branch).is_none());
        fs::remove_dir_all(&root).unwrap();
    }
}
