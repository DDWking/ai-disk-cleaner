use crate::preferences;
use std::{env, ffi::OsString, os::windows::ffi::OsStrExt, ptr::null_mut};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

fn without_flags(args: impl Iterator<Item = OsString>) -> impl Iterator<Item = OsString> {
    args.filter(|s| !s.eq_ignore_ascii_case("--no-elevate"))
}

pub(super) fn paths() -> impl Iterator<Item = OsString> {
    without_flags(env::args_os().skip(1))
}

fn try_start(
    has_args: bool,
    admin: bool,
    enabled: impl FnOnce() -> bool,
    request: impl FnOnce() -> bool,
) -> bool {
    // Only the normal, no-argument whole-disk launch can request elevation.
    // The child gets a marker even if Windows grants it an ordinary token.
    !has_args && !admin && enabled() && request()
}

pub(super) fn relaunch() -> bool {
    try_start(
        env::args_os().nth(1).is_some(),
        dashao_huo::shell::is_admin(),
        preferences::request_admin,
        || {
            let Ok(exe) = env::current_exe() else {
                return false;
            };
            let Some(parent) = exe.parent() else {
                return false;
            };
            let file: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
            let cwd: Vec<_> = parent.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: all strings are terminated and live through this call. Only
            // the current executable and a fixed argument reach the Shell.
            let result = unsafe {
                ShellExecuteW(
                    null_mut(),
                    windows_sys::w!("runas"),
                    file.as_ptr(),
                    windows_sys::w!("--no-elevate"),
                    cwd.as_ptr(),
                    SW_SHOWNORMAL,
                )
            };
            result as isize > 32
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn only_a_successful_first_request_replaces_the_ordinary_process() {
        for (args, admin, enabled) in [
            (true, false, true),
            (false, true, true),
            (false, false, false),
        ] {
            assert!(!try_start(
                args,
                admin,
                || enabled,
                || panic!("unexpected prompt")
            ));
        }
        assert!(!try_start(false, false, || true, || false));
        assert!(try_start(false, false, || true, || true));
        let flags = ["--NO-ELEVATE", r"D:\素材", r"E:\第二个 目录"];
        let filtered: Vec<_> = without_flags(flags.into_iter().map(OsString::from)).collect();
        assert_eq!(filtered, &flags[1..]);
        assert_eq!(
            without_flags(std::iter::once(OsString::from("--no-elevate"))).count(),
            0
        );
    }
}
