//! On-demand discovery, including local shell-link metadata. Never return a
//! partial directory as a candidate.
#[cfg(windows)]
mod shortcuts;
use crate::{
    keep::KeepList,
    model::{self, Advice, Entry, Kind},
    scan::{is_link, open_dir, open_root},
    tr,
};
#[cfg(windows)]
pub use shortcuts::ShortcutReader;
use std::{
    borrow::Cow,
    fs::{Metadata, ReadDir},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MIB: u64 = 1024 * 1024;
fn empty_reason() -> &'static str {
    tr!("空文件夹。请确认应用不需要保留目录结构。")
}
fn long_reason() -> &'static str {
    tr!("路径达到 240 个字符。建议缩短名称或移动到更浅的目录。")
}
fn stopped() -> &'static str {
    tr!("已停止深层检查")
}
/// The cap each hit is counted under. Kept separate from the displayed text so
/// a language switch while a deep check is running cannot change the counts.
/// Public only because it travels in the tuple returned by `find`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTag {
    Empty,
    Long,
    Other,
}
type Hit = (Entry, Cow<'static, str>, HitTag);

struct Frame {
    dir: ReadDir,
    entry: Option<Entry>,
    first_hit: usize,
    skipped_before: u64,
    empty: bool,
    hidden: bool,
    bytes: u64,
}

#[cfg(windows)]
fn hidden(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x06 != 0
}

#[cfg(not(windows))]
fn hidden(_: &Metadata) -> bool {
    false
}

fn long_path(path: &Path) -> bool {
    if path.as_os_str().len() < 240 {
        return false;
    }
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .unwrap_or(&text)
        .encode_utf16()
        .count()
        >= 240
}

fn candidate(path: PathBuf, meta: &Metadata) -> Entry {
    Entry {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path,
        is_dir: meta.is_dir(),
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified: meta.modified().ok(),
        complete: true,
        advice: Advice::Review,
        kind: Kind::Other,
    }
}

fn file_hit(path: PathBuf, meta: &Metadata) -> Option<Hit> {
    if model::hidden_file(&path) {
        return None;
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let temporary = matches!(
        ext.as_str(),
        "dmp" | "bak" | "old" | "bc!" | "crdownload" | "part" | "aria2" | "xltd" | "qkdownloading"
    );
    if !temporary && !long_path(&path) {
        return None;
    }
    let mut entry = candidate(path, meta);
    let (kind, advice, reason) = model::analyze(&entry);
    if advice == Advice::Protected {
        return None;
    }
    entry.kind = kind;
    if temporary && entry.size > 0 && matches!(advice, Advice::Clean | Advice::Suggested) {
        entry.advice = advice;
        return Some((entry, reason.into(), HitTag::Other));
    }
    long_path(&entry.path).then_some((entry, long_reason().into(), HitTag::Long))
}

fn folder_hit(mut entry: Entry, empty: bool, hidden: bool, has_hits: bool) -> Option<Hit> {
    let (kind, advice, reason) = model::analyze(&entry);
    if advice == Advice::Protected {
        return None;
    }
    entry.kind = kind;
    if empty && !hidden && !entry.name.starts_with('.') {
        entry.advice = Advice::Suggested;
        return Some((entry, empty_reason().into(), HitTag::Empty));
    }
    if (advice == Advice::Clean && entry.size >= 8 * MIB)
        || (advice == Advice::Suggested
            && entry.size >= 32 * MIB
            && !has_hits
            && matches!(
                entry.name.to_ascii_lowercase().as_str(),
                "cache" | "caches" | "temp" | "tmp" | "logs"
            ))
    {
        entry.advice = advice;
        return Some((entry, reason.into(), HitTag::Other));
    }
    (!has_hits && long_path(&entry.path)).then_some((entry, long_reason().into(), HitTag::Long))
}

/// A protected container such as Users or AppData can have eligible children.
/// Probe the inherited rule, rather than cutting off its whole subtree.
fn protected_branch(path: &Path) -> bool {
    model::classify(&path.join("_"), true, None).1 == Advice::Protected
        || path.components().any(|part| {
            part.as_os_str().eq_ignore_ascii_case("program files")
                || part.as_os_str().eq_ignore_ascii_case("program files (x86)")
        })
}

pub fn find(
    root: &Path,
    keep: &KeepList,
    stop: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<Vec<Hit>, String> {
    if root.as_os_str().is_empty() {
        return Err(tr!("示例数据不支持深层检查").into());
    }
    if stop.load(Ordering::Relaxed) {
        return Err(stopped().into());
    }
    let root = std::path::absolute(root).map_err(|err| err.to_string())?;
    if root.ancestors().any(|dir| keep.contains(dir)) || protected_branch(&root) {
        return Err(tr!("该位置受保护，已跳过深层检查").into());
    }
    let mut stack = vec![Frame {
        dir: open_root(&root).map_err(|err| err.to_string())?,
        entry: None,
        first_hit: 0,
        skipped_before: 0,
        empty: true,
        hidden: false,
        bytes: 0,
    }];
    let mut hits = Vec::new();
    #[cfg(windows)]
    let mut links = shortcuts::Inspector::default();
    let (mut visited, mut skipped) = (0u64, 0u64);
    let mut last = Instant::now();
    while let Some(parent) = stack.last_mut() {
        if stop.load(Ordering::Relaxed) {
            return Err(stopped().into());
        }
        let Some(next) = parent.dir.next() else {
            let frame = stack.pop().unwrap();
            let Some(mut entry) = frame.entry else {
                break;
            };
            if let Some(owner) = stack.last_mut() {
                owner.bytes = owner.bytes.saturating_add(frame.bytes);
            }
            if frame.skipped_before != skipped || keep.covers(&entry.path) {
                continue;
            }
            entry.size = frame.bytes;
            if let Some(mut hit) = folder_hit(
                entry,
                frame.empty,
                frame.hidden,
                hits.len() > frame.first_hit,
            ) {
                // All hits since opening this directory are descendants. Only a
                // confirmed cache is allowed to replace more precise evidence.
                hit.0.modified = std::fs::symlink_metadata(&hit.0.path)
                    .ok()
                    .filter(|m| m.is_dir() && !is_link(m))
                    .and_then(|m| m.modified().ok());
                hits.truncate(frame.first_hit);
                hits.push(hit);
            }
            continue;
        };
        parent.empty = false;
        visited += 1;
        if visited.is_multiple_of(128) && last.elapsed() >= Duration::from_millis(80) {
            progress(visited, skipped);
            last = Instant::now();
            if stop.load(Ordering::Relaxed) {
                return Err(stopped().into());
            }
        }
        let Ok(item) = next else {
            skipped += 1;
            continue;
        };
        let Ok(meta) = item.metadata() else {
            skipped += 1;
            continue;
        };
        let path = item.path();
        if is_link(&meta)
            || item.file_name().as_encoded_bytes().first() == Some(&b'$')
            || keep.contains(&path)
        {
            skipped += 1;
            continue;
        }
        if meta.is_dir() {
            if protected_branch(&path) {
                skipped += 1;
                continue;
            }
            let Ok(dir) = open_dir(&path) else {
                skipped += 1;
                continue;
            };
            stack.push(Frame {
                dir,
                entry: Some(candidate(path, &meta)),
                first_hit: hits.len(),
                skipped_before: skipped,
                empty: true,
                hidden: hidden(&meta),
                bytes: 0,
            });
        } else if meta.is_file() {
            parent.bytes = parent.bytes.saturating_add(meta.len());
            #[cfg(windows)]
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
                && let Some(hit) = links.inspect(&path, &meta, keep, stop)
            {
                hits.push(hit);
                continue;
            }
            if let Some(hit) = file_hit(path, &meta) {
                hits.push(hit);
            }
        } else {
            skipped += 1;
        }
    }
    progress(visited, skipped);
    if stop.load(Ordering::Relaxed) {
        return Err(stopped().into());
    }
    hits.sort_unstable_by(|a, b| {
        b.0.size
            .cmp(&a.0.size)
            .then_with(|| a.0.path.cmp(&b.0.path))
    });
    let (mut empty, mut long) = (0, 0);
    hits.retain(|(_, _, tag)| match tag {
        HitTag::Empty => {
            empty += 1;
            empty <= 120
        }
        HitTag::Long => {
            long += 1;
            long <= 80
        }
        HitTag::Other => true,
    });
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn complete_cache_collapses_descendants_and_distinguishes_empty_from_zero() {
        let root = std::env::temp_dir().join(format!("deep-check-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let cache = root.join("GPUCache");
        let empty = root.join("空目录");
        let zero = root.join("零字节");
        let hidden = root.join(".git");
        for dir in [&cache, &empty, &zero, &hidden] {
            fs::create_dir(dir).unwrap();
        }
        let log = root.join("debug.log");
        let file = fs::File::create(&log).unwrap();
        file.set_len(101 * MIB).unwrap();
        file.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(file);
        assert!(file_hit(log.clone(), &fs::metadata(&log).unwrap()).is_none());
        fs::remove_file(log).unwrap();
        let temp = cache.join("debug.tmp");
        fs::File::create(&temp).unwrap().set_len(8 * MIB).unwrap();
        let meta = fs::metadata(&temp).unwrap();
        assert!(file_hit(temp.clone(), &meta).is_none());
        let long_sys = root.join("sub/".repeat(65)).join("driver.SYS");
        assert!(file_hit(long_sys, &meta).is_none());
        fs::write(cache.join("plugin.dll"), b"abc").unwrap();
        fs::write(zero.join("file"), []).unwrap();
        let stop = AtomicBool::new(false);
        let mut counts = (0, 0);
        let hits = find(&root, &KeepList::default(), &stop, |n, s| counts = (n, s)).unwrap();
        let cancelled = find(&root, &KeepList::default(), &stop, |_, _| {
            stop.store(true, Ordering::Relaxed)
        });
        for file in [temp, cache.join("plugin.dll"), zero.join("file")] {
            fs::remove_file(file).unwrap();
        }
        for dir in [&cache, &empty, &zero, &hidden, &root] {
            fs::remove_dir(dir).unwrap();
        }
        assert_eq!(counts, (7, 1));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0.path, cache);
        assert_eq!(hits[0].0.size, 8 * MIB + 3);
        assert_eq!(hits[0].0.advice, Advice::Clean);
        assert_eq!(hits[1].0.path, empty);
        assert_eq!(hits[1].1, empty_reason());
        assert!(cancelled.is_err());
    }

    #[test]
    fn long_path_counts_utf16_units_and_excludes_verbatim_prefix() {
        let text = format!(r"\\?\D:\{}", "文".repeat(236));
        assert!(!long_path(Path::new(&text)));
        assert!(long_path(Path::new(&format!("{text}x"))));
        assert!(long_path(Path::new(&"𠮷".repeat(120))));
    }

    #[test]
    fn protected_containers_and_inherited_protection_are_different() {
        assert!(!protected_branch(Path::new(r"D:\Users")));
        assert!(!protected_branch(Path::new(r"D:\Users\Example\AppData")));
        assert!(protected_branch(Path::new(r"D:\Windows\Temp")));
        assert!(protected_branch(Path::new(r"D:\projects\.git")));
        assert!(protected_branch(Path::new(r"D:\Program Files\Example")));
    }
}
