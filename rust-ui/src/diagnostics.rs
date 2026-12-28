//! Diagnostics never accept provider messages, panic payloads or scanned paths.
use crate::{Browser, Context, Status, scan, tr};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{OnceLock, mpsc},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

const MAX_BYTES: u64 = 256 * 1024;
const VERSION: &str = env!("CARGO_PKG_VERSION");
#[derive(Debug)]
pub(crate) enum Fault {
    Scan,
    Cache,
    Recycle,
    Recognition,
    Export,
}
static QUEUE: OnceLock<mpsc::SyncSender<Fault>> = OnceLock::new();
fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
fn folder() -> io::Result<PathBuf> {
    let dir = scan::local_log_root()
        .ok_or(io::ErrorKind::InvalidInput)?
        .join("diagnostics");
    match fs::create_dir(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let m = fs::symlink_metadata(&dir)?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(dir)
}
fn append(dir: &Path, line: &str) -> io::Result<()> {
    let log = dir.join("events.log");
    if let Ok(meta) = fs::symlink_metadata(&log) {
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if meta.len().saturating_add(line.len() as u64 + 1) > MAX_BYTES {
            fs::rename(&log, dir.join("events.previous.log"))?;
        }
    }
    let mut out = OpenOptions::new()
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .create(true)
        .append(true)
        .open(log)?;
    out.write_all(format!("{line}\n").as_bytes())
}
fn crash_line(file: &str, line: u32, column: u32) -> String {
    let name = file
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| {
            s.len() <= 80
                && s.ends_with(".rs")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        })
        .unwrap_or("unknown");
    format!("{} v{VERSION} Panic {name}:{line}:{column}", now())
}
pub(crate) fn install() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(dir) = folder() {
            let line = info.location().map_or_else(
                || crash_line("", 0, 0),
                |l| crash_line(l.file(), l.line(), l.column()),
            );
            let _ = append(&dir, &line);
        }
        default(info);
    }));
    let (tx, rx) = mpsc::sync_channel::<Fault>(32);
    if std::thread::Builder::new()
        .name("diagnostics".into())
        .spawn(move || {
            for fault in rx {
                if let Ok(dir) = folder() {
                    let _ = append(&dir, &format!("{} v{VERSION} {fault:?}", now()));
                }
            }
        })
        .is_ok()
    {
        let _ = QUEUE.set(tx);
    }
}
pub(crate) fn record(fault: Fault) {
    if let Some(tx) = QUEUE.get() {
        let _ = tx.try_send(fault);
    }
}
fn save(dir: &Path, report: &serde_json::Value) -> io::Result<PathBuf> {
    let path = dir.join(format!("DashaoHuo-{}-{}.json", now(), std::process::id()));
    let bytes = serde_json::to_vec_pretty(report)?;
    let mut file = File::create_new(&path)?;
    if let Err(error) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}
fn perform(report: Option<serde_json::Value>) -> &'static str {
    let Ok(dir) = folder() else {
        return tr!("无法打开诊断目录");
    };
    if let Some(data) = report {
        let Ok(path) = save(&dir, &data) else {
            record(Fault::Export);
            return tr!("导出失败，请检查目录权限和剩余空间");
        };
        if dashao_huo::shell::reveal(&path).is_ok() {
            tr!("已导出扫描诊断")
        } else {
            tr!("已保存，请在关于页打开诊断目录")
        }
    } else if dashao_huo::shell::reveal(&dir).is_err() {
        tr!("无法打开诊断目录")
    } else {
        tr!("已打开诊断目录")
    }
}
impl Browser {
    pub(crate) fn diagnostics(&mut self, export: bool, cx: &mut Context<Self>) {
        let report=export.then(||{
            let page=&self.page;
            serde_json::json!({
                "app_version":VERSION,"platform":std::env::consts::OS,"arch":std::env::consts::ARCH,
                "admin":self.prefs.admin,"sample":page.sample(),"complete":page.status==Status::Ready,"failed":matches!(page.status,Status::Error(_)),
                "scan":scan::scan_report(None,&page.stats,(page.visited,page.skipped)),
                "growth_count":page.growth().len(),"direct":page.direct_count(),"results":page.entries.len(),
                "session_input_tokens":self.ai.usage.0,"session_output_tokens":self.ai.usage.1
            })
        });
        let task = cx
            .background_executor()
            .spawn(async move { perform(report) });
        cx.spawn(async move |this, cx| {
            let message = task.await;
            let _ = this.update(cx, |this, cx| this.notify_briefly(message.into(), cx));
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn local_records_strip_build_paths_and_rotate() {
        let line = crash_line(r"x:\sensitive\build\scan.rs", 17, 3);
        assert!(line.ends_with("Panic scan.rs:17:3") && !line.contains("sensitive"));
        assert!(crash_line("bad\nlog.rs", 0, 0).ends_with("unknown:0:0"));
        let dir = std::env::temp_dir().join(format!("dsh-log-{}-{}", std::process::id(), now()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("events.log");
        File::create_new(&path).unwrap().set_len(MAX_BYTES).unwrap();
        append(&dir, &line).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), line);
        assert_eq!(
            fs::metadata(dir.join("events.previous.log")).unwrap().len(),
            MAX_BYTES
        );
        let data = serde_json::json!({"scan":scan::scan_report(None,&scan::Stats{fallback:Some("sensitive"),..Default::default()},(12,3))});
        let file = save(&dir, &data).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("sensitive"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap()["scan"]["skipped"],
            3
        );
        for p in [path, dir.join("events.previous.log"), file] {
            fs::remove_file(p).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
}
