//! Read-only Explorer integration. Each public operation runs on its own STA worker.
use crate::tr;
use std::{fs, io, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    Win32::{
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize,
            },
            Variant::VARIANT,
        },
        UI::Shell::{
            CSIDL_BITBUCKET, IShellDispatch, SHOpenFolderAndSelectItems, SHParseDisplayName, Shell,
        },
    },
    core::PCWSTR,
};
use windows_sys::Win32::{
    Storage::FileSystem::GetDriveTypeW,
    UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW},
};

mod bin;
pub use bin::{BinEntry, bin_entries};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BinStats {
    pub count: u64,
    pub bytes: u64,
}

struct Apartment;
impl Apartment {
    fn start() -> Result<Self, String> {
        // SAFETY: the guard stays on this worker until all Shell objects are released.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|_| tr!("无法初始化 Windows 资源管理器"))?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances S_OK and S_FALSE, never runs after a failed initializer.
        unsafe { CoUninitialize() };
    }
}

fn drive_root(path: &Path) -> Result<[u16; 4], String> {
    let [letter, b':', b'\\' | b'/', ..] = path.as_os_str().as_encoded_bytes() else {
        return Err(tr!("请选择本地磁盘").into());
    };
    if !letter.is_ascii_alphabetic() {
        return Err(tr!("盘符无效").into());
    }
    Ok([
        letter.to_ascii_uppercase() as u16,
        b':' as u16,
        b'\\' as u16,
        0,
    ])
}

fn stats(info: SHQUERYRBINFO) -> Result<BinStats, String> {
    Ok(BinStats {
        count: info
            .i64NumItems
            .try_into()
            .map_err(|_| tr!("回收站项目数无效"))?,
        bytes: info.i64Size.try_into().map_err(|_| tr!("回收站大小无效"))?,
    })
}

fn fixed_root(path: &Path) -> Result<[u16; 4], String> {
    let root = drive_root(path)?;
    // SAFETY: root is a NUL-terminated drive path.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        return Err(tr!("仅支持本机固定磁盘的回收站").into());
    }
    Ok(root)
}

/// Never pass a null path: Windows would report all volumes combined.
pub fn bin_stats(path: &Path) -> Result<BinStats, String> {
    let root = fixed_root(path)?;
    let _sta = Apartment::start()?;
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the output structure is sized for the target ABI.
    let hr = unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
    if hr != 0 {
        return Err(tr!("无法查询此盘回收站（0x{}）", format!("{hr:08X}")));
    }
    stats(info)
}

// Use Shell.Explore's folder-only interface, never ShellExecute or an open-file verb.
fn explore(folder: VARIANT) -> Result<(), String> {
    let _sta = Apartment::start()?;
    // SAFETY: the dispatcher is created, used and released on the same STA.
    let shell: IShellDispatch = unsafe { CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER) }
        .map_err(|_| tr!("无法启动资源管理器"))?;
    unsafe { shell.Explore(&folder) }.map_err(|_| tr!("无法打开此文件夹").into())
}

pub fn open_bin() -> Result<(), String> {
    explore(VARIANT::from(CSIDL_BITBUCKET as i32))
}

#[derive(Debug, PartialEq)]
enum Target<'a> {
    Folder(&'a str),
    Select(&'a str),
}

fn target(path: &Path) -> Result<Target<'_>, String> {
    drive_root(path)?;
    let text = path.to_str().ok_or(tr!("路径字符无法识别"))?;
    if text[3..]
        .trim_end_matches(['/', '\\'])
        .split(['/', '\\'])
        .any(|part| {
            part.ends_with([' ', '.']) || part.contains([':', '\0', '"', '*', '?', '<', '>', '|'])
        })
    {
        return Err(tr!("路径无效").into());
    }
    // Probe parents first, before a child lookup could follow a junction.
    let mut is_dir = false;
    for component in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(component).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => tr!("路径不存在，可能已被移动或删除"),
            io::ErrorKind::PermissionDenied => tr!("没有访问此路径的权限"),
            _ => tr!("无法访问此路径"),
        })?;
        if crate::scan::is_link(&meta) || !(meta.is_file() || meta.is_dir()) {
            return Err(tr!("无法定位链接或特殊项目").into());
        }
        is_dir = meta.is_dir();
    }
    Ok(if is_dir {
        Target::Folder(text)
    } else {
        Target::Select(text)
    })
}

pub fn reveal(path: &Path) -> Result<(), String> {
    match target(path)? {
        Target::Folder(folder) => explore(VARIANT::from(folder)),
        Target::Select(file) => {
            let _sta = Apartment::start()?;
            let name: Vec<_> = std::ffi::OsStr::new(file)
                .encode_wide()
                .chain([0])
                .collect();
            let mut pidl = std::ptr::null_mut();
            // SAFETY: the absolute path is NUL-terminated. The Shell allocates a PIDL;
            // a zero child count selects that item in its parent, including .lnk files.
            unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut pidl, 0, None) }
                .map_err(|_| tr!("资源管理器无法识别此文件"))?;
            if pidl.is_null() {
                return Err(tr!("无法定位文件").into());
            }
            let result = unsafe { SHOpenFolderAndSelectItems(pidl, None, 0) };
            unsafe { CoTaskMemFree(Some(pidl.cast())) };
            result.map_err(|_| tr!("无法在资源管理器中选中文件").into())
        }
    }
}

pub fn is_admin() -> bool {
    static ADMIN: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        // SAFETY: no inputs. The process keeps its original access token for its lifetime.
        unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
    });
    *ADMIN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bin_query_is_per_drive_and_preserves_large_counts() {
        assert_eq!(
            drive_root(Path::new(r"d:\资料\项目")).unwrap(),
            [68, 58, 92, 0]
        );
        for p in ["", "C:", "X:foo", r"\\server\share", r"\\?\C:\foo", r"1:\"] {
            assert!(drive_root(Path::new(p)).is_err());
        }
        let mut data = SHQUERYRBINFO {
            i64Size: 1 << 42,
            i64NumItems: 1 << 33,
            ..Default::default()
        };
        assert_eq!(
            stats(data).unwrap(),
            BinStats {
                bytes: 1 << 42,
                count: 1 << 33
            }
        );
        data.i64Size = -1;
        assert!(stats(data).is_err());
        data.i64Size = 0;
        data.i64NumItems = -1;
        assert!(stats(data).is_err());
    }

    #[test]
    fn reveal_only_selects_files_and_never_follows_a_link() {
        let dir = std::env::temp_dir().join(format!("定位 测试,{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(target(&dir).unwrap(), Target::Folder(dir.to_str().unwrap()));
        for name in ["测试, 文件.lnk", "not-a-program.exe", "archive.zip"] {
            let file = dir.join(name);
            fs::write(&file, []).unwrap();
            assert_eq!(
                target(&file).unwrap(),
                Target::Select(file.to_str().unwrap())
            );
            fs::remove_file(&file).unwrap();
            assert!(target(&file).is_err());
        }
        assert!(target(&dir.join("..")).is_err());
        let alias = dir.join("alias");
        if std::os::windows::fs::symlink_dir(&dir, &alias).is_ok() {
            assert!(target(&alias).is_err());
            fs::remove_dir(alias).unwrap();
        }
        fs::remove_dir(&dir).unwrap();
    }
}
