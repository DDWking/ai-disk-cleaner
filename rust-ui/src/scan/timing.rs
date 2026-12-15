//! One local, numeric diagnostic per completed drive scan. Never serialize
//! Stats directly: refresh tickets include identifiers and absolute paths.
use super::{Source, Stats};
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

// Stable diagnostic codes independent of the interface language. A new or
// unrecognized failure is represented by 255, never by arbitrary text.
fn fallback_code(reason: Option<&str>) -> u8 {
    let Some(reason) = reason else { return 0 };
    const REASONS: &[(u8, &str)] = &[
        (1, "当前权限不可用"),
        (2, "此磁盘不支持"),
        (3, "无法打开磁盘卷"),
        (4, "NTFS 文件表信息不完整"),
        (5, "无法定位文件表分段"),
        (6, "文件表读取中断"),
        (7, "文件表记录签名无效"),
        (8, "文件表扇区校验失败"),
        (9, "文件表记录属性异常"),
        (10, "文件表记录不完整"),
        (11, "根目录记录无效"),
        (12, "父目录记录缺失或已变更"),
        (13, "目录引用存在循环"),
        (14, "目录链接记录异常"),
        (15, "分段记录缺少主记录"),
        (16, "分段记录超出预算"),
        (17, "目录索引超出预算"),
    ];
    REASONS
        .iter()
        .find(|&&(_, text)| text == reason || crate::i18n::english_entry(text) == Some(reason))
        .map_or(255, |&(code, _)| code)
}

pub fn scan_report(
    refresh: Option<bool>,
    stats: &Stats,
    (visited, skipped): (u64, u64),
) -> serde_json::Value {
    let source = match stats.source {
        Source::Directory => 1,
        Source::Mft => 2,
        Source::Cached => 3,
        Source::Incremental => 4,
        Source::Snapshot => 5,
    };
    serde_json::json!({
        "version": 1,
        (if refresh.is_some() { "completed_unix_ms" } else { "reported_unix_ms" }): SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
        "refresh": refresh.map(u8::from),
        "source": source,
        "mft_fallback": fallback_code(stats.fallback),
        "journal_fallback": u8::from(stats.journal_fallback),
        "total_ms": stats.elapsed.as_millis(),
        "mft_ms": stats.mft_elapsed.as_millis(),
        "measure_ms": stats.measure_elapsed.as_millis(),
        "insights_ms": stats.insights_elapsed.as_millis(),
        "journal_ms": stats.journal_elapsed.as_millis(),
        "snapshot_ms": stats.snapshot_elapsed.as_millis(),
        "visited": visited,
        "skipped": skipped,
        "skip_denied": stats.diagnostics.denied,
        "skip_path": stats.diagnostics.path,
        "skip_read": stats.diagnostics.read,
        "skip_links": stats.diagnostics.links,
        "skip_cached": stats.diagnostics.cached,
        "skip_unknown": skipped.saturating_sub(stats.diagnostics.accounted()),
        "mft_orphans_checked": u8::from(stats.diagnostics.mft_orphans.is_some()),
        "mft_orphans": stats.diagnostics.mft_orphans.unwrap_or_default(),
        "reused": stats.reused,
        "changed_dirs": stats.changed_dirs,
        "indexed_dirs": stats.indexed_dirs,
        "truncated": u8::from(stats.truncated),
        "cache_error": u8::from(stats.cache_error),
    })
}

fn local_drive(root: &Path) -> Option<char> {
    let [ch, b':', b'\\' | b'/'] = root.as_os_str().as_encoded_bytes() else {
        return None;
    };
    if !ch.is_ascii_alphabetic() {
        return None;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let drive = [u16::from(*ch), 58, 92, 0];
        // SAFETY: NUL-terminated drive root; reject mapped network drives.
        if matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3) {
            return Some(char::from(ch.to_ascii_uppercase()));
        }
    }
    None
}

pub fn local_log_root() -> Option<PathBuf> {
    let dir = env::var_os("DASHAOHUO_CONFIG_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("LOCALAPPDATA")
                .filter(|s| !s.is_empty())
                .map(|s| PathBuf::from(s).join("DashaoHuo"))
        })?;
    // A truncated index may not have created the config directory yet.
    // Check each component before descending; skip redirected locations.
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        || dir.ancestors().last().and_then(local_drive).is_none()
    {
        return None;
    }
    for p in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = match fs::symlink_metadata(p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let _ = fs::create_dir(p);
                fs::symlink_metadata(p)
            }
            other => other,
        };
        if !meta.is_ok_and(|meta| meta.is_dir() && !super::is_link(&meta)) {
            return None;
        }
    }
    Some(dir)
}

pub(super) fn record(
    path: &Path,
    cancel: &AtomicBool,
    refresh: bool,
    stats: &Stats,
    counts: (u64, u64),
) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let Some(letter) = local_drive(path) else {
        return;
    };
    let Some(dir) = local_log_root() else {
        return;
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = dir.join(format!(
        "rust-scan-{letter}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // Never truncate an existing file, including the target of a link.
    let Ok(mut file) = File::create_new(&temp) else {
        return;
    };
    let written = file
        .write_all(
            scan_report(Some(refresh), stats, counts)
                .to_string()
                .as_bytes(),
        )
        .is_ok();
    drop(file);
    if !written
        || cancel.load(Ordering::Acquire)
        || fs::rename(&temp, dir.join(format!("rust-scan-{letter}.log"))).is_err()
    {
        let _ = fs::remove_file(temp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numeric_values_leave_the_scanner_including_unknown_errors() {
        let stats = Stats {
            source: Source::Directory,
            fallback: Some(r"X:\private\folder"),
            ..Stats::default()
        };
        let data = scan_report(Some(true), &stats, (19, 2));
        assert!(data.as_object().unwrap().values().all(|v| v.is_u64()));
        assert_eq!(data["mft_fallback"], 255);
        assert_eq!(data["visited"], 19);
        assert_eq!(data["skipped"], 2);
        assert_eq!(data["skip_unknown"], 2);
        assert_eq!(data["mft_orphans_checked"], 0);
        assert_eq!(fallback_code(Some("无法定位文件表分段")), 5);
        assert_eq!(
            fallback_code(crate::i18n::english_entry("无法定位文件表分段")),
            5
        );
        for path in [r"X:\subdir", r"X:", r"\\server\share\", r"\\?\X:\", ""] {
            assert_eq!(local_drive(Path::new(path)), None);
        }
    }
}
