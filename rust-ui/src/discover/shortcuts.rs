//! Read the stored path only. Do not resolve, launch or search for moved targets.
use super::{
    Advice, AtomicBool, Hit, HitTag, KeepList, Metadata, Ordering, Path, PathBuf, candidate, model,
};
use crate::tr;
use std::{
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    ptr::null_mut,
};
use windows::{
    Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistStream,
        },
        UI::Shell::{IShellLinkW, SHCreateMemStream, SLGP_RAWPATH, ShellLink},
    },
    core::Interface,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, GetDriveTypeW, GetVolumeInformationW,
};

const MAX_CHECKS: usize = 2500;
const MAX_HITS: usize = 80;
const MAX_BYTES: u64 = 256 * 1024;
const UNAVAILABLE: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    | FILE_ATTRIBUTE_RECALL_ON_OPEN;

#[derive(Default)]
pub(super) struct Inspector {
    checked: usize,
    hits: usize,
    reader: ShortcutReader,
}

#[derive(Default)]
pub struct ShortcutReader(Option<Apartment>);

// COM must be uninitialized on the original discovery worker.
struct Apartment(std::marker::PhantomData<*mut ()>);

impl Apartment {
    fn new() -> Option<Self> {
        // SAFETY: the paired Drop runs for both S_OK and S_FALSE on this thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .ok()?;
        Some(Self(std::marker::PhantomData))
    }

    fn target(&self, data: &[u8]) -> Option<PathBuf> {
        let mut raw = [0u16; 1024];
        // SAFETY: the worker owns its STA and all COM objects stay local. The
        // bounded memory stream never supplies a working directory to the shell.
        unsafe {
            let stream = SHCreateMemStream(Some(data))?;
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let storage = link.cast::<IPersistStream>().ok()?;
            storage.Load(&stream).ok()?;
            link.GetPath(&mut raw, null_mut(), SLGP_RAWPATH.0 as u32)
                .ok()?;
        }
        let len = raw.iter().position(|&w| w == 0)?;
        if len == 0 || len >= 259 {
            // IShellLinkW may truncate a long path at MAX_PATH.
            return None;
        }
        Some(PathBuf::from(String::from_utf16(&raw[..len]).ok()?))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: the successful CoInitializeEx call belongs to this worker.
        unsafe { CoUninitialize() };
    }
}

fn drive(path: &Path) -> Option<[u16; 4]> {
    let text = path.to_str()?;
    let [letter, b':', b'\\', ..] = text.as_bytes() else {
        return None;
    };
    if !letter.is_ascii_alphabetic()
        || text[3..].split('\\').any(|s| {
            s.is_empty()
                || s.ends_with([' ', '.'])
                || s.contains(['/', '%', ':', '*', '?', '<', '>', '"', '|'])
                || s.chars().any(char::is_control)
        })
    {
        return None;
    }
    let root = [*letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a NUL-terminated drive designator. Exclude removable,
    // disconnected, unknown and mapped drives before any target filesystem IO.
    (unsafe { GetDriveTypeW(root.as_ptr()) } == 3).then_some(root)
}

fn serial(root: &[u16; 4]) -> Option<u32> {
    let mut value = 0;
    // SAFETY: root is terminated and value is the only requested output.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            null_mut(),
            0,
            &mut value,
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        )
    };
    (ok != 0).then_some(value)
}

fn word(data: &[u8], index: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(index..index + 4)?.try_into().ok()?,
    ))
}

// The shell can store only an item list (e.g. shortcuts created after the
// target disappeared). If LinkInfo is present require a local fixed volume
// and verify its serial, rather than trusting a potentially reassigned letter.
fn recorded_volume(data: &[u8]) -> Option<Option<u32>> {
    if word(data, 0)? != 76 {
        return None;
    }
    let flags = word(data, 20)?;
    // Skip advertised installers and expandable paths.
    if flags & (0x1000 | 0x200 | 0x0200_0000) != 0 {
        return None;
    }
    let mut start = 76;
    if flags & 1 != 0 {
        let size = u16::from_le_bytes(data.get(76..78)?.try_into().ok()?);
        start = 78 + usize::from(size);
    }
    if flags & 2 == 0 {
        return (flags & 1 != 0 && start <= data.len()).then_some(None);
    }
    let rest = data.get(start..)?;
    let info = rest.get(..word(rest, 0)? as usize)?;
    if word(info, 8)? != 1 {
        return None;
    }
    let volume = info.get(word(info, 12)? as usize..)?;
    if word(volume, 4)? != 3 {
        return None;
    }
    Some(Some(word(volume, 8)?))
}

fn missing(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(2 | 3))
}

fn confirmed_missing(path: &Path, volume: Option<u32>, stop: &AtomicBool) -> bool {
    let Some(disk) = drive(path) else {
        return false;
    };
    let Some(current) = serial(&disk) else {
        return false;
    };
    if volume.is_some_and(|id| id != current) {
        return false;
    }
    // Walk from the root so a junction or cloud placeholder cannot redirect
    // the next probe to an offline location or a network share.
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        match fs::symlink_metadata(part) {
            Ok(meta) if meta.file_attributes() & UNAVAILABLE == 0 && meta.is_dir() => (),
            Err(err) if missing(&err) && part.parent().is_some() => {
                return serial(&disk) == Some(current)
                    && fs::symlink_metadata(part).is_err_and(|err| missing(&err));
            }
            _ => return false,
        }
    }
    false
}

impl Inspector {
    pub(super) fn inspect(
        &mut self,
        path: &Path,
        meta: &Metadata,
        keep: &KeepList,
        stop: &AtomicBool,
    ) -> Option<Hit> {
        if self.checked >= MAX_CHECKS
            || self.hits >= MAX_HITS
            || stop.load(Ordering::Relaxed)
            || !(76..=MAX_BYTES).contains(&meta.len())
            || meta.file_attributes() & (UNAVAILABLE | FILE_ATTRIBUTE_SYSTEM) != 0
            || keep.covers(path)
        {
            return None;
        }
        let mut entry = candidate(path.to_owned(), meta);
        let (kind, advice, _) = model::analyze(&entry);
        if advice == Advice::Protected {
            return None;
        }
        self.checked += 1;
        let (target, volume) = self.reader.read_local(path, meta, stop)?;
        if keep.covers(&target) || !confirmed_missing(&target, volume, stop) {
            return None;
        }
        self.hits += 1;
        entry.kind = kind;
        entry.advice = Advice::Suggested;
        Some((
            entry,
            tr!(
                "失效快捷方式 · 未找到目标：{}。仅回收快捷方式本身。",
                target.display()
            )
            .into(),
            HitTag::Other,
        ))
    }
}

impl ShortcutReader {
    /// Read a local .lnk from a checked directory, without resolving its target.
    pub fn stored_target(&mut self, path: &Path, stop: &AtomicBool) -> Option<PathBuf> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            return None;
        }
        let meta = fs::symlink_metadata(path).ok()?;
        let (target, _) = self.read_local(path, &meta, stop)?;
        Some(target)
    }

    fn read_local(
        &mut self,
        path: &Path,
        meta: &Metadata,
        stop: &AtomicBool,
    ) -> Option<(PathBuf, Option<u32>)> {
        if stop.load(Ordering::Relaxed)
            || !meta.is_file()
            || !(76..=MAX_BYTES).contains(&meta.len())
            || meta.file_attributes() & (UNAVAILABLE | FILE_ATTRIBUTE_SYSTEM) != 0
        {
            return None;
        }
        drive(path)?;
        let file = File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
            .ok()?;
        let actual = file.metadata().ok()?;
        if !actual.is_file()
            || actual.file_attributes() & (UNAVAILABLE | FILE_ATTRIBUTE_SYSTEM) != 0
            || actual.len() != meta.len()
            || actual.modified().ok() != meta.modified().ok()
        {
            return None;
        }
        let mut data = Vec::with_capacity(actual.len() as usize);
        file.take(MAX_BYTES + 1).read_to_end(&mut data).ok()?;
        if data.len() as u64 != actual.len() || stop.load(Ordering::Relaxed) {
            return None;
        }
        let volume = recorded_volume(&data)?;
        if self.0.is_none() {
            self.0 = Apartment::new();
        }
        let target = self.0.as_ref()?.target(&data)?;
        Some((target, volume))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{Win32::System::Com::IPersistFile, core::HSTRING};

    #[test]
    fn unknown_locations_errors_and_reassigned_volumes_are_not_broken() {
        for path in [
            r"\\server\archive\test",
            r"\\?\D:\work\a",
            r"D:\%APPDATA%\a",
            r"D:\dir\..\file",
            r"x:user",
            r"D:\folder:stream",
        ] {
            assert!(drive(Path::new(path)).is_none());
        }
        for code in [5, 21, 32, 53, 123, 1167] {
            assert!(!missing(&io::Error::from_raw_os_error(code)));
        }
        let target = std::env::temp_dir().join(format!("absent-link-{}", std::process::id()));
        let id = serial(&drive(&target).unwrap()).unwrap();
        assert!(!confirmed_missing(
            &target,
            Some(id ^ 1),
            &AtomicBool::new(false)
        ));
        assert!(!confirmed_missing(
            &target,
            Some(id),
            &AtomicBool::new(true)
        ));
    }

    #[test]
    fn only_a_missing_target_yields_the_shortcut_itself() {
        let dir = std::env::temp_dir().join(format!("link-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let target = dir.join("资料.txt");
        let link = dir.join("本地.LNK");
        let bad = dir.join("invalid.lnk");
        fs::write(&target, b"ok").unwrap();
        fs::write(&bad, [0u8; 128]).unwrap();
        {
            let _sta = Apartment::new().unwrap();
            // SAFETY: all interface references and strings outlive the calls.
            unsafe {
                let shortcut: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                shortcut
                    .SetPath(&HSTRING::from(target.as_os_str()))
                    .unwrap();
                shortcut
                    .cast::<IPersistFile>()
                    .unwrap()
                    .Save(&HSTRING::from(link.as_os_str()), true)
                    .unwrap();
            }
        }
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let scan = || super::super::find(&dir, &keep, &stop, |_, _| ()).unwrap();
        let valid = scan();
        fs::remove_file(&target).unwrap();
        let broken = scan();
        let meta = fs::metadata(&link).unwrap();
        for mut inspector in [
            Inspector {
                checked: MAX_CHECKS,
                ..Default::default()
            },
            Inspector {
                hits: MAX_HITS,
                ..Default::default()
            },
        ] {
            assert!(inspector.inspect(&link, &meta, &keep, &stop).is_none());
        }
        fs::remove_file(&link).unwrap();
        fs::remove_file(&bad).unwrap();
        fs::remove_dir(&dir).unwrap();
        assert!(valid.is_empty());
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].0.path, link);
        assert_eq!(broken[0].0.advice, Advice::Suggested);
        assert_eq!(broken[0].0.size, meta.len());
        assert!(broken[0].1.contains("资料.txt"));
    }
}
