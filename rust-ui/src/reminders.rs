//! Advisory only. Slow shell calls never hold the preflight worker or enable a button.
use super::{Browser, Context, Panel, cleanup::Phase};
use dashao_huo::{discover::ShortcutReader, i18n::is_en, model::Entry, tr};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_MORE_DATA},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
    },
    System::{
        ProcessStatus::K32EnumProcesses,
        RestartManager::{
            CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
            RmStartSession,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::Shell::{
        CSIDL_COMMON_DESKTOPDIRECTORY, CSIDL_DESKTOPDIRECTORY, CSIDL_FLAG_DONT_VERIFY,
        SHGetFolderPathW,
    },
};

const BUDGET: Duration = Duration::from_millis(400);
const MAX_FILES: usize = 128;
const SKIP: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

struct Slot<'a>(&'a AtomicUsize);
impl<'a> Slot<'a> {
    fn reserve(count: &'a AtomicUsize) -> Option<Self> {
        count
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < 2).then_some(n + 1)
            })
            .ok()?;
        Some(Self(count))
    }
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Budget {
    end: Instant,
    stop: AtomicBool,
}
impl Budget {
    fn expired(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || Instant::now() >= self.end
    }
}

impl Browser {
    pub(super) fn start_reminders(&self, cx: &mut Context<Self>) {
        static ACTIVE: AtomicUsize = AtomicUsize::new(0);
        let Some(slot) = Slot::reserve(&ACTIVE) else {
            return;
        };
        let items = self.cleanup.items.clone();
        let budget = Arc::new(Budget {
            end: Instant::now() + BUDGET,
            stop: AtomicBool::new(false),
        });
        let worker = budget.clone();
        let inputs = items.clone();
        let (tx, rx) = mpsc::channel();
        // Keep the slot until the OS call returns, even when its UI deadline has passed.
        if std::thread::Builder::new()
            .name("cleanup-reminders".into())
            .spawn(move || {
                let _slot = slot;
                inspect(&inputs, &worker, tx);
            })
            .is_err()
        {
            return;
        }
        // Stages stop themselves at the 400 ms budget, then the worker sends the
        // partial findings it collected (running processes and desktop links can
        // take longer than the budget on large desktops). Keep draining briefly
        // past the deadline so those results still reach the preview, with a
        // bounded wait in case an OS call hangs.
        let deadline = Instant::now() + BUDGET + Duration::from_millis(800);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        let state = &mut this.cleanup;
                        if !Arc::ptr_eq(&state.items, &items)
                            || state.stopped()
                            || !matches!(state.phase, Phase::Checking | Phase::Ready)
                            || !this.panel_target
                            || this.panel != Some(Panel::Preview)
                        {
                            return false;
                        }
                        loop {
                            match rx.try_recv() {
                                Ok(line) => {
                                    state.reminders.push(line);
                                    cx.notify();
                                }
                                Err(mpsc::TryRecvError::Empty) => {
                                    return Instant::now() < deadline;
                                }
                                Err(mpsc::TryRecvError::Disconnected) => return false,
                            }
                        }
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
            budget.stop.store(true, Ordering::Relaxed);
        })
        .detach();
    }
}

#[derive(Default)]
struct Names(BTreeMap<String, String>);
impl Names {
    fn add(&mut self, name: &str) {
        let clean: String = name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        if !clean.is_empty() {
            self.0.entry(clean.to_lowercase()).or_insert(clean);
        }
    }
    fn line(self, title: &str) -> Option<String> {
        (!self.0.is_empty()).then(|| {
            let names = self.0.into_values().take(4).collect::<Vec<_>>();
            if is_en() {
                format!("{title}: {}", names.join(", "))
            } else {
                format!("{title}：{}", names.join("、"))
            }
        })
    }
}

fn inspect(items: &[Entry], budget: &Budget, tx: mpsc::Sender<String>) {
    let mut targets = HashSet::new();
    let mut roots = Vec::new();
    for item in items.iter().take(1024) {
        if budget.expired() {
            return;
        }
        if let Some(text) = item.path.to_str()
            && local(&item.path)
            && targets.insert(text.to_lowercase())
        {
            roots.push(item.path.clone());
        }
    }
    if roots.is_empty() {
        return;
    }
    // Send whatever a stage collected, even past the budget: the UI keeps
    // draining for a short grace period so partial results are not lost.
    let publish = |line: Option<String>| {
        if let Some(line) = line {
            let _ = tx.send(line);
        }
    };
    // Publish each type separately so a slow stage cannot hide earlier findings.
    // Locks go first (matching the WPF order): they are the most actionable.
    // Running processes and desktop links are more expensive on machines with
    // many processes or shortcuts, so they run side by side within the same
    // budget and are still published in the WPF order (locks, running, shortcuts).
    let files = candidates(roots, budget);
    if !files.is_empty() && !budget.expired() {
        publish(locks(&files, budget).line(tr!("文件正被占用，建议先关闭")));
    }
    let (running_names, shortcuts_names) = std::thread::scope(|scope| {
        let running_names = scope.spawn(|| running(&targets, budget));
        let shortcuts_names = scope.spawn(|| shortcuts(&targets, budget));
        (
            running_names.join().unwrap_or_default(),
            shortcuts_names.join().unwrap_or_default(),
        )
    });
    publish(running_names.line(tr!("所选目录内有程序正在运行")));
    publish(shortcuts_names.line(tr!("以下桌面快捷方式可能失效")));
}

fn matches_target(targets: &HashSet<String>, path: &Path) -> bool {
    let Some(name) = path.to_str() else {
        return false;
    };
    let folded = name.to_lowercase();
    Path::new(&folded)
        .ancestors()
        .any(|part| part.to_str().is_some_and(|s| targets.contains(s)))
}

fn local(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    let [letter, b':', b'\\', _, ..] = raw.as_bytes() else {
        return false;
    };
    if !letter.is_ascii_alphabetic()
        || raw[3..]
            .split('\\')
            .any(|s| s.is_empty() || s.ends_with(['.', ' ']) || s.contains(['/', ':', '\0']))
    {
        return false;
    }
    let root = [*letter as u16, 58, 92, 0];
    // SAFETY: a NUL-terminated drive root, before any metadata query.
    unsafe { GetDriveTypeW(root.as_ptr()) == 3 }
}

fn metadata(path: &Path, budget: &Budget) -> Option<fs::Metadata> {
    // Check ancestors from the root down, including redirected Desktop folders.
    let ancestors = path.ancestors().take(129).collect::<Vec<_>>();
    if ancestors.len() > 128 {
        return None;
    }
    let mut result = None;
    for part in ancestors.into_iter().rev() {
        if budget.expired() {
            return None;
        }
        let meta = fs::symlink_metadata(part).ok()?;
        if meta.file_attributes() & SKIP != 0 || (part != path && !meta.is_dir()) {
            return None;
        }
        result = Some(meta);
    }
    result
}

fn candidates(paths: Vec<PathBuf>, budget: &Budget) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut queue = VecDeque::new();
    for path in paths {
        if files.len() >= MAX_FILES || budget.expired() {
            break;
        }
        if let Some(m) = metadata(&path, budget) {
            if m.is_file() {
                files.push(path);
            } else if m.is_dir() && queue.len() < 2 * MAX_FILES {
                queue.push_back(path);
            }
        }
    }
    let mut remaining = 4096;
    while let Some(dir) = queue.pop_front() {
        if files.len() >= MAX_FILES || remaining == 0 || budget.expired() {
            break;
        }
        if !metadata(&dir, budget).is_some_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(remaining) {
            remaining -= 1;
            if files.len() >= MAX_FILES || budget.expired() {
                break;
            }
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(m) = entry.metadata() else {
                continue;
            };
            if m.file_attributes() & SKIP != 0 {
                continue;
            }
            if m.is_file() {
                files.push(entry.path());
            } else if m.is_dir() && queue.len() < 2 * MAX_FILES {
                queue.push_back(entry.path());
            }
        }
    }
    files
}

fn running(targets: &HashSet<String>, budget: &Budget) -> Names {
    let mut names = Names::default();
    let mut ids = [0u32; 4096];
    let mut bytes = 0;
    // SAFETY: buffer size is the byte count, not the number of process IDs.
    if unsafe {
        K32EnumProcesses(
            ids.as_mut_ptr(),
            std::mem::size_of_val(&ids) as u32,
            &mut bytes,
        )
    } == 0
    {
        return names;
    }
    let mut path = [0u16; 1024];
    for pid in ids.into_iter().take(bytes as usize / 4) {
        if budget.expired() {
            break;
        }
        // SAFETY: request only the executable path. Each successful open is closed before any early return.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            continue;
        }
        let mut len = path.len() as u32;
        let ok = unsafe {
            let result = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
            CloseHandle(process);
            result
        };
        if ok != 0
            && let Ok(value) = String::from_utf16(&path[..len as usize])
        {
            let exe = Path::new(&value);
            if matches_target(targets, exe)
                && let Some(name) = exe.file_name().and_then(|s| s.to_str())
            {
                names.add(name);
            }
        }
    }
    names
}

fn shortcuts(targets: &HashSet<String>, budget: &Budget) -> Names {
    let mut names = Names::default();
    let mut reader = ShortcutReader::default();
    for id in [CSIDL_DESKTOPDIRECTORY, CSIDL_COMMON_DESKTOPDIRECTORY] {
        if budget.expired() {
            break;
        }
        let mut raw = [0u16; 260];
        // SAFETY: MAX_PATH output. Do not create or verify a redirected network desktop.
        if unsafe {
            SHGetFolderPathW(
                null_mut(),
                (id | CSIDL_FLAG_DONT_VERIFY) as i32,
                null_mut(),
                0,
                raw.as_mut_ptr(),
            )
        } != 0
        {
            continue;
        }
        let Some(end) = raw.iter().position(|&w| w == 0) else {
            continue;
        };
        let Ok(value) = String::from_utf16(&raw[..end]) else {
            continue;
        };
        let desktop = Path::new(&value);
        if !local(desktop) || !metadata(desktop, budget).is_some_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(desktop) else {
            continue;
        };
        for entry in entries.take(512).flatten() {
            if budget.expired() {
                break;
            }
            let path = entry.path();
            if let Some(target) = reader.stored_target(&path, &budget.stop)
                && matches_target(targets, &target)
                && let Some(name) = path.file_stem().and_then(|s| s.to_str())
            {
                names.add(name);
            }
        }
    }
    names
}

struct Session(u32);
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: constructed only after a successful session open.
        unsafe { RmEndSession(self.0) };
    }
}

fn locks(files: &[PathBuf], budget: &Budget) -> Names {
    let mut names = Names::default();
    let mut handle = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the session key buffer includes the trailing NUL.
    if unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) } != 0 {
        return names;
    }
    let session = Session(handle);
    for chunk in files.chunks(64) {
        if budget.expired() {
            return names;
        }
        let paths: Vec<Vec<u16>> = chunk
            .iter()
            .map(|path| path.as_os_str().encode_wide().chain([0]).collect())
            .collect();
        let pointers: Vec<_> = paths.iter().map(|s| s.as_ptr()).collect();
        // SAFETY: pointers refer to live, terminated strings. No apps or services are registered.
        unsafe {
            RmRegisterResources(
                session.0,
                pointers.len() as u32,
                pointers.as_ptr(),
                0,
                null(),
                0,
                null(),
            )
        };
    }
    let mut rows: Vec<RM_PROCESS_INFO> = Vec::new();
    for _ in 0..3 {
        if budget.expired() {
            break;
        }
        let mut count = rows.len() as u32;
        let (mut needed, mut reasons) = (0, 0);
        let buffer = if rows.is_empty() {
            null_mut()
        } else {
            rows.as_mut_ptr()
        };
        // SAFETY: the first call requests the required count. Retries use precisely that many rows.
        let status = unsafe { RmGetList(session.0, &mut needed, &mut count, buffer, &mut reasons) };
        if status == ERROR_MORE_DATA && (1..=1024).contains(&needed) {
            rows.resize(needed as usize, RM_PROCESS_INFO::default());
            continue;
        }
        if status == 0 {
            for info in rows.iter().take(count as usize) {
                let raw = &info.strAppName;
                let len = raw.iter().position(|&w| w == 0).unwrap_or(raw.len());
                let title = String::from_utf16_lossy(&raw[..len]);
                names.add(if title.trim().is_empty() {
                    tr!("占用进程")
                } else {
                    &title
                });
            }
        }
        break;
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn reminders_match_descendants_but_not_neighbors_and_collapse_case() {
        let targets = HashSet::from([r"c:\apps\工具".to_string()]);
        assert!(matches_target(
            &targets,
            Path::new(r"C:\Apps\工具\bin\worker.exe")
        ));
        assert!(matches_target(&targets, Path::new(r"C:\Apps\工具")));
        assert!(!matches_target(
            &targets,
            Path::new(r"C:\Apps\工具2\worker.exe")
        ));
        assert!(!local(Path::new(r"\\server\share\file.lnk")));
        assert!(!local(Path::new(r"C:\Apps\..\unrelated")));
        let mut names = Names::default();
        for name in ["A", "a", "Z", "B", "C", "D"] {
            names.add(name);
        }
        assert_eq!(names.line("占用").unwrap(), "占用：A、B、C、D");
    }

    #[core::prelude::v1::test]
    fn stalled_probes_keep_their_slot_until_the_os_returns() {
        let count = AtomicUsize::new(0);
        let first = Slot::reserve(&count).unwrap();
        let _second = Slot::reserve(&count).unwrap();
        assert!(Slot::reserve(&count).is_none());
        drop(first);
        assert!(Slot::reserve(&count).is_some());
    }

    #[core::prelude::v1::test]
    fn candidate_walk_stops_at_budget_and_file_limit() {
        let root = std::env::temp_dir().join(format!("reminder-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for i in 0..MAX_FILES + 1 {
            fs::write(root.join(i.to_string()), []).unwrap();
        }
        let budget = Budget {
            end: Instant::now() + Duration::from_secs(5),
            stop: AtomicBool::new(false),
        };
        let found = candidates(vec![root.clone()], &budget);
        budget.stop.store(true, Ordering::Relaxed);
        let cancelled = candidates(vec![root.clone()], &budget);
        for i in 0..MAX_FILES + 1 {
            fs::remove_file(root.join(i.to_string())).unwrap();
        }
        fs::remove_dir(root).unwrap();
        assert_eq!(found.len(), MAX_FILES);
        assert!(cancelled.is_empty());
    }
}
