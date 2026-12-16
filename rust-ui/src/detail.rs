//! A read-only view of a single folder. Do not produce cleanup candidates or
//! add preview-only entries to the browser's selection model.
use crate::{
    index::Index,
    scan::{is_link, open_root},
};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime},
};

const LIMIT: usize = 24;

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub directory: bool,
    pub size: u64,
    pub complete: bool,
    pub modified: Option<SystemTime>,
}

impl Item {
    pub fn refresh_size(&mut self, index: &Index) {
        if self.directory
            && let Some(total) = index.get(&self.path)
        {
            self.size = total.bytes;
            self.complete = total.skipped == 0;
        }
    }
}

#[derive(Default, Debug)]
pub struct Listing {
    pub rows: Vec<Item>,
    pub total: usize,
    pub partial: bool,
}

#[cfg(windows)]
pub fn disk_used(path: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
    let [drive, b':', b'\\' | b'/', ..] = path.as_os_str().as_encoded_bytes() else {
        return None;
    };
    if !drive.is_ascii_alphabetic() {
        return None;
    }
    let root = [u16::from(*drive), 58, 92, 0];
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: root is an absolute, terminated drive root; outputs live for the call.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3)
        || unsafe {
            GetDiskFreeSpaceExW(root.as_ptr(), std::ptr::null_mut(), &mut total, &mut free)
        } == 0
    {
        return None;
    }
    total.checked_sub(free).filter(|&n| n > 0)
}

#[cfg(not(windows))]
pub fn disk_used(_: &Path) -> Option<u64> {
    None
}

// An index may be unavailable during the initial scan, or evicted on a drive
// switch. Limit *all* fallback walks together. The primary scan owns indexing.
struct Budget<'a> {
    remaining: usize,
    start: Instant,
    stop: &'a AtomicBool,
}
impl Budget<'_> {
    fn available(&self) -> bool {
        self.remaining > 0
            && self.start.elapsed() < Duration::from_millis(240)
            && !self.stop.load(Ordering::Relaxed)
    }
    fn measure(&mut self, root: &Path) -> (u64, bool) {
        if !self.available() {
            return (0, false);
        }
        let mut stack = vec![root.to_owned()];
        let (mut bytes, mut complete) = (0u64, true);
        while let Some(path) = stack.pop() {
            if !self.available() {
                return (bytes, false);
            }
            let Ok(dir) = open_root(&path) else {
                complete = false;
                continue;
            };
            for item in dir {
                if !self.available() {
                    return (bytes, false);
                }
                self.remaining -= 1;
                let Ok((item, meta)) = item.and_then(|d| d.metadata().map(|m| (d, m))) else {
                    complete = false;
                    continue;
                };
                if is_link(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    stack.push(item.path());
                } else if meta.is_file() {
                    bytes = bytes.saturating_add(meta.len());
                }
            }
        }
        (bytes, complete)
    }
}

pub fn largest(root: &Path, index: Option<&Index>, stop: &AtomicBool) -> io::Result<Listing> {
    let cancelled = || io::Error::from(io::ErrorKind::Interrupted);
    if stop.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    let mut list = Listing::default();
    let mut budget = Budget {
        remaining: 8192,
        start: Instant::now(),
        stop,
    };
    // Min-heap on size, reversed name to retain lexicographically earlier ties.
    let mut top = BinaryHeap::with_capacity(LIMIT + 1);
    for item in open_root(root)? {
        if stop.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let Ok((child, meta)) = item.and_then(|d| d.metadata().map(|m| (d, m))) else {
            list.partial = true;
            continue;
        };
        if is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
            continue;
        }
        let path = child.path();
        if meta.is_file() && crate::model::hidden_file(&path) {
            continue;
        }
        let (size, complete) = if meta.is_dir() {
            index
                .and_then(|idx| idx.get(&path))
                .map_or_else(|| budget.measure(&path), |t| (t.bytes, t.skipped == 0))
        } else {
            (meta.len(), true)
        };
        list.partial |= !complete;
        list.total += 1;
        top.push(Reverse((
            size,
            Reverse(path),
            meta.is_dir(),
            complete,
            meta.modified().ok(),
        )));
        if top.len() > LIMIT {
            top.pop();
        }
    }
    if stop.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    list.rows = top
        .into_sorted_vec()
        .into_iter()
        .map(
            |Reverse((size, Reverse(path), directory, complete, modified))| Item {
                path,
                directory,
                size,
                complete,
                modified,
            },
        )
        .collect();
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Total;
    use std::fs;
    #[test]
    fn indexed_directories_compete_with_files_but_hidden_files_are_not_individual_rows() {
        let root = std::env::temp_dir().join(format!("detail-index-{}", std::process::id()));
        let dir = root.join("project.tmp");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("core.dll"), [0; 100]).unwrap();
        let mut index = Index::new(&root);
        let id = index.insert(0, "project.tmp".into()).unwrap();
        index.set(
            id,
            Total {
                bytes: 999,
                ..Default::default()
            },
        );
        for n in 1..=30 {
            fs::write(root.join(format!("file-{n}.txt")), vec![0; n]).unwrap();
        }
        let hidden = [
            "hidden.DlL",
            "tool.EXE",
            "pagefile.SYS",
            "DumpStack.log.TmP",
            "work.temp",
            "trace.LoG",
        ];
        for name in hidden {
            fs::write(root.join(name), [0; 200]).unwrap();
        }
        let stop = AtomicBool::new(false);
        let list = largest(&root, Some(&index), &stop).unwrap();
        assert_eq!(list.total, 31);
        assert_eq!(list.rows.len(), 24);
        assert_eq!(list.rows[0].path, dir);
        assert_eq!(list.rows[0].size, 999);
        assert_eq!(list.rows[23].size, 8);
        assert!(
            list.rows
                .windows(2)
                .all(|pair| pair[0].size >= pair[1].size)
        );
        assert!(largest(&dir, Some(&index), &stop).unwrap().rows.is_empty());
        let mut unindexed = largest(&root, None, &stop).unwrap();
        assert_eq!(unindexed.rows[0].size, 100);
        unindexed.rows[0].refresh_size(&index);
        assert_eq!(unindexed.rows[0].size, 999);
        stop.store(true, Ordering::Release);
        assert_eq!(
            largest(&root, None, &stop).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        for name in hidden {
            fs::remove_file(root.join(name)).unwrap();
        }
        for n in 1..=30 {
            fs::remove_file(root.join(format!("file-{n}.txt"))).unwrap();
        }
        fs::remove_file(dir.join("core.dll")).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
