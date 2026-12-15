//! Windows Shell recycle operation. Call on an STA-capable worker, once per
//! explicitly confirmed, freshly preflighted item. Never retry with a delete API.
use crate::tr;
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{E_ABORT, E_ACCESSDENIED, S_OK},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize,
            },
            SystemInformation::GetVersion,
        },
        UI::Shell::{
            COPYENGINE_E_USER_CANCELLED, COPYENGINE_S_DONT_PROCESS_CHILDREN,
            FOF_NO_CONNECTED_ELEMENTS, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_WANTNUKEWARNING,
            FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{HRESULT, Interface, PCWSTR, Ref, Result as WinResult, implement},
};
use windows_sys::Win32::{
    Storage::FileSystem::GetDriveTypeW,
    UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW},
};

const CANCELLED: HRESULT = HRESULT(0x800704C7_u32 as i32);
fn stopped() -> &'static str {
    tr!("已取消移入回收站")
}
fn unconfirmed() -> &'static str {
    tr!("系统未确认项目已进入回收站，请核对原位置和回收站")
}

fn local_root(path: &Path) -> Result<[u16; 4], String> {
    let text = path.to_str().ok_or(tr!("路径无法识别"))?;
    let [drive, b':', b'\\', ..] = text.as_bytes() else {
        return Err(tr!("仅支持本地磁盘绝对路径").into());
    };
    if !drive.is_ascii_alphabetic()
        || text[3..].split('\\').any(|s| {
            s.is_empty()
                || s.ends_with([' ', '.'])
                || s.contains([':', '/', '\0', '*', '?'])
                || s.eq_ignore_ascii_case("$Recycle.Bin")
        })
    {
        return Err(tr!("路径无效或受保护").into());
    }
    Ok([*drive as u16, b':' as u16, b'\\' as u16, 0])
}

pub fn check_bin(path: &Path) -> Result<(), String> {
    let root = local_root(path)?;
    // GetVersion can cap the reported version at Windows 8, which is the
    // exact minimum for FOFX_RECYCLEONDELETE.
    let [major, minor, ..] = unsafe { GetVersion() }.to_le_bytes();
    if (major, minor) < (6, 2) {
        return Err(tr!("当前系统不支持强制移入回收站").into());
    }
    // SAFETY: the root is NUL-terminated; SHQUERYRBINFO uses the platform ABI.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        return Err(tr!("只支持本机固定磁盘的回收站").into());
    }
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    let hr = unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
    if hr != 0 {
        return Err(tr!("此磁盘的回收站不可用（0x{}）", format!("{hr:08X}")));
    }
    Ok(())
}

fn target_matches(item: Ref<IShellItem>, path: &Path) -> bool {
    let Some(item) = item.as_ref() else {
        return false;
    };
    // SAFETY: GetDisplayName returns an owned CoTaskMem string. Compare the
    // original filename, not a localized display name or a shell shortcut.
    let Ok(name) = (unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }) else {
        return false;
    };
    if name.is_null() {
        return false;
    }
    let matches = unsafe { name.as_wide() }
        .iter()
        .copied()
        .eq(path.as_os_str().encode_wide());
    unsafe { CoTaskMemFree(Some(name.0.cast())) };
    matches
        && path
            .ancestors()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .all(|p| fs::symlink_metadata(p).is_ok_and(|m| !crate::scan::is_link(&m)))
}

#[derive(Default)]
struct Outcome {
    accepted: AtomicBool,
    recycled: AtomicBool,
    rejection: OnceLock<&'static str>,
    failure: OnceLock<HRESULT>,
}

impl Outcome {
    fn reject(&self, why: &'static str) -> WinResult<()> {
        let _ = self.rejection.set(why);
        Err(E_ACCESSDENIED.into())
    }

    fn before(&self, flags: u32, matches: bool) -> WinResult<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            return self.reject(tr!("系统未启用回收，已阻止永久删除"));
        }
        if !matches || self.accepted.swap(true, Ordering::Relaxed) {
            return self.reject(tr!("系统处理的项目与已确认路径不一致，已停止"));
        }
        Ok(())
    }

    fn record(&self, hr: HRESULT) {
        if !matches!(hr, S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN) {
            let _ = self.failure.set(hr);
        }
    }

    fn after(&self, hr: HRESULT, has_recycled_item: bool) {
        self.record(hr);
        // Moving an entire directory to the bin can complete in one operation.
        self.recycled.store(
            matches!(hr, S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN) && has_recycled_item,
            Ordering::Relaxed,
        );
    }

    fn finish(&self, stop: &AtomicBool, aborted: bool) -> Result<(), String> {
        if let Some(reason) = self.rejection.get() {
            return Err((*reason).into());
        }
        if let Some(&hr) = self.failure.get() {
            if matches!(hr, CANCELLED | COPYENGINE_E_USER_CANCELLED | E_ABORT) {
                stop.store(true, Ordering::Relaxed);
                return Err(stopped().into());
            }
            return Err(tr!("系统回收失败（0x{}）", format!("{:08X}", hr.0)));
        }
        if aborted {
            stop.store(true, Ordering::Relaxed);
            return Err(stopped().into());
        }
        if !self.accepted.load(Ordering::Relaxed) || !self.recycled.load(Ordering::Relaxed) {
            return Err(unconfirmed().into());
        }
        Ok(())
    }
}

#[implement(IFileOperationProgressSink)]
struct Sink {
    path: PathBuf,
    outcome: Arc<Outcome>,
    stop: Arc<AtomicBool>,
    report: Box<dyn Fn(u32, u32) + Send + Sync>,
}

impl Sink {
    fn check(&self) -> WinResult<()> {
        if self.stop.load(Ordering::Relaxed) && !self.outcome.recycled.load(Ordering::Relaxed) {
            self.outcome.record(CANCELLED);
            return Err(CANCELLED.into());
        }
        Ok(())
    }
}

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> WinResult<()> {
        self.check()
    }
    fn FinishOperations(&self, hr: HRESULT) -> WinResult<()> {
        self.outcome.record(hr);
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> WinResult<()> {
        self.check()?;
        self.outcome
            .before(flags, target_matches(item, &self.path))?;
        self.check()
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        hr: HRESULT,
        recycled: Ref<IShellItem>,
    ) -> WinResult<()> {
        // A successful DeleteItem call only queues the operation. Only this
        // callback can attest that the newly created Recycle Bin item exists.
        self.outcome.after(hr, !recycled.is_null());
        Ok(())
    }
    fn UpdateProgress(&self, total: u32, done: u32) -> WinResult<()> {
        self.check()?;
        if catch_unwind(AssertUnwindSafe(|| (self.report)(total, done))).is_err() {
            return self.outcome.reject(tr!("进度回调异常，已停止"));
        }
        self.check()
    }
    fn ResetTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> WinResult<()> {
        self.check()
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> WinResult<()> {
        Err(E_ACCESSDENIED.into())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> WinResult<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> WinResult<()> {
        Err(E_ACCESSDENIED.into())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> WinResult<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> WinResult<()> {
        Err(E_ACCESSDENIED.into())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> WinResult<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> WinResult<()> {
        Err(E_ACCESSDENIED.into())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> WinResult<()> {
        Ok(())
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: the matching CoInitializeEx succeeded on this worker thread.
        unsafe { CoUninitialize() };
    }
}

/// Recycle a single preflighted item on a dedicated worker. Progress units
/// are Shell work units (total, completed), not file counts or bytes.
pub fn one(
    path: &Path,
    stop: Arc<AtomicBool>,
    progress: impl Fn(u32, u32) + Send + Sync + 'static,
) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        return Err(stopped().into());
    }
    let error = |e: windows::core::Error| tr!("无法启动系统回收操作：{}", e);
    // SAFETY: no interface or apartment crosses the thread boundary. Every
    // successful initializer (including S_FALSE) gets one CoUninitialize.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(error)?;
    let _apartment = Apartment;
    check_bin(path)?;
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let outcome = Arc::new(Outcome::default());
    let sink: IFileOperationProgressSink = Sink {
        path: path.to_owned(),
        stop: stop.clone(),
        report: Box::new(progress),
        outcome: outcome.clone(),
    }
    .into();
    // SAFETY: the path is a validated NUL-terminated buffer; all interfaces
    // and the event sink stay alive through PerformOperations and Unadvise.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).map_err(error)?;
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(error)?;
        let flags = FOFX_RECYCLEONDELETE
            | FOF_WANTNUKEWARNING
            | FOF_NO_CONNECTED_ELEMENTS
            | FOFX_EARLYFAILURE
            | FOF_NOERRORUI
            | FOF_NOCONFIRMATION;
        op.SetOperationFlags(flags).map_err(error)?;
        let cookie = op.Advise(&sink).map_err(error)?;
        let result = (|| {
            op.DeleteItem(&item, None).map_err(error)?;
            if stop.load(Ordering::Relaxed) {
                return Err(stopped().into());
            }
            // Keep the original HRESULT: positive Shell statuses such as
            // COPYENGINE_S_USER_IGNORED are not confirmation of recycling.
            let hr = (op.vtable().PerformOperations)(op.as_raw());
            outcome.record(hr);
            let aborted = op
                .GetAnyOperationsAborted()
                .map_err(|_| unconfirmed())?
                .as_bool();
            outcome.finish(&stop, aborted)
        })();
        let _ = op.Unadvise(cookie);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RECYCLING: u32 = TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32;

    #[test]
    fn only_regular_absolute_local_paths() {
        for bad in [
            r"C:\",
            r"C:foo",
            r"C:\..\file",
            r"\\host\share\file",
            r"\\?\C:\foo",
            r"C:\file:stream",
            r"C:\A.\item",
            r"C:\$Recycle.Bin\a",
            "C:\\foo\0bar",
        ] {
            assert!(local_root(Path::new(bad)).is_err(), "{bad}");
        }
        assert!(local_root(Path::new(r"D:\目录\文件")).is_ok());
    }

    #[test]
    fn veto_permanent_delete_wrong_path_and_second_item() {
        let stop = AtomicBool::new(false);
        for (flags, expected) in [(0, true), (RECYCLING, false)] {
            let op = Outcome::default();
            assert!(op.before(flags, expected).is_err());
            assert!(op.finish(&stop, false).is_err());
        }
        let op = Outcome::default();
        op.before(RECYCLING, true).unwrap();
        assert!(op.before(RECYCLING, true).is_err());
    }

    #[test]
    fn success_requires_shell_confirmation_and_no_failure_or_abort() {
        let stop = AtomicBool::new(false);
        let op = Outcome::default();
        op.before(RECYCLING, true).unwrap();
        assert!(op.finish(&stop, false).is_err());
        op.after(S_OK, false);
        assert!(op.finish(&stop, false).is_err());
        op.after(S_OK, true);
        assert!(op.finish(&stop, false).is_ok());
        assert!(op.finish(&stop, true).is_err());
        assert!(stop.load(Ordering::Relaxed));
        for hr in [HRESULT(1), E_ACCESSDENIED, COPYENGINE_E_USER_CANCELLED] {
            let stop = AtomicBool::new(false);
            let op = Outcome::default();
            op.before(RECYCLING, true).unwrap();
            op.after(hr, true);
            assert!(op.finish(&stop, false).is_err());
            assert_eq!(
                stop.load(Ordering::Relaxed),
                hr == COPYENGINE_E_USER_CANCELLED
            );
        }
    }

    #[test]
    fn a_whole_folder_move_still_requires_the_bin_item() {
        let op = Outcome::default();
        let stop = AtomicBool::new(false);
        op.before(RECYCLING, true).unwrap();
        op.after(COPYENGINE_S_DONT_PROCESS_CHILDREN, false);
        assert!(op.finish(&stop, false).is_err());
        op.after(COPYENGINE_S_DONT_PROCESS_CHILDREN, true);
        assert!(op.finish(&stop, false).is_ok());
    }

    #[test]
    fn callback_cancellation_propagates_without_shell_io() {
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let sink: IFileOperationProgressSink = Sink {
            path: PathBuf::new(),
            stop: stop.clone(),
            report: Box::new(move |total, done| {
                if (total, done) == (150, 65) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }),
            outcome: Arc::new(Outcome::default()),
        }
        .into();
        // SAFETY: direct calls to our in-memory sink. No file operations.
        unsafe {
            sink.UpdateProgress(150, 20).unwrap();
            assert_eq!(sink.UpdateProgress(150, 65).unwrap_err().code(), CANCELLED);
        }
        assert!(stop.load(Ordering::Relaxed));
        assert_eq!(
            one(Path::new(""), stop, |_, _| {}).unwrap_err(),
            tr!("已取消移入回收站")
        );
    }
}
