use super::*;
use dashao_huo::{ai::bridge, keep::KeepList};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

// Local only. An identical path on a remounted volume is not the same directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub volume: u64,
    id: u64,
    created: u64,
}

#[cfg(test)]
thread_local! {
    static TEST_STAMP_OVERRIDES: std::cell::RefCell<HashMap<String, Option<Stamp>>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(test)]
pub(crate) struct StampOverrideGuard {
    key: String,
    prev: Option<Option<Stamp>>,
}

#[cfg(test)]
impl Drop for StampOverrideGuard {
    fn drop(&mut self) {
        TEST_STAMP_OVERRIDES.with(|map| {
            let mut map = map.borrow_mut();
            match self.prev {
                Some(old) => {
                    map.insert(self.key.clone(), old);
                }
                None => {
                    map.remove(&self.key);
                }
            }
        });
    }
}

#[cfg(test)]
pub(crate) fn override_stamp_for_test(path: &Path, value: Option<Stamp>) -> StampOverrideGuard {
    let key = super::slot_root_key_from_path(path);
    let prev = TEST_STAMP_OVERRIDES.with(|map| map.borrow_mut().insert(key.clone(), value));
    StampOverrideGuard { key, prev }
}

#[cfg(test)]
impl Stamp {
    pub(crate) fn with_volume(self, volume: u64) -> Self {
        Self { volume, ..self }
    }
}

#[cfg(windows)]
pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    #[cfg(test)]
    {
        let key = super::slot_root_key_from_path(path);
        if let Some(overridden) = TEST_STAMP_OVERRIDES.with(|map| map.borrow().get(&key).copied()) {
            return overridden;
        }
    }
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::*;
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle until the synchronous metadata query returns.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
            != FILE_ATTRIBUTE_DIRECTORY
    {
        return None;
    }
    let id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    let created = (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
        | u64::from(info.ftCreationTime.dwLowDateTime);
    (id != 0).then_some(Stamp {
        volume: info.dwVolumeSerialNumber.into(),
        id,
        created,
    })
}

#[cfg(unix)]
pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    #[cfg(test)]
    {
        let key = super::slot_root_key_from_path(path);
        if let Some(overridden) = TEST_STAMP_OVERRIDES.with(|map| map.borrow().get(&key).copied()) {
            return overridden;
        }
    }
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).ok()?;
    meta.is_dir().then_some(Stamp {
        volume: meta.dev(),
        id: meta.ino(),
        created: 0,
    })
}

pub(crate) struct Protections {
    pub keep: KeepList,
    pub manual: Vec<PathBuf>,
}

impl Protections {
    pub fn read() -> Result<Self, String> {
        let keep = KeepList::load().map_err(|_| "无法核对白名单，请检查后重新扫描")?;
        let mut manual = dashao_huo::legacy::correction_paths()
            .map_err(|_| "无法核对纠正记录，请检查后重新扫描")?;
        manual.sort();
        Ok(Self { keep, manual })
    }

    pub fn unchanged(&self) -> bool {
        Self::read()
            .is_ok_and(|next| next.keep.paths() == self.keep.paths() && next.manual == self.manual)
    }
}

#[derive(Default)]
pub(super) struct LocalFacts {
    pub known: HashSet<PathBuf>,
    pub protected: HashSet<PathBuf>,
    pub hints: HashMap<PathBuf, dashao_huo::scan::FolderHint>,
}

pub(crate) struct ScanSnapshot {
    pub scan_id: u64,
    pub generation: u64,
    pub snapshot_version: u64,
    pub root: PathBuf,
    pub identity: Stamp,
    pub index: Option<Arc<Index>>,
    pub direct: HashMap<PathBuf, Entry>,
    pub bucket_totals: [u64; 5],
    pub detail_cards: std::sync::RwLock<crate::evidence::analysis::DetailCards>,
    pub incomplete: bool,
    pub skipped: u64,
    pub truncated: bool,
    pub protections: Protections,
    pub stop: Arc<AtomicBool>,
    pub(super) local: LocalFacts,
}

impl ScanSnapshot {
    pub fn ready(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
            && !self.truncated
            && self
                .index
                .as_ref()
                .is_some_and(|i| bridge::complete(i, &self.root))
    }
    pub fn current(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
            && stamp(&self.root) == Some(self.identity)
            && self.protections.unchanged()
    }
    pub fn known(&self, path: &Path) -> bool {
        self.local.known.contains(path)
    }
    pub fn protected(&self, path: &Path) -> bool {
        self.local.protected.contains(path)
            || self
                .direct
                .get(path)
                .is_some_and(|item| item.advice == Advice::Protected)
    }
    pub fn has_hint(&self, path: &Path) -> bool {
        self.local.hints.contains_key(path)
    }
}

impl ScanSnapshot {
    pub(crate) fn blocks_subtree(&self, path: &Path) -> bool {
        let prefix = path.to_string_lossy().to_lowercase();
        self.protections
            .keep
            .paths()
            .iter()
            .chain(&self.protections.manual)
            .chain(&self.local.protected)
            .any(|p| Path::new(&p.to_string_lossy().to_lowercase()).starts_with(&prefix))
    }
}
