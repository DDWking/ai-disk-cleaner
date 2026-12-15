//! WPF-compatible keep-list.json. Reading never creates a configuration directory.
use crate::tr;
use chrono::{DateTime, Local, SecondsFormat};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Default)]
pub struct KeepList(Arc<Snapshot>);

#[derive(Default)]
struct Snapshot {
    file: PathBuf,
    rows: Vec<Value>,
    paths: Vec<PathBuf>,
    exact: HashSet<String>,
    parents: HashSet<String>,
    // Lowercase lookup key -> the row's original `Path` spelling.
    raw: HashMap<String, PathBuf>,
}

fn normalize(path: &str) -> String {
    let raw = path.trim().trim_end_matches(['/', '\\']).replace('/', "\\");
    if let Some(body) = raw.strip_prefix(r"\\?\") {
        if body
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"UNC\"))
        {
            return format!(r"\\{}", &body[4..]);
        }
        return body.to_owned();
    }
    raw
}

fn entry_path(row: &Value) -> Option<String> {
    row.get("Path")?.as_str().map(normalize)
}

fn valid(path: &str) -> bool {
    let bytes = path.as_bytes();
    let local = matches!(bytes, [drive, b':', b'\\', _, ..] if drive.is_ascii_alphabetic());
    let network = path
        .strip_prefix(r"\\")
        .is_some_and(|tail| tail.split('\\').count() >= 3);
    (local || network) && !path.contains('\0') && !path.split('\\').any(|s| matches!(s, "." | ".."))
}

// A crashed writer can leave its temp behind; WPF writes and renames the
// same file in milliseconds, so anything older than this is an orphan.
fn temp_stale(temp: &Path) -> bool {
    fs::metadata(temp)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.elapsed().ok())
        .is_some_and(|age| age >= Duration::from_secs(60))
}

fn read_rows(file: &Path) -> Result<Vec<Value>, String> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(tr!("无法读取白名单：{}", e)),
    };
    let invalid = tr!("白名单格式异常，原文件已保留");
    let rows: Vec<Value> =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| invalid)?;
    for row in &rows {
        if row.is_null() {
            continue;
        }
        if !row["Path"].is_string()
            || !(row["Note"].is_null() || row["Note"].is_string())
            || row.get("AddedAt").is_some_and(|v| {
                v.as_str()
                    .is_none_or(|s| DateTime::parse_from_rfc3339(s).is_err())
            })
        {
            return Err(invalid.into());
        }
    }
    Ok(rows)
}

const TEMP_FILE: &str = "keep-list.json.tmp";

fn temp_path(dir: &Path) -> PathBuf {
    dir.join(TEMP_FILE)
}

/// Claims the single temp name that WPF also uses. A writer with an unfinished
/// update keeps its file; WPF cannot truncate our temp. A stale temp (a writer
/// that crashed long ago) is moved aside atomically first.
fn claim_temp(dir: &Path) -> Result<fs::File, String> {
    let temp = temp_path(dir);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_DELETE);
    }
    match options.open(&temp) {
        Ok(output) => Ok(output),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && temp_stale(&temp) => {
            // Move the orphan aside atomically: if two writers both see the
            // same stale temp, only one rename can win and the other then
            // finds the freshly claimed temp instead of stealing it.
            let orphan = dir.join(format!("{TEMP_FILE}.orphan-{}", std::process::id()));
            let moved = fs::rename(&temp, &orphan).is_ok();
            let opened = options.open(&temp);
            if moved {
                let _ = fs::remove_file(&orphan);
            }
            opened.map_err(|e| match e.kind() {
                io::ErrorKind::AlreadyExists => {
                    tr!("白名单存在未完成的更改，请稍后重试").to_string()
                }
                _ => tr!("无法创建白名单临时文件：{}", e),
            })
        }
        Err(e) => Err(match e.kind() {
            io::ErrorKind::AlreadyExists => tr!("白名单存在未完成的更改，请稍后重试").to_string(),
            _ => tr!("无法创建白名单临时文件：{}", e),
        }),
    }
}

/// Writes `bytes` into the claimed temp file, flushes it to disk, closes the
/// handle and atomically renames it over `file`. A failed publish removes the
/// temp file, so no half-written update and no stale temp is left behind.
fn publish_temp(
    file: &Path,
    temp: &Path,
    mut output: fs::File,
    bytes: &[u8],
) -> Result<(), String> {
    let written = output
        .write_all(bytes)
        .and_then(|_| output.sync_all())
        .map_err(|e| tr!("无法保存白名单：{}", e));
    // Close the temp handle before publishing: while it is open with only
    // FILE_SHARE_DELETE, a reader that opens the renamed keep-list.json
    // gets a transient sharing violation.
    drop(output);
    let result =
        written.and_then(|()| fs::rename(temp, file).map_err(|e| tr!("无法保存白名单：{}", e)));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

impl KeepList {
    fn config_file() -> Result<PathBuf, String> {
        let dir = match env::var("DASHAOHUO_CONFIG_DIR") {
            Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir.trim()),
            Err(env::VarError::NotUnicode(_)) => return Err(tr!("配置目录路径无效").into()),
            _ => env::var_os("APPDATA")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .ok_or(tr!("找不到配置目录"))?
                .join("DashaoHuo"),
        };
        Ok(dir.join("keep-list.json"))
    }

    pub fn load() -> Result<Self, String> {
        Self::open(Self::config_file()?)
    }

    pub(crate) fn open(file: PathBuf) -> Result<Self, String> {
        let rows = read_rows(&file)?;
        Ok(Self::snapshot(file, rows))
    }

    fn snapshot(file: PathBuf, rows: Vec<Value>) -> Self {
        let mut entries = Snapshot {
            file,
            rows,
            ..Default::default()
        };
        let mut sorted = Vec::new();
        for row in &entries.rows {
            let Some(path) = entry_path(row).filter(|path| valid(path)) else {
                continue;
            };
            let key = path.to_lowercase();
            if !entries.exact.insert(key.clone()) {
                continue;
            }
            // Remember the row's original spelling so `covering` can hand the
            // UI something it can pass straight back to `changed` (case,
            // trailing slash and \\?\ prefix are all preserved).
            entries.raw.insert(
                key.clone(),
                PathBuf::from(row["Path"].as_str().unwrap_or(path.as_str())),
            );
            for (i, _) in key.rmatch_indices('\\') {
                if i <= 2 || !entries.parents.insert(key[..i].to_owned()) {
                    break;
                }
            }
            let time = row["AddedAt"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
            sorted.push((std::cmp::Reverse(time), key, PathBuf::from(path)));
        }
        sorted.sort_unstable();
        entries.paths = sorted.into_iter().map(|(_, _, path)| path).collect();
        Self(Arc::new(entries))
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.0.paths
    }

    pub fn contains(&self, path: &Path) -> bool {
        !self.0.exact.is_empty()
            && self
                .0
                .exact
                .contains(&normalize(&path.to_string_lossy()).to_lowercase())
    }

    pub fn covers(&self, path: &Path) -> bool {
        if self.0.exact.is_empty() {
            return false;
        }
        let key = normalize(&path.to_string_lossy()).to_lowercase();
        self.0.parents.contains(&key)
            || self.0.exact.contains(&key)
            || key
                .rmatch_indices('\\')
                .any(|(i, _)| self.0.exact.contains(&key[..i]))
    }

    /// Returns the stored entry that protects `path`: the path itself when it
    /// is whitelisted, otherwise its longest whitelisted ancestor. Matching
    /// follows the same normalization and directory boundaries as
    /// [`Self::covers`]: case, trailing/forward slashes and `\\?\` prefixes
    /// are equivalent, and `D:\keep` never covers `D:\keep2`. The returned
    /// path is the row's original `Path` string, ready to pass back to
    /// [`Self::changed`] with `add = false`.
    pub fn covering(&self, path: &Path) -> Option<PathBuf> {
        if self.0.exact.is_empty() {
            return None;
        }
        let key = normalize(&path.to_string_lossy()).to_lowercase();
        // Walk from the full path towards its shortest ancestors: the first
        // hit is the longest covering entry, and the path itself wins.
        if let Some(raw) = self.0.raw.get(&key) {
            return Some(raw.clone());
        }
        for (i, _) in key.rmatch_indices('\\') {
            // A drive root (`d:`) can never be a stored entry; stop before it
            // so a sibling like `D:\keep2` is not mistaken for `D:\keep`.
            if i <= 2 {
                break;
            }
            if let Some(raw) = self.0.raw.get(&key[..i]) {
                return Some(raw.clone());
            }
        }
        None
    }

    pub fn changed(&self, path: &Path, add: bool) -> Result<Self, String> {
        let path = normalize(path.to_str().ok_or(tr!("此路径无法保存到白名单"))?);
        if !valid(&path) {
            return Err(tr!("请选择磁盘根目录以外的有效路径").into());
        }
        let file = &self.0.file;
        let dir = file.parent().ok_or(tr!("白名单未加载，请重新读取"))?;
        fs::create_dir_all(dir).map_err(|e| tr!("无法创建配置目录：{}", e))?;
        // Claim the same temporary name that WPF uses. A writer with an
        // unfinished update keeps its file; WPF cannot truncate our temp.
        let temp = temp_path(dir);
        let output = claim_temp(dir)?;
        enum Outcome {
            Unchanged(Vec<Value>),
            Written(Vec<Value>, Vec<u8>),
        }
        let outcome = (|| -> Result<Outcome, String> {
            let mut rows = read_rows(file)?;
            let key = path.to_lowercase();
            let matches = |row: &Value| entry_path(row).is_some_and(|p| p.to_lowercase() == key);
            if rows.iter().any(matches) == add {
                return Ok(Outcome::Unchanged(rows));
            }
            // Preserve changes made to unrelated paths since this window
            // opened. Do not remove an entry another window has edited.
            if !add
                && !rows.iter().filter(|row| matches(row)).eq(self
                    .0
                    .rows
                    .iter()
                    .filter(|row| matches(row)))
            {
                return Err(tr!("这条白名单记录已修改，请刷新后重试").into());
            }
            if add {
                rows.push(json!({"Path": path, "Note": "", "AddedAt": Local::now().to_rfc3339_opts(SecondsFormat::Millis, false)}));
            } else {
                rows.retain(|row| !matches(row));
            }
            let bytes = serde_json::to_vec_pretty(&rows).map_err(|_| tr!("白名单序列化失败"))?;
            Ok(Outcome::Written(rows, bytes))
        })();
        match outcome {
            Ok(Outcome::Unchanged(rows)) => {
                // Nothing changed: release the temp name without touching the
                // published file.
                drop(output);
                let _ = fs::remove_file(&temp);
                Ok(Self::snapshot(file.clone(), rows))
            }
            Ok(Outcome::Written(rows, bytes)) => {
                publish_temp(file, &temp, output, &bytes)?;
                Ok(Self::snapshot(file.clone(), rows))
            }
            Err(e) => {
                drop(output);
                let _ = fs::remove_file(&temp);
                Err(e)
            }
        }
    }

    /// Clears the whitelist: atomically publishes an empty JSON array through
    /// the same temp-file protocol as [`Self::changed`], without reading the
    /// existing file. A malformed `keep-list.json` is therefore overwritten on
    /// purpose, because an explicit clear doubles as recovery. Returns the
    /// resulting empty snapshot; on failure the published list is untouched and
    /// no temp file is left behind.
    pub fn cleared(&self) -> Result<Self, String> {
        let file = &self.0.file;
        let dir = file.parent().ok_or(tr!("白名单未加载，请重新读取"))?;
        fs::create_dir_all(dir).map_err(|e| tr!("无法创建配置目录：{}", e))?;
        let rows: Vec<Value> = Vec::new();
        let bytes = serde_json::to_vec_pretty(&rows).map_err(|_| tr!("白名单序列化失败"))?;
        let temp = temp_path(dir);
        let output = claim_temp(dir)?;
        publish_temp(file, &temp, output, &bytes)?;
        Ok(Self::snapshot(file.clone(), rows))
    }

    /// Clears the whitelist at the configured location. Resolves the path the
    /// same way as [`Self::load`] but never reads the existing file, so this is
    /// the recovery path when loading failed because `keep-list.json` is
    /// unreadable or malformed: an explicit clear may overwrite it with `[]`.
    /// The returned snapshot is bound to the resolved file, so a following
    /// [`Self::changed`] keeps working.
    pub fn clear() -> Result<Self, String> {
        let file = Self::config_file()?;
        Self::snapshot(file, Vec::new()).cleared()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::io::Read;
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    fn isolated(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("keep-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir.join("keep-list.json")
    }

    fn cleanup(file: &Path) {
        fs::remove_file(file).unwrap();
        fs::remove_dir(file.parent().unwrap()).unwrap();
    }

    /// Every file the temp-file protocol could leave behind: the shared temp
    /// name and any orphan moved aside during stale-temp recovery.
    fn leftovers(file: &Path) -> Vec<String> {
        fs::read_dir(file.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("keep-list.json.tmp"))
            .collect()
    }

    /// Backdates a temp file beyond the 60s staleness window so the recovery
    /// path treats it as a crashed writer's orphan.
    fn age_file(file: &Path, seconds: u64) {
        let old = std::time::SystemTime::now() - Duration::from_secs(seconds);
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }

    /// Serializes the tests that point DASHAOHUO_CONFIG_DIR at a temp dir.
    static CONFIG_ENV_LOCK: Mutex<()> = Mutex::new(());

    /// Sets DASHAOHUO_CONFIG_DIR for the guard's lifetime, restores the
    /// previous value (including unset) on drop and removes the temp dir.
    struct ConfigEnvGuard {
        dir: PathBuf,
        previous: Option<OsString>,
    }

    impl ConfigEnvGuard {
        fn new(dir: &Path) -> Self {
            let previous = env::var_os("DASHAOHUO_CONFIG_DIR");
            // SAFETY: callers hold CONFIG_ENV_LOCK for the guard's lifetime and
            // no other test in this binary resolves the config directory.
            unsafe { env::set_var("DASHAOHUO_CONFIG_DIR", dir) };
            Self {
                dir: dir.to_path_buf(),
                previous,
            }
        }
    }

    impl Drop for ConfigEnvGuard {
        fn drop(&mut self) {
            // SAFETY: see ConfigEnvGuard::new.
            match &self.previous {
                Some(value) => unsafe { env::set_var("DASHAOHUO_CONFIG_DIR", value) },
                None => unsafe { env::remove_var("DASHAOHUO_CONFIG_DIR") },
            }
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn wpf_format_round_trips_with_notes_and_exact_directory_boundaries() {
        let file = isolated("compat");
        let row = json!({"Path": "D:\\视频\\App\\", "Note": "项目备份", "AddedAt": "2026-01-01T00:00:00.1234567+08:00", "extra": 3});
        fs::write(&file, format!("\u{feff}[{row},null]")).unwrap();
        let list = KeepList::open(file.clone()).unwrap();
        assert_eq!(list.paths(), &[PathBuf::from(r"D:\视频\App")]);
        assert!(list.covers(Path::new(r"D:\视频")));
        assert!(!list.contains(Path::new(r"D:\视频")));
        assert!(list.contains(Path::new("d:/视频/app")));
        assert!(list.covers(Path::new(r"\\?\D:\视频\APP\logs")));
        assert!(!list.covers(Path::new(r"D:\视频\App2")));
        assert!(list.changed(Path::new(r"D:\"), true).is_err());
        let added = list.changed(Path::new(r"D:\文档"), true).unwrap();
        assert_eq!(added.paths().len(), 2);
        let rows = read_rows(&file).unwrap();
        assert_eq!(rows[0], row);
        assert_eq!(rows[2]["Note"], "");
        assert!(rows[2]["AddedAt"].is_string());
        added.changed(Path::new("d:/视频/app"), false).unwrap();
        let reloaded = KeepList::open(file.clone()).unwrap();
        assert!(!reloaded.covers(Path::new(r"D:\视频")));
        assert!(reloaded.contains(Path::new(r"D:\文档")));
        cleanup(&file);
    }

    #[test]
    fn stale_windows_merge_independent_edits_and_refuse_conflicting_removals() {
        let file = isolated("merge");
        let old = KeepList::open(file.clone()).unwrap();
        let path = Path::new(r"D:\资料");
        let added = old.changed(path, true).unwrap();
        let other = old.changed(Path::new(r"D:\图片"), true).unwrap();
        assert_eq!(other.paths().len(), 2);
        let mut rows = read_rows(&file).unwrap();
        rows[0]["Note"] = json!("新备注");
        fs::write(&file, serde_json::to_vec(&rows).unwrap()).unwrap();
        assert!(added.changed(path, false).is_err());
        assert_eq!(read_rows(&file).unwrap(), rows);
        cleanup(&file);
    }

    #[test]
    fn malformed_input_and_another_writers_temp_are_never_overwritten() {
        let file = isolated("preserve");
        let list = KeepList::open(file.clone()).unwrap();
        let path = Path::new(r"D:\新文件夹");
        fs::write(&file, "[{").unwrap();
        assert!(KeepList::open(file.clone()).is_err());
        assert!(list.changed(path, true).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "[{");
        let temp = file.with_extension("json.tmp");
        fs::write(&file, "[]").unwrap();
        fs::write(&temp, "other").unwrap();
        assert!(list.changed(path, true).is_err());
        assert_eq!(fs::read_to_string(&temp).unwrap(), "other");
        assert_eq!(fs::read_to_string(&file).unwrap(), "[]");
        fs::remove_file(temp).unwrap();
        cleanup(&file);
    }

    // ------------------------------------------------------------------
    // Multi-process write-contention stress test.
    //
    // This test re-executes the current test binary (see `stress_worker`) so
    // every "window" is a real OS process contending for the single
    // `keep-list.json.tmp` name used by `KeepList::changed`. The parent
    // starts all workers behind a file barrier and holds the shared temp name
    // until every worker has reported at least one AlreadyExists retry, which
    // makes the contention/retry path deterministic instead of scheduler-luck
    // dependent. After that the workers race naturally for the remaining
    // edits while the parent verifies the final JSON, row set and temp cleanup.
    //
    // Besides the deterministic AlreadyExists contention, real processes also
    // surface a transient Windows sharing violation while another process is
    // replacing keep-list.json ("无法读取白名单：另一个程序正在使用此文件，进程无法访问。 (os error 32)")
    // from the read side of open/changed. The worker retries any error, so the
    // reported retry total can exceed the contention count.
    // ------------------------------------------------------------------

    const STRESS_ROLE_ENV: &str = "KEEP_STRESS_ROLE";
    const STRESS_DIR_ENV: &str = "KEEP_STRESS_DIR";
    const STRESS_PHASE_ENV: &str = "KEEP_STRESS_PHASE";
    const STRESS_INDEX_ENV: &str = "KEEP_STRESS_INDEX";
    const STRESS_COUNT_ENV: &str = "KEEP_STRESS_COUNT";
    const STRESS_WORKER_TEST: &str = "keep::tests::stress_worker";
    const STRESS_WORKERS: usize = 4;
    const STRESS_ITEMS: usize = 8;
    const STRESS_SHARED_PATH: &str = r"D:\stress\shared\item-0";
    const STRESS_MAX_ATTEMPTS: usize = 200;
    const STRESS_RETRY_MIN_MS: u64 = 5;
    const STRESS_RETRY_JITTER_MS: u64 = 16;
    const STRESS_SYNC_TIMEOUT: Duration = Duration::from_secs(10);
    const STRESS_PHASE_TIMEOUT: Duration = Duration::from_secs(20);

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct StressStats {
        actions: usize,
        retries: usize,
        contention: usize,
        max_attempts: usize,
    }

    struct EditOutcome {
        attempts: usize,
        retries: usize,
        contention: usize,
    }

    struct WorkerResult {
        index: usize,
        status: ExitStatus,
        stdout: String,
        stderr: String,
    }

    /// Unique per process id, per invocation and per attempt, cleaned up by
    /// `Drop` even when an assertion fails.
    struct StressDir(PathBuf);

    impl StressDir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let base = env::temp_dir();
            loop {
                let dir = base.join(format!(
                    "dashao-keep-stress-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&dir) {
                    Ok(()) => return Self(dir),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => panic!("cannot create stress dir {}: {error}", dir.display()),
                }
            }
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn file(&self) -> PathBuf {
            self.0.join("keep-list.json")
        }
    }

    impl Drop for StressDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn stress_item_path(worker: usize, item: usize) -> String {
        format!(r"D:\stress\{worker}\item-{item}")
    }

    fn stress_added_paths(workers: usize, count: usize) -> Vec<String> {
        (0..workers)
            .flat_map(|worker| (0..count).map(move |item| stress_item_path(worker, item)))
            .collect()
    }

    /// Splits every worker's added paths into the even items it removes and the
    /// odd items that must survive.
    fn stress_split_paths(workers: usize, count: usize) -> (Vec<String>, Vec<String>) {
        let mut removed = Vec::new();
        let mut remaining = Vec::new();
        for worker in 0..workers {
            for item in (0..count).step_by(2) {
                removed.push(stress_item_path(worker, item));
            }
            for item in (1..count).step_by(2) {
                remaining.push(stress_item_path(worker, item));
            }
        }
        (removed, remaining)
    }

    fn ready_marker(dir: &Path, phase: &str, index: usize) -> PathBuf {
        dir.join(format!("ready-{phase}-{index}"))
    }

    fn blocked_marker(dir: &Path, phase: &str, index: usize) -> PathBuf {
        dir.join(format!("blocked-{phase}-{index}"))
    }

    fn go_marker(dir: &Path, phase: &str) -> PathBuf {
        dir.join(format!("go-{phase}"))
    }

    fn parse_env_usize(name: &str) -> Result<usize, String> {
        let value = env::var(name).map_err(|_| format!("missing {name}"))?;
        value
            .parse()
            .map_err(|_| format!("{name} is not a non-negative integer: {value:?}"))
    }

    fn next_jitter(seed: &mut u64, span: u64) -> u64 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) % span
    }

    /// Worker: runs exactly one edit per target, retrying contention (and any
    /// other transient failure) with 5..=20ms jittered backoff, mirroring what
    /// a UI window does when the user retries.
    fn edit_with_retry(
        file: &Path,
        path: &str,
        add: bool,
        contention_message: &str,
        blocked: &Path,
        seed: &mut u64,
    ) -> Result<EditOutcome, String> {
        let mut attempts = 0usize;
        let mut retries = 0usize;
        let mut contention = 0usize;
        loop {
            attempts += 1;
            let result = KeepList::open(file.to_path_buf())
                .and_then(|list| list.changed(Path::new(path), add));
            match result {
                Ok(_) => {
                    return Ok(EditOutcome {
                        attempts,
                        retries,
                        contention,
                    });
                }
                Err(message) => {
                    if attempts >= STRESS_MAX_ATTEMPTS {
                        return Err(format!(
                            "editing {path} (add={add}) failed after {attempts} attempts; last error: {message}"
                        ));
                    }
                    retries += 1;
                    if message == contention_message {
                        contention += 1;
                        // Tell the parent this worker has hit the held temp
                        // name, so the parent can release it without sleeping.
                        let _ = fs::write(blocked, b"blocked");
                    }
                    let delay = STRESS_RETRY_MIN_MS + next_jitter(seed, STRESS_RETRY_JITTER_MS);
                    std::thread::sleep(Duration::from_millis(delay));
                }
            }
        }
    }

    fn run_stress_worker() -> Result<(), String> {
        let dir = PathBuf::from(
            env::var(STRESS_DIR_ENV).map_err(|_| format!("missing {STRESS_DIR_ENV}"))?,
        );
        let phase =
            env::var(STRESS_PHASE_ENV).map_err(|_| format!("missing {STRESS_PHASE_ENV}"))?;
        let index = parse_env_usize(STRESS_INDEX_ENV)?;
        let count = parse_env_usize(STRESS_COUNT_ENV)?;
        let file = dir.join("keep-list.json");
        let blocked = blocked_marker(&dir, &phase, index);
        fs::write(ready_marker(&dir, &phase, index), b"ready").map_err(|error| {
            format!("worker {index} ({phase}): cannot write ready marker: {error}")
        })?;
        let go = go_marker(&dir, &phase);
        let deadline = Instant::now() + STRESS_SYNC_TIMEOUT;
        while !go.is_file() {
            if Instant::now() >= deadline {
                return Err(format!(
                    "worker {index} ({phase}): timed out waiting for {}",
                    go.display()
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let targets: Vec<(String, bool)> = match phase.as_str() {
            "add" => (0..count)
                .map(|item| (stress_item_path(index, item), true))
                .collect(),
            "remove" => (0..count)
                .step_by(2)
                .map(|item| (stress_item_path(index, item), false))
                .collect(),
            "same" => vec![(STRESS_SHARED_PATH.to_owned(), true)],
            other => return Err(format!("worker {index}: unknown phase {other:?}")),
        };
        let contention_message = crate::tr!("白名单存在未完成的更改，请稍后重试");
        let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ ((index as u64) << 32) ^ (targets.len() as u64);
        let mut stats = StressStats::default();
        for (path, add) in &targets {
            let outcome =
                edit_with_retry(&file, path, *add, contention_message, &blocked, &mut seed)?;
            stats.actions += 1;
            stats.retries += outcome.retries;
            stats.contention += outcome.contention;
            stats.max_attempts = stats.max_attempts.max(outcome.attempts);
        }
        println!(
            "KEEP_STRESS_STATS phase={phase} index={index} actions={} retries={} contention={} max_attempts={}",
            stats.actions, stats.retries, stats.contention, stats.max_attempts
        );
        Ok(())
    }

    #[test]
    #[ignore = "worker process spawned by keep::tests::multi_process_write_contention_preserves_rows; runs only with KEEP_STRESS_ROLE=worker"]
    fn stress_worker() {
        if !matches!(env::var(STRESS_ROLE_ENV), Ok(role) if role == "worker") {
            return;
        }
        if let Err(message) = run_stress_worker() {
            panic!("keep stress worker failed: {message}");
        }
    }

    fn spawn_workers(dir: &Path, phase: &str, workers: usize, count: usize) -> Vec<Child> {
        let exe = env::current_exe().expect("current test executable");
        (0..workers)
            .map(|index| {
                Command::new(&exe)
                    .arg(STRESS_WORKER_TEST)
                    .arg("--exact")
                    .arg("--ignored")
                    .arg("--nocapture")
                    .arg("--test-threads=1")
                    .env(STRESS_ROLE_ENV, "worker")
                    .env(STRESS_DIR_ENV, dir)
                    .env(STRESS_PHASE_ENV, phase)
                    .env(STRESS_INDEX_ENV, index.to_string())
                    .env(STRESS_COUNT_ENV, count.to_string())
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap_or_else(|error| {
                        panic!("cannot spawn keep stress worker {index} ({phase}): {error}")
                    })
            })
            .collect()
    }

    fn kill_workers(children: &mut [Child]) {
        for child in children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn drain_child(child: &mut Child) -> (String, String) {
        let mut stdout = String::new();
        let mut stderr = String::new();
        if let Some(pipe) = child.stdout.as_mut() {
            let _ = pipe.read_to_string(&mut stdout);
        }
        if let Some(pipe) = child.stderr.as_mut() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        (stdout, stderr)
    }

    /// Polls `condition` until it holds, failing fast (and killing the remaining
    /// workers) if a worker exits early or the timeout expires.
    fn wait_until(children: &mut [Child], phase: &str, what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + STRESS_SYNC_TIMEOUT;
        loop {
            if condition() {
                return;
            }
            let early =
                children
                    .iter_mut()
                    .enumerate()
                    .find_map(|(index, child)| match child.try_wait() {
                        Ok(Some(status)) => {
                            let (stdout, stderr) = drain_child(child);
                            Some((index, status, stdout, stderr))
                        }
                        _ => None,
                    });
            if let Some((index, status, stdout, stderr)) = early {
                kill_workers(children);
                panic!(
                    "keep stress phase {phase}: worker {index} exited with {status} while waiting for {what}\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}"
                );
            }
            if Instant::now() >= deadline {
                kill_workers(children);
                panic!("keep stress phase {phase}: timed out waiting for {what}");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn release_workers(children: &mut [Child], dir: &Path, phase: &str, workers: usize) {
        wait_until(children, phase, "the start barrier", || {
            (0..workers).all(|index| ready_marker(dir, phase, index).is_file())
        });
        fs::write(go_marker(dir, phase), b"go").expect("release the keep stress start barrier");
        // Hold the shared temp name until every worker has actually observed
        // the AlreadyExists contention error once; the retry path is then
        // exercised deterministically by real processes.
        wait_until(
            children,
            phase,
            "every worker to report temp contention",
            || (0..workers).all(|index| blocked_marker(dir, phase, index).is_file()),
        );
        fs::remove_file(dir.join("keep-list.json.tmp"))
            .expect("remove the parent-held keep-list temp file");
    }

    fn run_phase(
        dir: &Path,
        phase: &str,
        workers: usize,
        count: usize,
    ) -> (Vec<WorkerResult>, Duration) {
        let started = Instant::now();
        fs::write(dir.join("keep-list.json.tmp"), b"held by parent")
            .expect("write parent-held keep-list temp");
        let mut children = spawn_workers(dir, phase, workers, count);
        release_workers(&mut children, dir, phase, workers);
        let results = collect_workers(children, phase, STRESS_PHASE_TIMEOUT);
        let elapsed = started.elapsed();
        for result in &results {
            assert!(
                result.status.success(),
                "keep stress phase {phase}: worker {} exited with {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
                result.index,
                result.status,
                result.stdout,
                result.stderr
            );
        }
        (results, elapsed)
    }

    fn collect_workers(
        mut children: Vec<Child>,
        phase: &str,
        timeout: Duration,
    ) -> Vec<WorkerResult> {
        let started = Instant::now();
        let mut results: Vec<Option<WorkerResult>> = (0..children.len()).map(|_| None).collect();
        loop {
            let mut poll_error = None;
            for (index, child) in children.iter_mut().enumerate() {
                if results[index].is_some() {
                    continue;
                }
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let (stdout, stderr) = drain_child(child);
                        results[index] = Some(WorkerResult {
                            index,
                            status,
                            stdout,
                            stderr,
                        });
                    }
                    Ok(None) => {}
                    Err(error) => {
                        poll_error = Some((index, error));
                        break;
                    }
                }
            }
            if let Some((index, error)) = poll_error {
                kill_workers(&mut children);
                panic!("keep stress phase {phase}: cannot poll worker {index}: {error}");
            }
            if results.iter().all(Option::is_some) {
                break;
            }
            if started.elapsed() > timeout {
                kill_workers(&mut children);
                panic!("keep stress phase {phase}: workers did not finish within {timeout:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        results
            .into_iter()
            .map(|result| result.expect("collected worker result"))
            .collect()
    }

    fn parse_stats(results: &[WorkerResult], phase: &str, workers: usize) -> Vec<StressStats> {
        let mut parsed: Vec<Option<StressStats>> = vec![None; workers];
        for result in results {
            for line in result.stdout.lines() {
                // libtest with --nocapture writes "test <name> ... " without a
                // newline before the test's own stdout, so the stats marker can
                // start mid-line. Search for it anywhere in the line.
                let Some((_, rest)) = line.split_once("KEEP_STRESS_STATS ") else {
                    continue;
                };
                let fields: HashMap<&str, &str> = rest
                    .split_whitespace()
                    .filter_map(|pair| pair.split_once('='))
                    .collect();
                if fields.get("phase") != Some(&phase) {
                    continue;
                }
                let index: usize = fields
                    .get("index")
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(|| {
                        panic!(
                            "keep stress phase {phase}: worker {} printed malformed stats: {line:?}",
                            result.index
                        )
                    });
                assert!(
                    index < workers,
                    "keep stress phase {phase}: stats index {index} is out of range"
                );
                assert!(
                    parsed[index].is_none(),
                    "keep stress phase {phase}: duplicate stats from worker {index}"
                );
                let number = |key: &str| -> usize {
                    fields
                        .get(key)
                        .and_then(|value| value.parse().ok())
                        .unwrap_or_else(|| {
                            panic!(
                                "keep stress phase {phase}: stats line is missing {key}: {line:?}"
                            )
                        })
                };
                parsed[index] = Some(StressStats {
                    actions: number("actions"),
                    retries: number("retries"),
                    contention: number("contention"),
                    max_attempts: number("max_attempts"),
                });
            }
        }
        parsed
            .into_iter()
            .enumerate()
            .map(|(index, stats)| {
                stats.unwrap_or_else(|| {
                    panic!("keep stress phase {phase}: worker {index} did not report stats")
                })
            })
            .collect()
    }

    fn assert_worker_stats(stats: &[StressStats], phase: &str, actions: usize) {
        for (index, stats) in stats.iter().enumerate() {
            assert_eq!(stats.actions, actions, "{phase} worker {index}: actions");
            // The parent holds the temp name until each worker reports a
            // contention retry, so every worker must have observed it.
            assert!(
                stats.contention >= 1,
                "{phase} worker {index}: never observed the temp-contention error"
            );
            assert!(
                stats.contention <= stats.retries,
                "{phase} worker {index}: contention retries exceed total retries"
            );
            assert!(
                stats.max_attempts <= STRESS_MAX_ATTEMPTS,
                "{phase} worker {index}: max attempts {} exceeds {STRESS_MAX_ATTEMPTS}",
                stats.max_attempts
            );
            // Every worker saw the held temp at least once, so a worker that
            // retried must also have had a later attempt that got through:
            // attempts > min(contention, 1).
            assert!(
                stats.max_attempts > stats.contention.min(1),
                "{phase} worker {index}: attempts {} do not cover the observed contention",
                stats.max_attempts
            );
        }
    }

    fn stress_retry_summary(stats: &[StressStats]) -> (usize, usize, usize) {
        let retries = stats.iter().map(|stats| stats.retries).sum();
        let contention = stats.iter().map(|stats| stats.contention).sum();
        let max_attempts = stats
            .iter()
            .map(|stats| stats.max_attempts)
            .max()
            .unwrap_or(0);
        (retries, contention, max_attempts)
    }

    fn assert_no_temp(file: &Path, context: &str) {
        let temp = file.with_extension("json.tmp");
        assert!(
            !temp.exists(),
            "{context}: leftover temp file {}",
            temp.display()
        );
    }

    /// Parses the keep list as a raw JSON array first, then re-reads it through
    /// `read_rows` so AddedAt/Note/Path validation matches production.
    fn stress_rows(file: &Path, context: &str) -> Vec<Value> {
        let text = fs::read_to_string(file)
            .unwrap_or_else(|error| panic!("{context}: cannot read {}: {error}", file.display()));
        let value: Value = serde_json::from_str(&text).unwrap_or_else(|error| {
            panic!("{context}: keep-list.json is not valid JSON: {error}\n{text}")
        });
        let array = value
            .as_array()
            .unwrap_or_else(|| panic!("{context}: keep-list.json is not a JSON array: {value}"));
        let rows = read_rows(file).unwrap_or_else(|error| {
            panic!("{context}: read_rows rejected keep-list.json: {error}\n{text}")
        });
        assert_eq!(rows.len(), array.len(), "{context}: read_rows row count");
        rows
    }

    fn stress_paths(rows: &[Value], context: &str) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut paths = Vec::with_capacity(rows.len());
        for row in rows {
            let path = row["Path"]
                .as_str()
                .unwrap_or_else(|| panic!("{context}: stress row has no string Path: {row}"));
            assert!(
                seen.insert(path.to_lowercase()),
                "{context}: duplicate Path {path}"
            );
            assert_eq!(
                row["Note"], "",
                "{context}: stress row for {path} has a non-empty Note: {row}"
            );
            let added = row["AddedAt"].as_str().unwrap_or_else(|| {
                panic!("{context}: stress row for {path} has no AddedAt: {row}")
            });
            DateTime::parse_from_rfc3339(added).unwrap_or_else(|error| {
                panic!("{context}: stress row for {path} has invalid AddedAt {added:?}: {error}")
            });
            paths.push(path.to_owned());
        }
        paths
    }

    fn appearances(paths: &[String], wanted: &str) -> usize {
        paths
            .iter()
            .filter(|path| path.eq_ignore_ascii_case(wanted))
            .count()
    }

    #[test]
    fn multi_process_write_contention_preserves_rows() {
        let started = Instant::now();
        let dir = StressDir::new();
        let file = dir.file();
        fs::write(&file, "[]").expect("seed an empty keep-list.json");

        // Phase 1: every worker adds its own distinct paths. While the parent
        // holds the shared temp name every worker retries; after release the
        // workers race for the remaining edits.
        let (add_results, add_elapsed) = run_phase(dir.path(), "add", STRESS_WORKERS, STRESS_ITEMS);
        let add_stats = parse_stats(&add_results, "add", STRESS_WORKERS);
        assert_worker_stats(&add_stats, "add", STRESS_ITEMS);
        let (add_retries, add_contention, add_max_attempts) = stress_retry_summary(&add_stats);
        let rows = stress_rows(&file, "after add");
        let paths = stress_paths(&rows, "after add");
        let expected = stress_added_paths(STRESS_WORKERS, STRESS_ITEMS);
        assert_eq!(paths.len(), expected.len(), "after add: row count");
        for path in &expected {
            assert_eq!(
                appearances(&paths, path),
                1,
                "after add: {path} must appear exactly once"
            );
        }
        assert_no_temp(&file, "after add");

        // Phase 2: every worker removes half of its own added paths, opening a
        // fresh snapshot per attempt so stale-window conflicts cannot hide a
        // lost update.
        let (remove_results, remove_elapsed) =
            run_phase(dir.path(), "remove", STRESS_WORKERS, STRESS_ITEMS);
        let remove_stats = parse_stats(&remove_results, "remove", STRESS_WORKERS);
        let removed_per_worker = STRESS_ITEMS / 2;
        assert_worker_stats(&remove_stats, "remove", removed_per_worker);
        let (remove_retries, remove_contention, remove_max_attempts) =
            stress_retry_summary(&remove_stats);
        let (removed, remaining) = stress_split_paths(STRESS_WORKERS, STRESS_ITEMS);
        let rows = stress_rows(&file, "after remove");
        let paths = stress_paths(&rows, "after remove");
        assert_eq!(paths.len(), remaining.len(), "after remove: row count");
        for path in &removed {
            assert_eq!(
                appearances(&paths, path),
                0,
                "after remove: {path} must be gone"
            );
        }
        for path in &remaining {
            assert_eq!(
                appearances(&paths, path),
                1,
                "after remove: {path} must remain exactly once"
            );
        }
        assert_no_temp(&file, "after remove");

        // Phase 3: every worker concurrently adds the same path; exactly one
        // row may exist afterwards.
        let (same_results, same_elapsed) = run_phase(dir.path(), "same", STRESS_WORKERS, 1);
        let same_stats = parse_stats(&same_results, "same", STRESS_WORKERS);
        assert_worker_stats(&same_stats, "same", 1);
        let (same_retries, same_contention, same_max_attempts) = stress_retry_summary(&same_stats);
        let rows = stress_rows(&file, "after same-path add");
        let paths = stress_paths(&rows, "after same-path add");
        assert_eq!(
            paths.len(),
            remaining.len() + 1,
            "after same-path add: row count"
        );
        assert_eq!(
            appearances(&paths, STRESS_SHARED_PATH),
            1,
            "after same-path add: {STRESS_SHARED_PATH} must appear exactly once"
        );
        for path in &remaining {
            assert_eq!(
                appearances(&paths, path),
                1,
                "after same-path add: {path} must remain exactly once"
            );
        }
        assert_no_temp(&file, "after same-path add");

        let total_elapsed = started.elapsed();
        println!(
            "keep-stress summary: add {add_elapsed:?} (retries={add_retries}, contention={add_contention}, max_attempts={add_max_attempts}); remove {remove_elapsed:?} (retries={remove_retries}, contention={remove_contention}, max_attempts={remove_max_attempts}); same-path {same_elapsed:?} (retries={same_retries}, contention={same_contention}, max_attempts={same_max_attempts}); total={total_elapsed:?}"
        );
    }

    #[test]
    fn stale_writer_temp_is_recovered_but_a_fresh_temp_is_respected() {
        let file = isolated("recover");
        let list = KeepList::open(file.clone()).unwrap();
        let path = Path::new(r"D:\崩溃恢复");
        let temp = file.with_extension("json.tmp");
        fs::write(&file, "[]").unwrap();
        fs::write(&temp, "orphan").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(120);
        fs::File::options()
            .write(true)
            .open(&temp)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let updated = list.changed(path, true).unwrap();
        assert!(updated.contains(path));
        assert_eq!(read_rows(&file).unwrap().len(), 1);
        assert!(!temp.exists());
        let leftovers: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("keep-list.json.tmp"))
            .collect();
        assert!(leftovers.is_empty(), "orphan leftovers: {leftovers:?}");
        // A temp created just now belongs to a writer that is still publishing.
        fs::write(&temp, "another writer").unwrap();
        let blocked = match list.changed(Path::new(r"D:\稍后"), true) {
            Ok(_) => panic!("a fresh temp must block the update"),
            Err(e) => e,
        };
        assert_eq!(blocked, "白名单存在未完成的更改，请稍后重试");
        assert_eq!(fs::read_to_string(&temp).unwrap(), "another writer");
        fs::remove_file(temp).unwrap();
        cleanup(&file);
    }

    #[test]
    fn covering_prefers_exact_entry_then_longest_ancestor_and_respects_boundaries() {
        let file = isolated("covering");
        let rows = vec![
            json!({"Path": r"D:\keep"}),
            json!({"Path": r"D:\keep\sub"}),
            json!({"Path": r"D:\keep\sub\deep"}),
            json!({"Path": r"d:\KEEP\SUB", "Note": "重复条目"}),
            json!({"Path": r"D:\keep2"}),
            json!({"Path": r"D:\trailing\"}),
            json!({"Path": r"\\?\E:\Prefixed\Dir"}),
            json!({"Path": r"\\server\share\data"}),
            Value::Null,
            json!({"Path": r"not\absolute"}),
            json!({"Path": r"D:\"}),
        ];
        fs::write(&file, serde_json::to_vec(&rows).unwrap()).unwrap();
        let list = KeepList::open(file.clone()).unwrap();
        // 重复条目、null、无效路径和盘符根都不进入快照。
        assert_eq!(list.paths().len(), 7);

        let covering = |path: &str| list.covering(Path::new(path));
        let keep = || Some(PathBuf::from(r"D:\keep"));
        let sub = || Some(PathBuf::from(r"D:\keep\sub"));
        let deep = || Some(PathBuf::from(r"D:\keep\sub\deep"));
        let keep2 = || Some(PathBuf::from(r"D:\keep2"));
        let trailing = || Some(PathBuf::from(r"D:\trailing\"));
        let prefixed = || Some(PathBuf::from(r"\\?\E:\Prefixed\Dir"));
        let share = || Some(PathBuf::from(r"\\server\share\data"));

        // 精确命中原样返回存储的 Path（包括尾斜杠、\\?\ 前缀和 UNC 拼写）。
        assert_eq!(covering(r"D:\keep\sub\deep"), deep());
        assert_eq!(covering(r"D:\trailing\"), trailing());
        assert_eq!(covering(r"\\?\E:\Prefixed\Dir"), prefixed());
        assert_eq!(covering(r"\\server\share\data"), share());

        // 最长祖先优先：deep > sub > keep；精确条目优先于更短的祖先，重复条目的首行拼写生效。
        assert_eq!(covering(r"D:\keep\sub\deep"), deep());
        assert_eq!(covering(r"D:\keep\sub"), sub());
        assert_eq!(covering(r"D:\keep\sub\deep\file.txt"), deep());
        assert_eq!(covering(r"D:\keep\sub\other\file.txt"), sub());
        assert_eq!(covering(r"D:\keep\other"), keep());

        // 目录边界：keep 不覆盖 keep2/keep22/keep-not；D:\keep\sub2 由 keep（而非 sub）覆盖。
        assert_eq!(covering(r"D:\keep2"), keep2());
        assert_eq!(covering(r"D:\keep2\child"), keep2());
        assert_eq!(covering(r"D:\keep22"), None);
        assert_eq!(covering(r"D:\keep22\child"), None);
        assert_eq!(covering(r"D:\keep-not"), None);
        assert_eq!(covering(r"D:\keep-not\child"), None);
        assert_eq!(covering(r"D:\keep\sub2"), keep());
        assert_eq!(covering(r"D:\keep\sub2\child"), keep());
        assert_eq!(covering(r"D:\keep\sub\deep2"), sub());
        assert_eq!(covering(r"C:\keep"), None);
        assert_eq!(covering(r"D:\unrelated"), None);

        // 等价拼写：大小写、正斜杠、尾斜杠与 \\?\ 前缀都按 covers() 的规则归一化。
        assert_eq!(covering("d:/KEEP/Sub/Other"), sub());
        assert_eq!(covering(r"D:\KEEP\"), keep());
        assert_eq!(covering(r"D:\Keep\Sub\"), sub());
        assert_eq!(covering(r"D:\Keep\Sub\Deep\"), deep());
        assert_eq!(covering(r"d:\keep\sub\x"), sub());
        assert_eq!(covering(r"\\?\D:\Keep\Sub\Deep"), deep());
        assert_eq!(covering(r"\\?\d:\keep\sub\x"), sub());
        assert_eq!(covering(r"\\?\D:\keep2\child"), keep2());
        assert_eq!(covering(r"D:\trailing\child"), trailing());
        assert_eq!(covering("D:/trailing"), trailing());

        // UNC 存储条目只覆盖其子树，不覆盖共享根或兄弟共享。
        assert_eq!(covering(r"\\SERVER\Share\DATA\child"), share());
        assert_eq!(covering(r"\\server\share\data"), share());
        assert_eq!(covering(r"\\server\share"), None);
        assert_eq!(covering(r"\\server\other\x"), None);

        // 无效存储条目、盘符根与空路径不会被当作祖先；空快照没有任何覆盖条目。
        assert_eq!(covering(r"not\absolute\child"), None);
        assert_eq!(covering(r"not\absolute"), None);
        assert_eq!(covering(r"D:\"), None);
        assert_eq!(covering(""), None);
        assert_eq!(
            KeepList::default().covering(Path::new(r"D:\keep\child")),
            None
        );
        cleanup(&file);
    }

    #[test]
    fn cleared_publishes_empty_array_and_returns_empty_snapshot() {
        // 未绑定文件的默认快照没有目标文件，不能清空；静态 clear() 才是恢复入口。
        let unloaded = KeepList::default();
        assert_eq!(unloaded.covering(Path::new(r"D:\keep\child")), None);
        let error = match unloaded.cleared() {
            Ok(_) => panic!("a snapshot without a file must not clear anything"),
            Err(error) => error,
        };
        assert_eq!(error, "白名单未加载，请重新读取");

        let file = isolated("cleared");
        let rows = vec![
            json!({"Path": r"D:\keep", "Note": "保留备注", "AddedAt": "2026-01-01T00:00:00.000+08:00"}),
            json!({"Path": r"D:\keep\sub", "Note": "子目录", "AddedAt": "2026-01-02T00:00:00.000+08:00"}),
        ];
        fs::write(&file, serde_json::to_vec(&rows).unwrap()).unwrap();
        let list = KeepList::open(file.clone()).unwrap();
        assert!(list.contains(Path::new(r"D:\keep")));
        assert!(list.covers(Path::new(r"D:\keep\sub\file.txt")));
        assert_eq!(
            list.covering(Path::new(r"D:\keep\sub\file.txt")),
            Some(PathBuf::from(r"D:\keep\sub"))
        );

        let cleared = list.cleared().unwrap();
        assert!(cleared.paths().is_empty());
        assert!(!cleared.contains(Path::new(r"D:\keep")));
        assert!(!cleared.covers(Path::new(r"D:\keep\sub\file.txt")));
        assert_eq!(cleared.covering(Path::new(r"D:\keep")), None);
        assert_eq!(cleared.covering(Path::new(r"D:\keep\sub\file.txt")), None);
        assert_eq!(read_rows(&file).unwrap(), Vec::<Value>::new());
        assert_eq!(fs::read_to_string(&file).unwrap(), "[]");
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );
        assert!(KeepList::open(file.clone()).unwrap().paths().is_empty());
        // 旧快照不受发布影响；对已空的快照再次 clear 仍幂等地写回 [] 且无残留 temp。
        assert!(list.contains(Path::new(r"D:\keep")));
        let again = cleared.cleared().unwrap();
        assert!(again.paths().is_empty());
        assert_eq!(read_rows(&file).unwrap(), Vec::<Value>::new());
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );
        cleanup(&file);
    }

    #[test]
    fn cleared_overwrites_malformed_file_and_recovers_stale_temp() {
        let file = isolated("cleared-corrupt");
        fs::write(&file, "[{ this is not valid keep-list json").unwrap();
        assert!(KeepList::open(file.clone()).is_err());
        // 模拟崩溃写入者留下的陈旧临时文件（超过 60s 视为孤儿）。
        let temp = file.with_extension("json.tmp");
        fs::write(&temp, "stale orphan").unwrap();
        age_file(&temp, 120);

        // 损坏文件无法 load，但已绑定文件的快照仍可显式清空：cleared 不读取旧文件。
        let bound = KeepList::snapshot(file.clone(), Vec::new());
        let cleared = bound.cleared().unwrap();
        assert!(cleared.paths().is_empty());
        assert!(!cleared.contains(Path::new(r"D:\keep")));
        assert!(!cleared.covers(Path::new(r"D:\keep\sub\file.txt")));
        assert_eq!(cleared.covering(Path::new(r"D:\keep\sub\file.txt")), None);
        assert_eq!(read_rows(&file).unwrap(), Vec::<Value>::new());
        assert_eq!(fs::read_to_string(&file).unwrap(), "[]");
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );

        // 清空即恢复：重新 load 为空，之后 changed 可以继续写回。
        let reloaded = KeepList::open(file.clone()).unwrap();
        assert!(reloaded.paths().is_empty());
        assert_eq!(reloaded.covering(Path::new(r"D:\keep\child")), None);
        let added = reloaded.changed(Path::new(r"D:\恢复后"), true).unwrap();
        assert_eq!(added.paths(), &[PathBuf::from(r"D:\恢复后")]);
        assert_eq!(
            KeepList::open(file.clone()).unwrap().paths(),
            &[PathBuf::from(r"D:\恢复后")]
        );
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );
        cleanup(&file);
    }

    #[test]
    fn cleared_respects_a_fresh_writer_temp_and_leaves_the_published_list_untouched() {
        let file = isolated("cleared-fresh");
        let rows = vec![
            json!({"Path": r"D:\keep", "Note": "", "AddedAt": "2026-01-01T00:00:00.000+08:00"}),
        ];
        let published = serde_json::to_vec(&rows).unwrap();
        fs::write(&file, &published).unwrap();
        let list = KeepList::open(file.clone()).unwrap();
        let temp = file.with_extension("json.tmp");
        fs::write(&temp, "fresh writer in progress").unwrap();

        let error = match list.cleared() {
            Ok(_) => panic!("a fresh temp must block clear"),
            Err(error) => error,
        };
        assert_eq!(error, "白名单存在未完成的更改，请稍后重试");
        assert_eq!(fs::read(&file).unwrap(), published);
        assert_eq!(
            fs::read_to_string(&temp).unwrap(),
            "fresh writer in progress"
        );
        assert!(list.contains(Path::new(r"D:\keep")));

        // 写入者发布后 temp 消失，clear 恢复可用并真正清空已发布内容。
        fs::remove_file(&temp).unwrap();
        let cleared = list.cleared().unwrap();
        assert!(cleared.paths().is_empty());
        assert_eq!(read_rows(&file).unwrap(), Vec::<Value>::new());
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );
        cleanup(&file);
    }

    #[cfg(windows)]
    #[test]
    // Restoring write access is cleanup for this Windows-only test; clippy's
    // Unix world-writable warning does not apply.
    #[allow(clippy::permissions_set_readonly_false)]
    fn clear_and_cleared_keep_the_published_file_when_publish_fails() {
        let _lock = CONFIG_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let file = isolated("clear-readonly");
        let dir = file.parent().unwrap().to_path_buf();
        let published = serde_json::to_vec(&vec![json!({
            "Path": r"D:\keep",
            "Note": "保留",
            "AddedAt": "2026-01-01T00:00:00.000+08:00"
        })])
        .unwrap();
        fs::write(&file, &published).unwrap();
        let list = KeepList::open(file.clone()).unwrap();
        let _env = ConfigEnvGuard::new(&dir);
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();

        // 只读目标让 rename 发布失败：clear() 与 cleared() 都必须保留原文件且不留 temp。
        let static_clear = KeepList::clear();
        let instance_clear = list.cleared();

        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(false);
        fs::set_permissions(&file, permissions).unwrap();

        let prefix = "无法保存白名单：";
        for result in [static_clear, instance_clear] {
            let error = match result {
                Ok(_) => panic!("publishing over a read-only keep-list.json must fail"),
                Err(error) => error,
            };
            assert!(error.starts_with(prefix), "unexpected error: {error}");
        }
        assert_eq!(fs::read(&file).unwrap(), published);
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );
        assert!(list.contains(Path::new(r"D:\keep")));
        assert_eq!(
            KeepList::open(file.clone()).unwrap().paths(),
            &[PathBuf::from(r"D:\keep")]
        );
        // _env 的 Drop 恢复环境变量并删除临时目录；文件已恢复可写，删除会成功。
    }

    #[test]
    fn clear_resolves_config_location_and_recovers_malformed_file() {
        let _lock = CONFIG_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = env::temp_dir().join(format!("keep-{}-clear-config", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let _env = ConfigEnvGuard::new(&dir);
        let file = dir.join("keep-list.json");

        // 损坏到无法解析的旧文件：load/open 失败，静态 clear() 仍能覆盖为 []。
        fs::write(&file, "[{ definitely not a keep list").unwrap();
        assert!(KeepList::load().is_err());
        assert!(KeepList::open(file.clone()).is_err());

        let cleared = KeepList::clear().unwrap();
        assert!(cleared.paths().is_empty());
        assert!(!cleared.contains(Path::new(r"D:\keep")));
        assert!(!cleared.covers(Path::new(r"D:\keep\sub\file.txt")));
        assert_eq!(cleared.covering(Path::new(r"D:\keep\sub\file.txt")), None);
        assert_eq!(read_rows(&file).unwrap(), Vec::<Value>::new());
        assert_eq!(
            serde_json::from_str::<Value>(&fs::read_to_string(&file).unwrap()).unwrap(),
            json!([])
        );
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );
        assert!(KeepList::load().unwrap().paths().is_empty());

        // 返回的快照绑定到解析出的 keep-list.json，随后 changed() 可以继续使用。
        let added = cleared.changed(Path::new(r"D:\恢复后新增"), true).unwrap();
        assert_eq!(added.paths(), &[PathBuf::from(r"D:\恢复后新增")]);
        assert_eq!(
            KeepList::load().unwrap().paths(),
            &[PathBuf::from(r"D:\恢复后新增")]
        );
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );

        // 普通清空走同一协议：再次调用静态 clear() 写回 []，无残留 temp。
        let empty = KeepList::clear().unwrap();
        assert!(empty.paths().is_empty());
        assert_eq!(read_rows(&file).unwrap(), Vec::<Value>::new());
        assert!(KeepList::load().unwrap().paths().is_empty());
        assert!(
            leftovers(&file).is_empty(),
            "leftover temp: {:?}",
            leftovers(&file)
        );
        // _env 的 Drop 恢复 DASHAOHUO_CONFIG_DIR 并删除临时目录。
    }
}
