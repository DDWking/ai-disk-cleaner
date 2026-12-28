//! Local object snapshot used to reject stale AI decisions after a file at
//! the same path was replaced. Nothing in this module is sent to the model:
//! the model still sees only the redacted evidence card. Local identity is a
//! metadata handle identity (volume serial + file index + creation time),
//! never file contents, and is only read on background threads.
use crate::model::Entry;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalIdentity {
    volume: u32,
    index: u64,
    created: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectStamp {
    pub(crate) is_dir: bool,
    pub(crate) size: u64,
    pub(crate) modified: Option<SystemTime>,
    pub(crate) identity: Option<LocalIdentity>,
}

fn nanos(time: Option<SystemTime>) -> Option<u64> {
    time.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos() as u64)
}

fn from_nanos(ns: Option<u64>) -> Option<SystemTime> {
    let ns = ns?;
    let duration = Duration::new(ns / 1_000_000_000, (ns % 1_000_000_000) as u32);
    UNIX_EPOCH.checked_add(duration)
}

#[cfg(windows)]
fn capture_identity(path: &Path) -> Option<LocalIdentity> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle,
    };
    // Request attributes only: no content read, no write/delete access.
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is live and the output record is a valid writable
    // local; the call only queries metadata, never reads file contents.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return None;
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    let created = (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
        | u64::from(info.ftCreationTime.dwLowDateTime);
    Some(LocalIdentity {
        volume: info.dwVolumeSerialNumber,
        index,
        created,
    })
}

#[cfg(not(windows))]
fn capture_identity(_path: &Path) -> Option<LocalIdentity> {
    None
}

impl ObjectStamp {
    /// Basic snapshot from scanned metadata. Identity is only attached when
    /// a background probe validates the live object.
    pub fn from_entry(entry: &Entry) -> Self {
        Self {
            is_dir: entry.is_dir,
            size: if entry.is_dir { 0 } else { entry.size },
            modified: entry.modified,
            identity: None,
        }
    }

    /// Read the current local object state. Only metadata is read; a file is
    /// opened with attribute access to obtain its local handle identity.
    /// Returns None for missing, unreadable, or linked/reparse objects.
    pub fn probe(path: &Path) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        if crate::scan::is_link(&meta) {
            return None;
        }
        let is_dir = meta.is_dir();
        let size = if is_dir { 0 } else { meta.len() };
        let modified = meta.modified().ok();
        let identity = if is_dir { None } else { capture_identity(path) };
        Some(Self {
            is_dir,
            size,
            modified,
            identity,
        })
    }

    /// Whether this snapshot still describes the same scanned entry. Type,
    /// exact file size and exact modification time must match; directories
    /// ignore the subtree size because it is not part of file metadata.
    pub fn still_matches_entry(&self, entry: &Entry) -> bool {
        if self.is_dir != entry.is_dir {
            return false;
        }
        if self.is_dir {
            // Synthetic/legacy directory entries without a timestamp stay
            // compatible; real scanned directories carry exact time evidence.
            match (self.modified, entry.modified) {
                (_, None) => true,
                (Some(left), Some(right)) => left == right,
                (None, Some(_)) => false,
            }
        } else {
            if entry.modified.is_none() || self.size != entry.size {
                return false;
            }
            self.modified == entry.modified
        }
    }

    /// Compare two snapshots. Basic type/size/time must match; if both carry
    /// a local handle identity it must match too. A legacy snapshot without
    /// identity can only prove the basic metadata, which is the stated
    /// boundary for old records; a new record whose stored identity is
    /// missing on the live side is conservatively treated as changed.
    pub fn agrees(&self, other: &Self) -> bool {
        if self.is_dir != other.is_dir {
            return false;
        }
        if self.modified.is_none() || other.modified.is_none() || self.modified != other.modified {
            return false;
        }
        if !self.is_dir && self.size != other.size {
            return false;
        }
        match (&self.identity, &other.identity) {
            (Some(left), Some(right)) => left == right,
            (Some(_), None) => false,
            (None, _) => true,
        }
    }

    /// Validate that the live object still matches this saved snapshot and
    /// the scanned entry being projected/restored. Runs on background threads
    /// because it probes filesystem metadata.
    pub fn matches_live(&self, entry: &Entry) -> bool {
        let Some(live) = Self::probe(&entry.path) else {
            return false;
        };
        self.agrees(&live) && live.still_matches_entry(entry)
    }

    /// Check that a live probe taken when an answer was accepted still
    /// matches both the snapshot taken when the request was dispatched and
    /// the entry being assigned to the answer.
    pub(crate) fn still_current(&self, entry: &Entry, live: Option<&Self>) -> bool {
        let Some(live) = live else {
            return false;
        };
        self.agrees(live) && live.still_matches_entry(entry)
    }

    pub(crate) fn is_file(&self) -> bool {
        !self.is_dir
    }

    #[allow(dead_code)]
    pub(crate) fn identity(&self) -> Option<&LocalIdentity> {
        self.identity.as_ref()
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut value = json!({
            "is_dir": self.is_dir,
            "size": self.size,
            "modified_ns": nanos(self.modified),
        });
        if let Some(identity) = &self.identity {
            value["identity"] = json!({
                "volume": identity.volume,
                "index": identity.index,
                "created": identity.created,
            });
        }
        value
    }

    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        let is_dir = value["is_dir"].as_bool()?;
        let size = value["size"].as_u64()?;
        let modified = match value.get("modified_ns") {
            None | Some(Value::Null) => None,
            Some(value) => Some(from_nanos(Some(value.as_u64()?))?),
        };
        let identity = match value.get("identity") {
            None | Some(Value::Null) => None,
            Some(value) => Some(LocalIdentity {
                volume: u32::try_from(value["volume"].as_u64()?).ok()?,
                index: value["index"].as_u64()?,
                created: value["created"].as_u64()?,
            }),
        };
        Some(Self {
            is_dir,
            size,
            modified,
            identity,
        })
    }
}
