//! Background-only checks. A stamp is bound to one path and one observed tree;
//! the caller must recheck it immediately before handing that item to the Shell.
use crate::{
    keep::KeepList,
    model::{self, Advice, Entry},
    tr,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    GetDriveTypeW, GetFileInformationByHandle, GetFinalPathNameByHandleW,
};

fn changed() -> &'static str {
    tr!("项目已变化，请刷新后重新选择")
}
fn blocked() -> &'static str {
    tr!("项目或其中的内容受保护，已跳过")
}
fn link() -> &'static str {
    tr!("路径包含链接、重解析点或云端占位项")
}
fn invalid() -> &'static str {
    tr!("请选择本机磁盘中的普通文件或文件夹")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp([u8; 32]);

fn cancelled(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        Err(tr!("已停止检查").into())
    } else {
        Ok(())
    }
}

fn failure(err: io::Error) -> String {
    match err.raw_os_error() {
        Some(2 | 3) => tr!("项目已移动或不存在，请刷新").into(),
        Some(5) => tr!("没有足够权限核对或回收项目").into(),
        Some(32 | 33) => tr!("文件正在使用，请关闭相关程序后重试").into(),
        _ => tr!("无法完整核对项目：{}", err),
    }
}

/// 敏感位置分类：仅指盘符根下敏感容器的一级子项（如 C:\\Users\\Alice）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sensitive {
    UserProfile,
    Programs,
    ProgramData,
    PerfLogs,
}

impl Sensitive {
    /// 中文原因（tr! key，英文在 lib.en.json）；is_dir=false 用于直接位于容器根层的文件。
    pub fn reason(self, is_dir: bool) -> &'static str {
        match (self, is_dir) {
            (Self::UserProfile, true) => {
                tr!("整个用户目录：该用户的个人文件将一并进入回收站，请核对")
            }
            (Self::UserProfile, false) => tr!("位于用户目录根层的文件，请核对后再回收"),
            (Self::Programs, true) => tr!("整个软件目录：该软件可能无法运行，请核对"),
            (Self::Programs, false) => tr!("位于软件安装目录根层的文件，请核对后再回收"),
            (Self::ProgramData, true) => {
                tr!("整个程序数据目录：相关软件的配置和数据会丢失，请核对")
            }
            (Self::ProgramData, false) => tr!("位于程序数据目录根层的文件，请核对后再回收"),
            (Self::PerfLogs, true) => tr!("系统性能日志目录，请核对"),
            (Self::PerfLogs, false) => tr!("位于系统性能日志目录根层的文件，请核对后再回收"),
        }
    }
}

// Maps a lower-cased first path component to its sensitive category. Config.Msi
// is intentionally absent: local_name rejects it at every depth.
fn sensitive_root(first: &str) -> Option<Sensitive> {
    match first {
        "users" => Some(Sensitive::UserProfile),
        "program files" | "program files (x86)" => Some(Sensitive::Programs),
        "programdata" => Some(Sensitive::ProgramData),
        "perflogs" => Some(Sensitive::PerfLogs),
        _ => None,
    }
}

// Split a local drive path into its drive letter and validated components.
// Unlike local_name this accepts both slash kinds and trailing slashes, but
// still returns None for non-local spellings (\\?\, UNC, relative), empty
// segments and malformed names instead of panicking.
fn local_components(raw: &str) -> Option<(u8, Vec<&str>)> {
    let bytes = raw.as_bytes();
    let [drive, b':', sep, ..] = bytes else {
        return None;
    };
    if !drive.is_ascii_alphabetic() || (*sep != b'\\' && *sep != b'/') {
        return None;
    }
    let rest = raw[3..].trim_end_matches(['\\', '/']);
    if rest.is_empty() {
        return None;
    }
    let parts: Vec<&str> = rest.split(['\\', '/']).collect();
    if parts.iter().any(|p| {
        p.is_empty()
            || p.ends_with(['.', ' '])
            || p.contains(['\\', '/', ':', '\0', '*', '?', '<', '>', '"', '|'])
    }) {
        return None;
    }
    Some((*drive, parts))
}

/// 纯路径判断：盘符根下「容器 + 恰好一级子项」；不是本地盘路径/更深/容器本身 -> None。
pub fn sensitive(path: &Path) -> Option<Sensitive> {
    let raw = path.to_str()?;
    let (_, parts) = local_components(raw)?;
    let [first, _] = parts.as_slice() else {
        return None;
    };
    sensitive_root(&first.to_ascii_lowercase())
}

// Inspect the original string. Path::components would silently normalize some
// spellings that the Shell and the keep list can interpret differently.
fn local_name(path: &Path) -> Result<u8, String> {
    let raw = path.to_str().ok_or(invalid())?;
    let [drive, b':', b'\\', _, ..] = raw.as_bytes() else {
        return Err(invalid().into());
    };
    if !drive.is_ascii_alphabetic()
        || raw[3..].split('\\').any(|p| {
            p.is_empty()
                || p.ends_with(['.', ' '])
                || p.contains([':', '/', '\0', '*', '?', '<', '>', '"', '|'])
        })
    {
        return Err(invalid().into());
    }
    let mut parts = raw[3..].split('\\');
    let first = parts.next().unwrap_or_default().to_ascii_lowercase();
    // Only the sensitive containers themselves are a hard block; their direct
    // children pass and are classified by `sensitive` for a confirmation step.
    // Config.Msi keeps the stricter rule and is rejected at any depth.
    if first == "config.msi" || (sensitive_root(&first).is_some() && parts.count() == 0) {
        return Err(tr!("不能整体清理系统、应用或用户配置根目录").into());
    }
    Ok(*drive)
}

fn check_attributes(meta: &Metadata) -> Result<(), String> {
    if meta.file_attributes()
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
    {
        return Err(link().into());
    }
    Ok(())
}

fn skip_ancestor(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return true;
    };
    let lower = name.to_ascii_lowercase();
    // A profile folder is a broad user container; its protected children are
    // handled individually rather than locking every descendant.
    if path
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("users"))
    {
        return true;
    }
    if matches!(
        lower.as_str(),
        "users"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "appdata"
            | "local"
            | "locallow"
            | "roaming"
            | "programs"
            | "temp"
            | "tmp"
            | ".codex"
            | ".claude"
            | ".gemini"
            | ".qclaw"
            | ".openclaw"
            | "xwechat_files"
            | "telegram desktop"
            | "user data"
            | "antigravity"
            | "antigravity-cli"
            | "jianyingpro"
            | "windows"
            | "system volume information"
    ) {
        return true;
    }
    // Account directories directly under xwechat_files are mixed containers;
    // their individually classified cache children still get checked.
    path.parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("xwechat_files"))
}

fn check_location(entry: &Entry, keep: &KeepList, stop: &AtomicBool) -> Result<(), String> {
    let path = &entry.path;
    let drive = local_name(path)?;
    if !entry.complete || entry.modified.is_none() {
        return Err(tr!("扫描信息不完整，请重新扫描").into());
    }
    // Judge the root with the same measured rules as the scan, not the
    // metadata-free detail variant: an old, large installer in a download
    // area is Suggested by `analyze` but collapses to size 0/generic
    // Protected without its real size and mtime. The scan advice is kept
    // as a second, stricter signal: a stale Protected still blocks even
    // when fresh path rules alone would pass (facts-based downgrades are
    // re-derived during the walk below).
    let (_, local_advice, _) = model::analyze(entry);
    if entry.advice == Advice::Protected || local_advice == Advice::Protected {
        // Keep the established generic protection message for stale advice;
        // path-based component roots get their specific reason in ancestors.
        return Err(blocked().into());
    }
    if keep.covers(path) {
        return Err(tr!("项目或其中的内容已加入白名单").into());
    }
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a NUL-terminated local drive designator.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        return Err(invalid().into());
    }
    for ancestor in path
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        cancelled(stop)?;
        let meta = fs::symlink_metadata(ancestor).map_err(failure)?;
        check_attributes(&meta)?;
        if !meta.is_dir() {
            return Err(changed().into());
        }
        // A plugin installed outside the standard manager layout may still
        // have a manifest alongside the selected assets. Never read its contents.
        for marker in [".codex-plugin", ".claude-plugin"] {
            match fs::symlink_metadata(ancestor.join(marker)) {
                Ok(_) => return Err(blocked().into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(failure(e)),
            }
        }
        if crate::scan::application_root(ancestor, stop) {
            return Err(model::component().2.into());
        }
        if crate::scan::python_env_root(ancestor, stop) {
            return Err(
                tr!("这是 Python 虚拟环境的一部分，单独删除可能导致环境或软件无法运行。").into(),
            );
        }
        if !skip_ancestor(ancestor) {
            let (_, advice, reason) = model::classify_detail(ancestor, true);
            if advice == Advice::Protected {
                return Err(reason.into());
            }
            if let Some(reason) = crate::scan::protected_directory_for(ancestor, Some(path), stop) {
                return Err(reason.into());
            }
        }
    }
    Ok(())
}

// Compare the normalized name of the open object to catch e.g. short-name
// aliases that would bypass path protection. Do not follow a substituted name.
fn check_name(file: &File, path: &Path) -> Result<(), String> {
    let expected = path.to_str().ok_or(invalid())?;
    let mut wide = vec![0u16; expected.encode_utf16().count() + 5];
    // SAFETY: live file handle and writable UTF-16 buffer with declared capacity.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            wide.as_mut_ptr(),
            wide.len() as u32,
            0,
        )
    } as usize;
    if len == 0 {
        return Err(failure(io::Error::last_os_error()));
    }
    if len >= wide.len() {
        return Err(invalid().into());
    }
    let actual = String::from_utf16(&wide[..len]).map_err(|_| invalid())?;
    if !actual
        .strip_prefix(r"\\?\")
        .is_some_and(|name| name.eq_ignore_ascii_case(expected))
    {
        return Err(invalid().into());
    }
    Ok(())
}

fn probe(path: &Path, digest: &mut Sha256) -> Result<(File, Metadata), String> {
    let raw = path.to_str().ok_or(invalid())?;
    if raw.ends_with(['.', ' ']) {
        return Err(invalid().into());
    }
    check_attributes(&fs::symlink_metadata(path).map_err(failure)?)?;
    // Request access only; no disposition, writes or file-content reads. A
    // conflicting open handle makes this check fail before Shell submission.
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES | DELETE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT,
        )
        .open(path)
        .map_err(failure)?;
    let meta = file.metadata().map_err(failure)?;
    check_attributes(&meta)?;
    if (!meta.is_dir() && !meta.is_file()) || meta.file_attributes() & FILE_ATTRIBUTE_SYSTEM != 0 {
        return Err(blocked().into());
    }
    // Fresh metadata drives the same measured rules as the scan, so a
    // descendant that changed since scanning (newer/smaller installer,
    // freshly dropped component) is judged as it is now, not as the
    // stale snapshot assumed. Folders pass size 0: that can only demote
    // Clean signatures to Review here, while every structural Protected
    // verdict above the size gate still blocks.
    let (_, advice, reason) = model::classify_detail_measured(
        path,
        meta.is_dir(),
        meta.modified().ok(),
        meta.len(),
        true,
    );
    if advice == Advice::Protected {
        return Err(
            if reason == model::component().2
                || reason == model::dependency_reason()
                || reason == model::database_reason()
                || reason == model::virtual_disk_reason()
            {
                reason.into()
            } else {
                blocked().into()
            },
        );
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the open handle and the output record live through this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(failure(io::Error::last_os_error()));
    }
    if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return Err(tr!("无法核对项目身份").into());
    }
    digest.update((raw.len() as u64).to_le_bytes());
    digest.update(raw.as_bytes());
    for n in [
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.nNumberOfLinks,
        meta.file_attributes(),
    ] {
        digest.update(n.to_le_bytes());
    }
    for n in [meta.creation_time(), meta.last_write_time(), meta.len()] {
        digest.update(n.to_le_bytes());
    }
    Ok((file, meta))
}

fn inspect(entry: &Entry, keep: &KeepList, stop: &AtomicBool) -> Result<Stamp, String> {
    cancelled(stop)?;
    check_location(entry, keep, stop)?;
    let mut digest = Sha256::new();
    let (target, meta) = probe(&entry.path, &mut digest)?;
    check_name(&target, &entry.path)?;
    if meta.is_dir() != entry.is_dir || meta.modified().ok() != entry.modified {
        return Err(changed().into());
    }
    let mut bytes = if entry.is_dir { 0 } else { meta.len() };
    let mut stack = Vec::new();
    if entry.is_dir {
        stack.push((
            target,
            fs::read_dir(&entry.path).map_err(failure)?,
            entry.path.clone(),
            crate::insight::Facts::default(),
        ));
    }
    // Hold each ancestor handle without delete sharing while walking its
    // children. Memory and open handles scale with depth, not file count.
    loop {
        let root_level = stack.len() == 1;
        let Some((_, iter, folder, facts)) = stack.last_mut() else {
            break;
        };
        cancelled(stop)?;
        let Some(item) = iter.next() else {
            // Check already enumerated names even when a whole parent was
            // selected before an installation appeared underneath it.
            if facts.application(folder) {
                return Err(model::component().2.into());
            }
            let done_facts = *facts;
            let check = if root_level {
                entry.clone()
            } else {
                Entry {
                    path: folder.clone(),
                    name: folder
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    is_dir: true,
                    size: 1,
                    complete: true,
                    modified: None,
                    kind: model::Kind::Other,
                    advice: Advice::Review,
                }
            };
            let (_, advice, reason) = crate::insight::classify(&check, &done_facts);
            if advice == Advice::Protected {
                return Err(reason.into());
            }
            if root_level
                && matches!(entry.advice, Advice::Clean | Advice::Suggested)
                && matches!(advice, Advice::Review | Advice::Protected)
            {
                return Err(blocked().into());
            }
            stack.pop();
            // Fold child protection/user-data flags into the enclosing folder
            // so selecting a parent cannot bypass a nested save/database,
            // component layout or guarded directory.
            if let Some(parent) = stack.last_mut() {
                parent.3.absorb_newest(&done_facts);
            }
            continue;
        };
        let path = item.map_err(failure)?.path();
        let (file, meta) = probe(&path, &mut digest)?;
        if let Some(name) = path.file_name() {
            facts.observe(name, meta.is_dir(), None);
        }
        if meta.is_dir() {
            stack.push((
                file,
                fs::read_dir(&path).map_err(failure)?,
                path,
                crate::insight::Facts::default(),
            ));
        } else {
            bytes = bytes.checked_add(meta.len()).ok_or(changed())?;
            if bytes > entry.size {
                return Err(changed().into());
            }
        }
    }
    cancelled(stop)?;
    if bytes != entry.size
        || fs::symlink_metadata(&entry.path)
            .map_err(failure)?
            .modified()
            .ok()
            != entry.modified
    {
        return Err(changed().into());
    }
    Ok(Stamp(digest.finalize().into()))
}

pub fn check(entry: &Entry, stop: &AtomicBool) -> Result<Stamp, String> {
    cancelled(stop)?;
    inspect(entry, &KeepList::load()?, stop)
}

pub fn recheck(entry: &Entry, stamp: &Stamp, stop: &AtomicBool) -> Result<(), String> {
    if check(entry, stop)? != *stamp {
        return Err(changed().into());
    }
    // Re-read after long traversals too: another window could have added a
    // protected child during the walk.
    if KeepList::load()?.covers(&entry.path) {
        return Err(tr!("白名单已更改，项目已受保护").into());
    }
    cancelled(stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn entry(path: &Path, size: u64) -> Entry {
        let meta = fs::metadata(path).unwrap();
        Entry {
            path: path.to_owned(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            kind: model::Kind::Other,
            is_dir: meta.is_dir(),
            advice: Advice::Review,
            complete: true,
            modified: Some(meta.modified().unwrap()),
            size,
        }
    }

    #[test]
    fn reject_ambiguous_roots_aliases_streams_and_sensitive_containers() {
        for name in [
            r"D:\",
            r"D:foo",
            r"D:\foo\..\bar",
            r"D:\foo.\bar",
            r"D:\foo\bar ",
            r"D:\file:stream",
            r"\\?\D:\foo",
            r"\\server\share\foo",
            r"<示例>\file",
        ] {
            assert!(local_name(Path::new(name)).is_err(), "{name}");
        }
        // The containers themselves, plus Config.Msi at any depth, stay hard-blocked.
        for name in [
            r"C:\Users",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\PerfLogs",
            r"D:\Users",
            r"D:\Config.Msi",
            r"D:\Config.Msi\child",
            r"D:\Config.Msi\nested\file",
        ] {
            assert_eq!(
                local_name(Path::new(name)).unwrap_err(),
                tr!("不能整体清理系统、应用或用户配置根目录"),
                "{name}"
            );
        }
        // One level below a sensitive container is no longer a hard block; the
        // caller gets a confirmation reason from `sensitive` instead.
        for (name, expected) in [
            (r"D:\Users\SomeProfile", Sensitive::UserProfile),
            (r"D:\Program Files\App", Sensitive::Programs),
            (r"D:\Program Files (x86)\App", Sensitive::Programs),
            (r"D:\ProgramData\Vendor", Sensitive::ProgramData),
            (r"C:\PerfLogs\x", Sensitive::PerfLogs),
        ] {
            assert!(local_name(Path::new(name)).is_ok(), "{name}");
            assert_eq!(sensitive(Path::new(name)), Some(expected), "{name}");
        }
        // Deeper paths remain valid and are not sensitive.
        let deeper = Path::new(r"D:\Users\SomeProfile\Downloads\app.zip");
        assert_eq!(local_name(deeper).unwrap(), b'D');
        assert_eq!(sensitive(deeper), None);
    }

    #[test]
    fn sensitive_classifies_one_level_below_each_sensitive_container() {
        for (name, expected) in [
            (r"C:\Users\Alice", Sensitive::UserProfile),
            (r"D:\Users\SomeProfile", Sensitive::UserProfile),
            (r"E:\Users\张三", Sensitive::UserProfile),
            (r"c:\users\alice", Sensitive::UserProfile),
            (r"C:/Users/Alice", Sensitive::UserProfile),
            (r"C:\Users\Alice\", Sensitive::UserProfile),
            (r"C:/Users/Alice/", Sensitive::UserProfile),
            (r"C:\Users\Alice\\", Sensitive::UserProfile),
            (r"C:\Users\desktop.ini", Sensitive::UserProfile),
            (r"D:\Program Files\Vendor", Sensitive::Programs),
            (r"D:\Program Files (x86)\Vendor", Sensitive::Programs),
            (r"D:\program files\Vendor", Sensitive::Programs),
            (r"d:/program files (x86)/vendor", Sensitive::Programs),
            (r"C:\Program Files\readme.txt", Sensitive::Programs),
            (r"D:\ProgramData\Vendor", Sensitive::ProgramData),
            (r"C:\ProgramData\Vendor\", Sensitive::ProgramData),
            (r"C:/ProgramData/Vendor", Sensitive::ProgramData),
            (r"C:\PerfLogs\x", Sensitive::PerfLogs),
            (r"E:\PerfLogs\2026", Sensitive::PerfLogs),
            (r"C:/PerfLogs/x/", Sensitive::PerfLogs),
            (r"C:\PerfLogs\boot.log", Sensitive::PerfLogs),
        ] {
            assert_eq!(sensitive(Path::new(name)), Some(expected), "{name}");
        }
    }

    #[test]
    fn sensitive_ignores_containers_deeper_paths_lookalikes_and_non_local_paths() {
        for name in [
            // The containers themselves.
            r"C:\Users",
            r"C:\Users\",
            r"D:\Users",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\PerfLogs",
            r"D:\Config.Msi",
            // Deeper than one level.
            r"C:\Users\Alice\x",
            r"D:\Users\SomeProfile\Downloads\app.zip",
            r"D:\Program Files\Vendor\bin",
            r"D:\Program Files (x86)\Vendor\bin",
            r"D:\ProgramData\Vendor\data",
            r"C:\PerfLogs\x\y",
            // Non-sensitive containers and look-alikes.
            r"C:\Windows\Temp",
            r"C:\Windows\Users\Alice",
            r"D:\ProgramData2\Vendor",
            r"D:\Users2\Alice",
            r"D:\Program Files (x86) old\Vendor",
            r"E:\PerfLogsArchive\x",
            r"D:\Config.Msi\x",
            // Non-local, relative, drive-relative and malformed spellings.
            r"\\?\C:\Users\Alice",
            r"\\server\share\Users\Alice",
            r"Users\Alice",
            r"relative\Users\Alice",
            r"C:Users\Alice",
            r"C:\",
            r"C:",
            r"C:\Users\\Alice",
            r"C:\Users\.\Alice",
            r"C:\Users\..\Users",
            r"C:\Users\Alice.",
            r"C:\Users\Alice ",
            r"C:\Users\Alice:stream",
            r"C:\Users\Alice\\x",
            r"C:\Users\Alice /x",
        ] {
            assert_eq!(sensitive(Path::new(name)), None, "{name}");
        }
    }

    #[test]
    fn sensitive_reasons_distinguish_folders_from_root_files() {
        use crate::i18n::{Lang, english_entry, set_lang};

        let reasons = [
            (
                Sensitive::UserProfile,
                "整个用户目录：该用户的个人文件将一并进入回收站，请核对",
                "位于用户目录根层的文件，请核对后再回收",
            ),
            (
                Sensitive::Programs,
                "整个软件目录：该软件可能无法运行，请核对",
                "位于软件安装目录根层的文件，请核对后再回收",
            ),
            (
                Sensitive::ProgramData,
                "整个程序数据目录：相关软件的配置和数据会丢失，请核对",
                "位于程序数据目录根层的文件，请核对后再回收",
            ),
            (
                Sensitive::PerfLogs,
                "系统性能日志目录，请核对",
                "位于系统性能日志目录根层的文件，请核对后再回收",
            ),
        ];
        // Chinese source keys are returned as-is in the default language and
        // each one has a non-empty English entry in lib.en.json.
        set_lang(Lang::Zh);
        for (kind, dir, file) in reasons {
            assert_eq!(kind.reason(true), dir, "{kind:?}");
            assert_eq!(kind.reason(false), file, "{kind:?}");
            assert!(
                english_entry(dir).is_some_and(|text| !text.is_empty()),
                "{dir}"
            );
            assert!(
                english_entry(file).is_some_and(|text| !text.is_empty()),
                "{file}"
            );
        }
        // Switching the thread-local test language translates every reason.
        set_lang(Lang::En);
        for (kind, dir, file) in reasons {
            assert_ne!(kind.reason(true), dir, "{kind:?}");
            assert_ne!(kind.reason(false), file, "{kind:?}");
            assert_eq!(kind.reason(true), english_entry(dir).unwrap(), "{kind:?}");
            assert_eq!(kind.reason(false), english_entry(file).unwrap(), "{kind:?}");
        }
        set_lang(Lang::Zh);
    }

    #[test]
    fn preflight_rejects_a_component_or_a_parent_containing_an_installed_app() {
        let root = std::env::temp_dir().join(format!("app-guard-check-{}", std::process::id()));
        let app = root.join("Editor");
        let assets = app.join("Themes");
        fs::create_dir_all(&assets).unwrap();
        let files = [
            app.join("Editor.exe"),
            app.join("lib.dll"),
            assets.join("icon.png"),
        ];
        for path in &files {
            fs::write(path, b"a").unwrap();
        }
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let part = inspect(&entry(&assets, 1), &keep, &stop);
        let parent = inspect(&entry(&root, 3), &keep, &stop);
        for path in files {
            fs::remove_file(path).unwrap();
        }
        for path in [assets, app, root] {
            fs::remove_dir(path).unwrap();
        }
        assert_eq!(part.unwrap_err(), model::component().2);
        assert_eq!(parent.unwrap_err(), model::component().2);
    }

    #[test]
    fn plugin_guard_checks_stale_advice_parents_and_new_sibling_manifests() {
        let root = std::env::temp_dir().join(format!(
            "plugin-guard-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let plugins = root.join(r".Codex\Plugins\cache\vendor");
        let normal = root.join("GPUCache");
        let marker = root.join(".codex-plugin");
        let stop = AtomicBool::new(false);
        fs::create_dir(&normal).unwrap();
        fs::write(normal.join("asset"), b"a").unwrap();
        let good = entry(&normal, 1);
        let stamp = check(&good, &stop).unwrap();
        recheck(&good, &stamp, &stop).unwrap();
        fs::create_dir_all(&plugins).unwrap();
        let skill = plugins.join("SKILL.md");
        fs::write(&skill, b"s").unwrap();
        for (p, size) in [(&root, 2), (&plugins, 1), (&skill, 1)] {
            let mut stale = entry(p, size);
            stale.advice = Advice::Clean;
            assert_eq!(check(&stale, &stop).unwrap_err(), blocked());
            assert_eq!(recheck(&stale, &stamp, &stop).unwrap_err(), blocked());
        }
        fs::create_dir(&marker).unwrap();
        assert_eq!(recheck(&good, &stamp, &stop).unwrap_err(), blocked());
        fs::remove_dir(&marker).unwrap();
        fs::remove_file(&skill).unwrap();
        fs::remove_file(normal.join("asset")).unwrap();
        fs::remove_dir(&normal).unwrap();
        for p in plugins.ancestors().take_while(|p| p.starts_with(&root)) {
            fs::remove_dir(p).unwrap();
        }
    }

    #[test]
    fn parent_preflight_rejects_nested_project_or_virtual_disk_and_stale_clean_advice() {
        let root = std::env::temp_dir().join(format!(
            "preflight-parent-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = root.join("Cache");
        let child = cache.join("Art.psd");
        fs::create_dir_all(&cache).unwrap();
        fs::write(&child, b"a").unwrap();
        let stop = AtomicBool::new(false);
        let keep = KeepList::default();
        let mut stale_cache = entry(&cache, 1);
        stale_cache.advice = Advice::Suggested;
        let cache_rejected = inspect(&stale_cache, &keep, &stop);
        let mut stale_parent = entry(&root, 1);
        stale_parent.advice = Advice::Suggested;
        let parent_rejected = inspect(&stale_parent, &keep, &stop);
        fs::remove_file(&child).unwrap();
        fs::write(cache.join("disk.vmdk"), b"a").unwrap();
        let mut vmdk_cache = entry(&cache, 1);
        vmdk_cache.advice = Advice::Suggested;
        let vmdk_rejected = inspect(&vmdk_cache, &keep, &stop);
        let mut vmdk_parent = entry(&root, 1);
        vmdk_parent.advice = Advice::Suggested;
        let vmdk_parent_rejected = inspect(&vmdk_parent, &keep, &stop);
        fs::remove_file(cache.join("disk.vmdk")).unwrap();
        fs::remove_dir(cache).unwrap();
        fs::remove_dir(root).unwrap();
        assert_eq!(cache_rejected.unwrap_err(), blocked());
        assert_eq!(parent_rejected.unwrap_err(), blocked());
        assert_eq!(vmdk_rejected.unwrap_err(), model::virtual_disk_reason());
        assert_eq!(
            vmdk_parent_rejected.unwrap_err(),
            model::virtual_disk_reason()
        );
    }

    #[test]
    fn freshly_scanned_nested_folder_can_be_checked_and_rechecked() {
        let root = std::env::temp_dir().join(format!("scan-to-preview-{}", std::process::id()));
        let alpha = root.join("folder");
        let cache = alpha.join("GPUCache");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&alpha).unwrap();
        // Ensure a newly created child and its parent don't share a timestamp.
        std::thread::sleep(Duration::from_millis(25));
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("item.log"), b"hello").unwrap();
        fs::write(alpha.join("data.mp4"), b"contents").unwrap();
        let stop = AtomicBool::new(false);
        let keep = KeepList::default();
        let mut page = crate::page::Page::new(root.clone());
        crate::scan::browse(&root, &stop, None, false, |msg| {
            page.apply_with_keep(msg, &keep)
        });
        page.finish_batch();
        let picked = &page.entries[0];
        let fresh = entry(&alpha, 13);
        let checked = inspect(picked, &keep, &stop);
        let second = inspect(&fresh, &keep, &stop);
        fs::remove_file(cache.join("item.log")).unwrap();
        fs::remove_file(alpha.join("data.mp4")).unwrap();
        fs::remove_dir(cache).unwrap();
        fs::remove_dir(alpha).unwrap();
        fs::remove_dir(root).unwrap();
        assert!(
            checked.is_ok(),
            "{picked:?} {fresh:?} {checked:?} {second:?}"
        );
        assert_eq!(checked, second);
    }

    #[test]
    fn a_changed_descendant_invalidates_the_plan_even_if_size_matches() {
        let root = std::env::temp_dir().join(format!("preflight-change-{}", std::process::id()));
        let nested = root.join("资料");
        let child = nested.join("note.txt");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&nested).unwrap();
        fs::write(&child, b"one").unwrap();
        let stop = AtomicBool::new(false);
        let keep = KeepList::default();
        let item = entry(&root, 3);
        let stamp = inspect(&item, &keep, &stop);
        let same = inspect(&item, &keep, &stop);
        fs::write(&child, b"two").unwrap();
        File::options()
            .write(true)
            .open(&child)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000))
            .unwrap();
        let replaced = inspect(&item, &keep, &stop);
        fs::write(&child, b"more").unwrap();
        let grown = inspect(&item, &keep, &stop);
        fs::remove_file(child).unwrap();
        fs::remove_dir(nested).unwrap();
        fs::remove_dir(root).unwrap();
        let stamp = stamp.unwrap();
        assert_eq!(same.unwrap(), stamp);
        assert_ne!(replaced.unwrap(), stamp);
        assert_eq!(grown.unwrap_err(), changed());
    }

    fn aged_file(path: &Path, bytes: u64, days: u64) {
        let file = File::create(path).unwrap();
        file.set_len(bytes).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400))
            .unwrap();
    }

    #[test]
    fn historical_installers_pass_with_fresh_metadata_despite_unrelated_siblings() {
        let root = std::env::temp_dir().join(format!(
            "pf-historical-{}",
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let downloads = root.join("Downloads");
        let elsewhere = root.join("Elsewhere");
        fs::create_dir_all(&downloads).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        let mib = 1024 * 1024u64;
        let setup = downloads.join("setup.exe");
        let archive = downloads.join("app.zip");
        let recent = downloads.join("recent.exe");
        let small_old = downloads.join("small-old.exe");
        let stray_save = downloads.join("progress.sav");
        let outside = elsewhere.join("setup.exe");
        aged_file(&setup, 9 * mib, 120);
        aged_file(&archive, 9 * mib, 120);
        aged_file(&recent, 9 * mib, 1);
        aged_file(&small_old, mib, 120);
        aged_file(&outside, 9 * mib, 120);
        fs::write(&stray_save, b"save").unwrap();
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let mut historical = entry(&setup, 9 * mib);
        historical.advice = Advice::Suggested;
        let setup_result = inspect(&historical, &keep, &stop);
        let setup_again = inspect(&historical, &keep, &stop);
        let mut zip = entry(&archive, 9 * mib);
        zip.advice = Advice::Suggested;
        let zip_result = inspect(&zip, &keep, &stop);
        let mut recent_entry = entry(&recent, 9 * mib);
        recent_entry.advice = Advice::Suggested;
        let recent_result = inspect(&recent_entry, &keep, &stop);
        let mut small_entry = entry(&small_old, mib);
        small_entry.advice = Advice::Suggested;
        let small_result = inspect(&small_entry, &keep, &stop);
        let mut outside_entry = entry(&outside, 9 * mib);
        outside_entry.advice = Advice::Suggested;
        let outside_result = inspect(&outside_entry, &keep, &stop);
        for path in [&setup, &archive, &recent, &small_old, &outside] {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_file(&stray_save);
        let _ = fs::remove_dir(&downloads);
        let _ = fs::remove_dir(&elsewhere);
        let _ = fs::remove_dir(&root);
        assert!(setup_result.is_ok(), "{setup_result:?}");
        assert_eq!(setup_again.unwrap(), setup_result.unwrap());
        assert!(zip_result.is_ok(), "{zip_result:?}");
        // Root entries judged Protected at the entry point keep the
        // established generic message; descendant components (previous
        // test) surface the specific component reason from the probe.
        assert_eq!(recent_result.unwrap_err(), blocked());
        assert_eq!(small_result.unwrap_err(), blocked());
        assert_eq!(outside_result.unwrap_err(), blocked());
    }

    #[test]
    fn ancestor_database_does_not_condemn_sibling_cache_but_still_guards_itself() {
        let root = std::env::temp_dir().join(format!(
            "pf-sibling-db-{}",
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let app = root.join("AppData").join("Roaming").join("TestApp");
        let crashpad = app.join("Crashpad");
        fs::create_dir_all(&crashpad).unwrap();
        let dump = crashpad.join("dump.dmp");
        fs::write(&dump, b"dump").unwrap();
        let db = app.join("settings.db");
        fs::write(&db, b"db").unwrap();
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let mut cache = entry(&crashpad, 4);
        cache.advice = Advice::Clean;
        let cache_result = inspect(&cache, &keep, &stop);
        let mut db_entry = entry(&db, 2);
        db_entry.advice = Advice::Review;
        let db_result = inspect(&db_entry, &keep, &stop);
        let mut parent = entry(&app, 6);
        parent.advice = Advice::Clean;
        let parent_result = inspect(&parent, &keep, &stop);
        let _ = fs::remove_file(&dump);
        let _ = fs::remove_file(&db);
        let _ = fs::remove_dir(&crashpad);
        for ancestor in app.ancestors().take_while(|p| p.starts_with(&root)) {
            let _ = fs::remove_dir(ancestor);
        }
        assert!(cache_result.is_ok(), "{cache_result:?}");
        assert!(db_result.is_err());
        assert!(parent_result.is_err());
    }

    #[test]
    fn folder_payloads_block_whole_folder_cleanup_with_their_reason() {
        let root = std::env::temp_dir().join(format!(
            "pf-payload-{}",
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let download = root.join("XLLiveUD").join("Download");
        let cache = root.join("npm-cache");
        let tool = cache
            .join("_npx")
            .join("pkg")
            .join("node_modules")
            .join("tool");
        fs::create_dir_all(&download).unwrap();
        fs::create_dir_all(cache.join("_cacache")).unwrap();
        fs::create_dir_all(&tool).unwrap();
        let payload = download.join("payload.exe");
        fs::write(&payload, b"exe").unwrap();
        let cached = cache.join("_cacache").join("blob");
        fs::write(&cached, b"blob").unwrap();
        let script = tool.join("index.js");
        fs::write(&script, b"js").unwrap();
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let mut bundle = entry(&download, 3);
        bundle.advice = Advice::Suggested;
        let bundle_result = inspect(&bundle, &keep, &stop);
        let mut npm = entry(&cache, 6);
        npm.advice = Advice::Clean;
        let npm_result = inspect(&npm, &keep, &stop);
        for path in [&payload, &cached, &script] {
            let _ = fs::remove_file(path);
        }
        for dir in [&download, download.parent().unwrap(), &tool] {
            let _ = fs::remove_dir(dir);
        }
        let mut dir = cache.join("_npx").join("pkg").join("node_modules");
        loop {
            let _ = fs::remove_dir(&dir);
            if dir == cache {
                break;
            }
            dir.pop();
        }
        let _ = fs::remove_dir(&root);
        assert_eq!(bundle_result.unwrap_err(), model::component().2);
        assert_eq!(npm_result.unwrap_err(), model::dependency_reason());
    }

    #[test]
    fn reject_incomplete_locked_protected_missing_and_cancelled_targets() {
        let root = std::env::temp_dir().join(format!("preflight-guard-{}", std::process::id()));
        let git = root.join(".git");
        let file = root.join("sample.txt");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&git).unwrap();
        fs::write(&file, b"one").unwrap();
        let stop = AtomicBool::new(false);
        let keep = KeepList::default();
        let protected = inspect(&entry(&root, 3), &keep, &stop);
        let mut item = entry(&file, 3);
        let ok = inspect(&item, &keep, &stop);
        let held = File::options()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        let locked = inspect(&item, &keep, &stop);
        drop(held);
        item.complete = false;
        let incomplete = inspect(&item, &keep, &stop);
        item.complete = true;
        let cancelled = check(&item, &AtomicBool::new(true));
        fs::remove_file(file).unwrap();
        let missing = inspect(&item, &keep, &stop);
        fs::remove_dir(git).unwrap();
        fs::remove_dir(root).unwrap();
        assert!(ok.is_ok(), "{ok:?}");
        assert_eq!(protected.unwrap_err(), blocked());
        assert!(locked.is_err() && missing.is_err() && incomplete.is_err());
        assert_eq!(cancelled.unwrap_err(), tr!("已停止检查"));
    }

    #[test]
    fn same_size_and_same_mtime_replacement_is_rejected_before_submission() {
        let root = std::env::temp_dir().join(format!(
            "pf-identity-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("sample.bin");
        let old_path = root.join("old.bin");
        fs::write(&path, b"old!").unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000))
            .unwrap();
        let stop = AtomicBool::new(false);
        let keep = KeepList::default();
        let item = entry(&path, 4);
        let modified = item.modified.unwrap();
        let stamp = inspect(&item, &keep, &stop).unwrap();
        // An unchanged file still rechecks successfully.
        recheck(&item, &stamp, &stop).unwrap();

        // Replace the path with a different file object of the same size and mtime.
        fs::rename(&path, &old_path).unwrap();
        fs::write(&path, b"new!").unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let meta = fs::metadata(&path).unwrap();
        assert_eq!(meta.len(), item.size);
        assert_eq!(meta.modified().ok(), item.modified);

        // The old preview stamp must be rejected instead of authorizing the replacement.
        assert_eq!(recheck(&item, &stamp, &stop).unwrap_err(), changed());
        // A fresh preview sees the new object and obtains a new stamp.
        let fresh = inspect(&item, &keep, &stop).unwrap();
        assert_ne!(fresh, stamp);
        recheck(&item, &fresh, &stop).unwrap();

        fs::remove_file(&path).unwrap();
        fs::remove_file(&old_path).unwrap();
        fs::remove_dir(&root).unwrap();
    }
}
