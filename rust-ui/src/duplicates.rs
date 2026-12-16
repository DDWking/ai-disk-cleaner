//! Local content verification for Suggested. Ordinary scans never invoke it.
use crate::{
    keep::KeepList,
    model::{self, Advice, Entry},
    tr,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime},
};

const MIB: u64 = 1024 * 1024;
pub const MIN_SIZE: u64 = 8 * MIB;
const SAMPLE: u64 = 256 * 1024;
const MAX_BYTES: u64 = 2048 * MIB;
const MAX_FILES: usize = 200;
fn cancelled() -> &'static str {
    tr!("已停止查重")
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, GetDriveTypeW, GetFileInformationByHandle,
    };

    pub fn local(root: &Path) -> bool {
        let Some(volume) = root.ancestors().last() else {
            return false;
        };
        let [drive, b':', b'\\' | b'/'] = volume.as_os_str().as_encoded_bytes() else {
            return false;
        };
        let path = [*drive as u16, b':' as u16, b'\\' as u16, 0];
        // SAFETY: path is a NUL-terminated drive root.
        matches!(unsafe { GetDriveTypeW(path.as_ptr()) }, 2 | 3)
    }

    pub fn placeholder(meta: &Metadata) -> bool {
        meta.file_attributes()
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0
    }

    pub fn open(path: &Path) -> io::Result<(File, (u64, u64))> {
        // Exclude concurrent writers and replacements for this read only.
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns the live handle and info is valid for the entire call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
        Ok((file, (info.dwVolumeSerialNumber as u64, id)))
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    pub fn local(_: &Path) -> bool {
        true
    }
    pub fn placeholder(meta: &Metadata) -> bool {
        meta.is_symlink()
    }
    pub fn open(path: &Path) -> io::Result<(File, (u64, u64))> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        Ok((file, (meta.dev(), meta.ino())))
    }
}

/// Keep one unchanged sibling open without write/delete sharing throughout
/// the batch. A missing or replaced last copy must block the operation.
pub fn hold_survivors(groups: &[Vec<Entry>], stop: &AtomicBool) -> Result<Vec<File>, String> {
    groups
        .iter()
        .map(|group| {
            for e in group {
                if stop.load(Ordering::Relaxed) {
                    return Err(cancelled().into());
                }
                if let Some(modified) = e.modified {
                    let mut candidate = Candidate {
                        path: e.path.clone(),
                        modified,
                        identity: None,
                    };
                    if let Ok(file) = candidate.open(e.size) {
                        return Ok(file);
                    }
                }
            }
            Err(tr!("保留的副本已变化或无法读取，请重新查重").into())
        })
        .collect()
}

struct Candidate {
    path: PathBuf,
    modified: SystemTime,
    identity: Option<(u64, u64)>,
}

// Identical bytes in two installed packages do not make the paths
// interchangeable. Prune managed trees before sizing or hashing files.
// Check whole directory names, never substrings like "Games" or "Steam".
fn managed_dir(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    [
        "steamapps",
        "WindowsApps",
        "XboxGames",
        "Epic Games",
        "Program Files",
        "Program Files (x86)",
        "StreamingAssets",
        "node_modules",
        "site-packages",
        ".venv",
        "venv",
    ]
    .iter()
    .any(|part| name.eq_ignore_ascii_case(part))
}

fn excluded_file(path: &Path) -> bool {
    model::hidden_file(path)
        || path.extension().is_some_and(|ext| {
            [
                "dylib", "so", "pak", "ucas", "utoc", "vpk", "assets", "resS", "unity3d", "bank",
                "bundle", "upk",
                // Identical rollback copies can belong to separate apps.
                "bak", "old",
            ]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

// Also enforce eligibility when a previously verified group is projected
// onto a page, including mixed groups with a personal and an installed copy.
pub(crate) fn eligible_path(path: &Path) -> bool {
    !excluded_file(path) && !path.ancestors().skip(1).any(managed_dir)
}

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !platform::placeholder(&m))
}

fn safe_parents(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .all(directory)
}

impl Candidate {
    fn open(&mut self, bytes: u64) -> io::Result<File> {
        if !safe_parents(&self.path) || platform::placeholder(&fs::symlink_metadata(&self.path)?) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (file, id) = platform::open(&self.path)?;
        if self.identity.is_some_and(|prior| prior != id) || !self.matches(&file, bytes) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.identity = Some(id);
        Ok(file)
    }

    fn matches(&self, file: &File, bytes: u64) -> bool {
        file.metadata().is_ok_and(|m| {
            m.is_file()
                && !platform::placeholder(&m)
                && m.len() == bytes
                && m.modified().ok() == Some(self.modified)
        })
    }

    fn into_entry(self, size: u64) -> Entry {
        let name = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let modified = Some(self.modified);
        let kind = model::classify(&self.path, false, modified).0;
        Entry {
            path: self.path,
            name,
            is_dir: false,
            size,
            complete: true,
            modified,
            kind,
            advice: Advice::Suggested,
        }
    }
}

struct Search<'a, F> {
    stop: &'a AtomicBool,
    progress: F,
    reported: Instant,
    visited: u64,
    skipped: u64,
    remaining: u64,
    files_left: usize,
    buffer: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Head,
    Tail,
    Full,
}

impl<F: FnMut(u64, u64)> Search<'_, F> {
    fn check(&mut self, force: bool) -> Result<(), String> {
        if force || self.reported.elapsed() >= Duration::from_millis(300) {
            (self.progress)(self.visited, self.skipped);
            self.reported = Instant::now();
        }
        if self.stop.load(Ordering::Relaxed) {
            return Err(cancelled().into());
        }
        Ok(())
    }

    fn enumerate(
        &mut self,
        root: &Path,
        keep: &KeepList,
    ) -> Result<BTreeMap<u64, Vec<Candidate>>, String> {
        let mut sizes = BTreeMap::<u64, Vec<Candidate>>::new();
        if !platform::local(root) || !safe_parents(root) || !directory(root) {
            return Err(tr!("仅支持可读取的本地目录，不扫描网络盘、链接和云占位目录").into());
        }
        if root.ancestors().any(|p| keep.contains(p))
            || (root.parent().is_some() && model::classify(root, true, None).1 == Advice::Protected)
        {
            return Err(tr!("此目录受保护，无法查重").into());
        }
        // Opening a subdirectory directly must give the same answer as
        // scanning its drive. A managed tree is out of scope, not an error.
        if root.ancestors().any(managed_dir) {
            return Ok(sizes);
        }
        let mut stack = vec![fs::read_dir(root).map_err(|e| tr!("无法打开目录：{}", e))?];
        while let Some(dir) = stack.last_mut() {
            self.check(false)?;
            let Some(item) = dir.next() else {
                stack.pop();
                continue;
            };
            self.visited += 1;
            let Ok(item) = item else {
                self.skipped += 1;
                continue;
            };
            let Ok(meta) = item.metadata() else {
                self.skipped += 1;
                continue;
            };
            if platform::placeholder(&meta) {
                self.skipped += 1;
                continue;
            }
            if !meta.is_dir() && (!meta.is_file() || meta.len() < MIN_SIZE) {
                continue;
            }
            let path = item.path();
            if meta.is_dir() {
                // A kept descendant doesn't exclude its unrelated siblings.
                if managed_dir(&path) {
                    continue;
                }
                if keep.contains(&path)
                    || model::classify(&path, true, None).1 == Advice::Protected
                    || !directory(&path)
                {
                    self.skipped += 1;
                    continue;
                }
                match fs::read_dir(path) {
                    Ok(child) => stack.push(child),
                    Err(_) => self.skipped += 1,
                }
                continue;
            }
            if excluded_file(&path) {
                continue;
            }
            let Ok(modified) = meta.modified() else {
                self.skipped += 1;
                continue;
            };
            if keep.covers(&path)
                || model::classify(&path, false, Some(modified)).1 == Advice::Protected
            {
                self.skipped += 1;
                continue;
            }
            sizes.entry(meta.len()).or_default().push(Candidate {
                path,
                modified,
                identity: None,
            });
        }
        self.check(true)?;
        Ok(sizes)
    }

    fn digest(&mut self, file: &mut File, size: u64, part: Part) -> io::Result<[u8; 32]> {
        if part == Part::Tail {
            file.seek(SeekFrom::Start(size - SAMPLE))?;
        }
        let mut remaining = if part == Part::Full { size } else { SAMPLE };
        let mut hash = Sha256::new();
        while remaining > 0 {
            if self.check(false).is_err() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = self.buffer.len().min(remaining as usize);
            file.read_exact(&mut self.buffer[..n])?;
            hash.update(&self.buffer[..n]);
            remaining -= n as u64;
        }
        Ok(hash.finalize().into())
    }

    fn groups(
        &mut self,
        files: Vec<Candidate>,
        size: u64,
        part: Part,
    ) -> Result<Vec<Vec<Candidate>>, String> {
        let mut matches = BTreeMap::<[u8; 32], Vec<Candidate>>::new();
        let mut seen = HashSet::new();
        for mut item in files {
            self.check(false)?;
            if part == Part::Full && (size > self.remaining || self.files_left == 0) {
                self.skipped += 1;
                continue;
            }
            let Ok(mut file) = item.open(size) else {
                self.skipped += 1;
                continue;
            };
            if part == Part::Head && !seen.insert(item.identity) {
                self.skipped += 1;
                continue;
            }
            if part == Part::Full {
                self.remaining -= size;
                self.files_left -= 1;
            }
            match self.digest(&mut file, size, part) {
                Ok(hash) if item.matches(&file, size) => {
                    matches.entry(hash).or_default().push(item)
                }
                _ => self.skipped += 1,
            }
        }
        self.check(false)?;
        Ok(matches.into_values().filter(|g| g.len() >= 2).collect())
    }
}

/// Compare files only within `root`, with a distinct cancellation flag from
/// ordinary scans. Progress counts visited entries and unverified skips.
pub fn find(
    root: &Path,
    keep: &KeepList,
    stop: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<Vec<Vec<Entry>>, String> {
    let mut search = Search {
        stop,
        progress,
        reported: Instant::now(),
        visited: 0,
        skipped: 0,
        remaining: MAX_BYTES,
        files_left: MAX_FILES,
        buffer: vec![0; MIB as usize],
    };
    search.check(false)?;
    if root.as_os_str().is_empty() {
        return Err(tr!("示例数据不支持查重").into());
    }
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    let sizes = search.enumerate(&root, keep)?;
    let mut verified = vec![];
    for (size, files) in sizes.into_iter().rev() {
        search.check(false)?;
        if files.len() < 2 {
            continue;
        }
        if size > search.remaining / 2 || search.files_left < 2 {
            search.skipped += files.len() as u64;
            continue;
        }
        for head in search.groups(files, size, Part::Head)? {
            for tail in search.groups(head, size, Part::Tail)? {
                for group in search.groups(tail, size, Part::Full)? {
                    verified.push((size, group));
                }
            }
        }
    }
    let mut output = Vec::new();
    // A portable application can live outside Program Files. Only probe the
    // ancestors of verified copies, once per directory for this search.
    let mut app_roots = BTreeMap::new();
    for (size, group) in verified {
        let mut entries = Vec::new();
        for mut item in group {
            search.check(false)?;
            if item.path.ancestors().skip(1).any(|p| {
                *app_roots
                    .entry(p.to_owned())
                    .or_insert_with(|| crate::scan::application_root(p, stop))
            }) {
                continue;
            }
            if item.open(size).is_ok() {
                entries.push(item.into_entry(size));
            } else {
                search.skipped += 1;
            }
        }
        if entries.len() >= 2 {
            entries.sort_unstable_by(|a, b| {
                a.path
                    .as_os_str()
                    .len()
                    .cmp(&b.path.as_os_str().len())
                    .then(a.path.cmp(&b.path))
            });
            output.push(entries);
        }
    }
    search.check(true)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn full_content_not_samples_or_hard_links_decides_duplicates() {
        let root = std::env::temp_dir().join(format!("duplicate-check-{}", std::process::id()));
        let sub = root.join("相册");
        let protected = root.join(".git");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&sub).unwrap();
        fs::create_dir(&protected).unwrap();
        let original = root.join("one.mp4");
        let copy = sub.join("two.mp4");
        let alias = root.join("alias.mp4");
        let other = root.join("other.mp4");
        let hidden = protected.join("hidden.mp4");
        let small = sub.join("small.txt");
        for path in [&original, &copy, &hidden, &other] {
            File::create(path).unwrap().set_len(MIN_SIZE).unwrap();
        }
        fs::hard_link(&original, &alias).unwrap();
        fs::write(&small, b"small").unwrap();
        {
            let mut file = File::options().write(true).open(&other).unwrap();
            file.seek(SeekFrom::Start(MIN_SIZE / 2)).unwrap();
            file.write_all(&[1]).unwrap();
        }
        let stop = AtomicBool::new(false);
        let mut counts = (0, 0);
        let result = find(&root, &KeepList::default(), &stop, |n, s| counts = (n, s)).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].len(), 2);
        assert!(result[0].iter().any(|e| e.path == copy));
        assert!(
            result[0]
                .iter()
                .all(|e| e.path != other && e.path != hidden)
        );
        assert_eq!(counts, (7, 2));
        assert!(hold_survivors(&result, &stop).is_ok());
        assert!(hold_survivors(&[vec![]], &stop).is_err());
        let aborted = find(&root, &KeepList::default(), &stop, |_, _| {
            stop.store(true, Ordering::Relaxed)
        });
        assert_eq!(aborted.unwrap_err(), cancelled());
        stop.store(false, Ordering::Relaxed);
        let mut changed = false;
        let result = find(&root, &KeepList::default(), &stop, |visited, _| {
            if visited == 7 && !changed {
                File::create(&copy).unwrap().set_len(1).unwrap();
                changed = true;
            }
        })
        .unwrap();
        assert!(changed && result.is_empty());
        for file in [original, copy, alias, other, hidden, small] {
            fs::remove_file(file).unwrap();
        }
        for path in [protected, sub, root] {
            fs::remove_dir(path).unwrap();
        }
    }

    #[test]
    fn portable_program_resources_are_not_spare_personal_copies() {
        let root = std::env::temp_dir().join(format!("dup-portable-{}", std::process::id()));
        let app = root.join("Editor");
        let assets = app.join("assets");
        fs::create_dir_all(&assets).unwrap();
        let files = [
            root.join("intro.mp4"),
            assets.join("intro.mp4"),
            app.join("editor.exe"),
            app.join("engine.dll"),
        ];
        for path in &files[..2] {
            File::create(path).unwrap().set_len(MIN_SIZE).unwrap();
        }
        for path in &files[2..] {
            fs::write(path, b"x").unwrap();
        }
        let hits = find(
            &root,
            &KeepList::default(),
            &AtomicBool::new(false),
            |_, _| {},
        );
        for path in files {
            fs::remove_file(path).unwrap();
        }
        for dir in [assets, app, root] {
            fs::remove_dir(dir).unwrap();
        }
        assert!(hits.unwrap().is_empty());
    }

    #[test]
    fn installed_copies_cannot_create_or_inflate_a_personal_duplicate_group() {
        let root = std::env::temp_dir().join(format!("dup-scope-{}", std::process::id()));
        let game = root.join("Library/SteamApps/common/Example");
        let deps = root.join("Project/node_modules/library");
        let docs = root.join("My Steam Games/Clips");
        fs::create_dir(&root).unwrap();
        for dir in [&game, &deps, &docs] {
            fs::create_dir_all(dir).unwrap();
        }
        let make = |p: PathBuf| File::create(p).unwrap().set_len(MIN_SIZE).unwrap();
        for file in [
            game.join("intro.mp4"),
            game.join("credits.mp4"),
            deps.join("intro.mp4"),
            docs.join("sample.bank"),
            docs.join("sample.assets.resS"),
            docs.join("sample.tmp"),
            docs.join("other.TEMP"),
            docs.join("trace.LOG"),
            docs.join("driver.SYS"),
            docs.join("intro.mp4"),
        ] {
            make(file);
        }
        let check = |dir: &Path| {
            find(
                dir,
                &KeepList::default(),
                &AtomicBool::new(false),
                |_, _| {},
            )
            .unwrap()
        };
        assert!(check(&root).is_empty());
        assert!(check(&game).is_empty());
        make(docs.join("another name.mp4"));
        let groups = check(&root);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 2);
        assert!(
            groups[0]
                .iter()
                .all(|item| item.path.parent() == Some(docs.as_path()))
        );
        assert!(hold_survivors(&groups, &AtomicBool::new(false)).is_ok());
        // Only remove the explicitly created private fixture.
        for path in [
            game.join("intro.mp4"),
            game.join("credits.mp4"),
            deps.join("intro.mp4"),
            docs.join("sample.bank"),
            docs.join("sample.assets.resS"),
            docs.join("sample.tmp"),
            docs.join("other.TEMP"),
            docs.join("trace.LOG"),
            docs.join("driver.SYS"),
            docs.join("intro.mp4"),
            docs.join("another name.mp4"),
        ] {
            fs::remove_file(path).unwrap();
        }
        for dir in [&game, &deps, &docs] {
            for p in dir.ancestors().take_while(|p| *p != root) {
                fs::remove_dir(p).unwrap();
            }
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn cancelled_or_sample_requests_cannot_scan_the_working_directory() {
        let stop = AtomicBool::new(false);
        let keep = KeepList::default();
        assert!(find(Path::new(""), &keep, &stop, |_, _| {}).is_err());
        stop.store(true, Ordering::Relaxed);
        assert_eq!(
            find(Path::new(""), &keep, &stop, |_, _| {}).unwrap_err(),
            cancelled()
        );
    }
}
