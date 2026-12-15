//! Only enumerate items the current user's Shell exposes. Never traverse $Recycle.Bin
//! or access the deleted payload, including when running with elevated privileges.
use super::{Apartment, drive_root, fixed_root};
use crate::tr;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{FILETIME, PROPERTYKEY},
        System::Com::CoTaskMemFree,
        UI::Shell::{
            BHID_EnumItems, FMTID_Displaced, FMTID_Storage, FOLDERID_RecycleBinFolder,
            IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT, PID_DISPLACED_DATE,
            PID_DISPLACED_FROM, SHGetKnownFolderItem, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
        },
    },
    core::{Interface, PWSTR},
};

const MAX_INSPECTED: usize = 2048;
const MAX_PREVIEW: usize = 80;
const FROM: PROPERTYKEY = PROPERTYKEY {
    fmtid: FMTID_Displaced,
    pid: PID_DISPLACED_FROM,
};
const DELETED: PROPERTYKEY = PROPERTYKEY {
    fmtid: FMTID_Displaced,
    pid: PID_DISPLACED_DATE,
};
// PKEY_Size (propkey.h).
const SIZE: PROPERTYKEY = PROPERTYKEY {
    fmtid: FMTID_Storage,
    pid: 12,
};

pub struct BinEntry {
    pub name: String,
    pub folder: Option<String>,
    pub deleted: Option<SystemTime>,
    pub size: Option<u64>,
}

fn deletion_time(raw: FILETIME) -> Option<SystemTime> {
    let ticks = u64::from(raw.dwHighDateTime) << 32 | u64::from(raw.dwLowDateTime);
    let seconds = (ticks / 10_000_000).checked_sub(11_644_473_600)?;
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

// The Shell returns NUL-terminated strings owned by the caller.
unsafe fn take_text(raw: PWSTR) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    let text = unsafe { raw.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    text.filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
}

fn same_drive(text: &str, root: [u16; 4]) -> bool {
    drive_root(Path::new(text)).is_ok_and(|drive| drive == root)
}

fn display_name(raw: &str) -> Option<String> {
    // Explorer can include the original directory in SIGDN_NORMALDISPLAY.
    // The preview has a separate row for that directory.
    Path::new(raw).file_name()?.to_str().map(str::to_owned)
}

fn read_entry(item: IShellItem, root: [u16; 4]) -> Option<BinEntry> {
    let item = item.cast::<IShellItem2>().ok()?;
    // SAFETY: all calls stay inside the active STA; each returned string is freed once.
    unsafe {
        let folder = item.GetString(&FROM).ok().and_then(|p| take_text(p));
        let matches = match &folder {
            Some(path) => same_drive(path, root),
            None => same_drive(
                &take_text(item.GetDisplayName(SIGDN_FILESYSPATH).ok()?)?,
                root,
            ),
        };
        if !matches {
            return None;
        }
        let raw = take_text(item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?)?;
        let name = display_name(&raw)?;
        Some(BinEntry {
            name,
            folder,
            deleted: item.GetFileTime(&DELETED).ok().and_then(deletion_time),
            size: item.GetUInt64(&SIZE).ok().filter(|&n| n != u64::MAX),
        })
    }
}

pub fn bin_entries(path: &Path, stop: &AtomicBool) -> Result<Vec<BinEntry>, String> {
    let root = fixed_root(path)?;
    let _sta = Apartment::start()?;
    // SAFETY: no COM interface escapes this worker or outlives the apartment guard.
    let bin: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }
            .map_err(|_| tr!("无法连接系统回收站"))?;
    let items: IEnumShellItems = unsafe { bin.BindToHandler(None, &BHID_EnumItems) }
        .map_err(|_| tr!("无法读取回收站明细"))?;
    let mut rows = Vec::new();
    // Shell exposes all volumes together. Cap both the search and the retained rows.
    for _ in 0..MAX_INSPECTED {
        if stop.load(Ordering::Relaxed) || rows.len() == MAX_PREVIEW {
            break;
        }
        let mut slot = [None];
        // SAFETY: one-element requests allow null pceltFetched. S_FALSE leaves an empty slot.
        unsafe { items.Next(&mut slot, None) }.map_err(|_| tr!("读取中断，请刷新回收站"))?;
        let [Some(item)] = slot else { break };
        if let Some(entry) = read_entry(item, root) {
            rows.push(entry);
        }
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row.deleted));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_names_do_not_repeat_the_original_directory() {
        for raw in [r"D:\资料\记录.txt", "记录.txt"] {
            assert_eq!(display_name(raw).as_deref(), Some("记录.txt"));
        }
        assert!(display_name(r"D:\").is_none());
    }

    #[test]
    fn preview_rejects_unrelated_or_unattributed_drives() {
        let root = drive_root(Path::new(r"D:\资料")).unwrap();
        assert!(same_drive(r"d:\", root));
        assert!(same_drive(r"D:\$Recycle.Bin\folder\$Rxyz", root));
        for other in [r"C:\资料", "D:", r"\\server\D$", "", "D:relative"] {
            assert!(!same_drive(other, root));
        }
    }

    #[test]
    fn missing_shell_time_is_not_an_epoch_date() {
        let time = |ticks: u64| FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        assert_eq!(deletion_time(time(0)), None);
        assert_eq!(
            deletion_time(time(116_444_736_010_000_000)),
            Some(UNIX_EPOCH + Duration::from_secs(1))
        );
    }
}
