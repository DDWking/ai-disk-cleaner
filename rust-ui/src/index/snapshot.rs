//! A short-lived directory summary, never a source of paths for file operations.
use super::{Facts, Index, MAX_NAMES, MAX_TOTALS, Total, journal::Cursor};
use crate::insight::FACTS_SIZE;
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

mod growth;

const MAGIC: &[u8; 8] = b"DSHIDX\0\x06";
const TTL: u64 = 30 * 60;
const TOTAL_BYTES: usize = 3 * 8 + FACTS_SIZE;
const ROW_BYTES: usize = 6 + TOTAL_BYTES;
const MAX_FILE: usize = 192 + MAX_TOTALS * ROW_BYTES + MAX_NAMES * 2;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Volume {
    guid: [u8; 36],
    serial: u32,
}

/// Only a successfully decoded drive snapshot can grant a refresh ticket.
/// Keep a small fingerprint, not the whole directory index, on each page.
#[derive(Debug, Clone)]
pub struct RefreshTarget {
    root: PathBuf,
    stamp: Stamp,
    checksum: u32,
}

impl RefreshTarget {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn current(&self) -> bool {
        Stamp::capture(&self.root).is_some_and(|now| self.stamp.same_volume(now))
    }

    fn unchanged(&self, path: &Path) -> bool {
        use std::io::{Seek, SeekFrom};
        let Ok(mut file) = File::open(path) else {
            return false;
        };
        let mut tail = [0; 4];
        file.seek(SeekFrom::End(-4)).is_ok()
            && file.read_exact(&mut tail).is_ok()
            && u32::from_le_bytes(tail) == self.checksum
    }

    pub(crate) fn replace(&self, index: &Index, cancel: &AtomicBool) -> io::Result<bool> {
        let (Some(stamp), Some(path)) = (index.snapshot, location(&self.root)) else {
            return Ok(false);
        };
        if self.root != index.root
            || !self.stamp.same_volume(stamp)
            || !Stamp::capture(&self.root).is_some_and(|now| stamp.valid(now))
            || cancel.load(Ordering::Acquire)
        {
            return Ok(false);
        }
        let bytes = index.encode(stamp).ok_or(io::ErrorKind::InvalidData)?;
        // Writing and flushing a large temporary file should not delay a foreground F5.
        stage(&path, &bytes, |temp| {
            let _gate = crate::scan::SNAPSHOT_GATE
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if !self.current() || !self.unchanged(&path) || cancel.load(Ordering::Acquire) {
                return Ok(false);
            }
            fs::rename(temp, &path)?;
            Ok(true)
        })
    }
}

/// A snapshot records the scan privilege as well as the volume and time. Folders
/// skipped by a standard user must not survive a later elevated launch.
#[derive(Debug, Copy, Clone)]
pub(super) struct Stamp {
    volume: Volume,
    time: u64,
    admin: bool,
}

impl Stamp {
    pub(super) fn capture(root: &Path) -> Option<Self> {
        let letter = letter(root)?;
        Some(Self {
            volume: volume(root, letter)?,
            time: SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs(),
            admin: is_admin(),
        })
    }
    fn same_volume(self, now: Self) -> bool {
        self.volume == now.volume && self.admin == now.admin && self.time <= now.time
    }
    pub(super) fn valid(self, now: Self) -> bool {
        self.same_volume(now) && now.time - self.time < TTL
    }
}

#[cfg(windows)]
pub(super) fn identity(root: &Path) -> Option<([u8; 36], u32)> {
    let v = volume(root, letter(root)?)?;
    Some((v.guid, v.serial))
}

#[cfg(windows)]
fn is_admin() -> bool {
    crate::shell::is_admin()
}

#[cfg(not(windows))]
fn is_admin() -> bool {
    false
}

fn letter(root: &Path) -> Option<u8> {
    match root.as_os_str().as_encoded_bytes() {
        [ch, b':', b'\\' | b'/'] if ch.is_ascii_alphabetic() => Some(ch.to_ascii_uppercase()),
        _ => None,
    }
}

#[cfg(windows)]
fn volume(root: &Path, letter: u8) -> Option<Volume> {
    use std::{
        fs::OpenOptions,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        ptr::null_mut,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        GetDriveTypeW, GetFinalPathNameByHandleW, GetVolumeInformationByHandleW, VOLUME_NAME_GUID,
    };
    let path = [u16::from(letter), 58, 92, 0];
    // SAFETY: path is a terminated UTF-16 drive root.
    if !matches!(unsafe { GetDriveTypeW(path.as_ptr()) }, 2 | 3) {
        return None;
    }
    let dir = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root)
        .ok()?;
    let mut serial = 0;
    let mut name = [0u16; 64];
    // SAFETY: both queries use the same live handle; the output buffers are
    // valid for the advertised sizes, and unused optional outputs are null.
    let len = unsafe {
        if GetVolumeInformationByHandleW(
            dir.as_raw_handle(),
            null_mut(),
            0,
            &mut serial,
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        ) == 0
        {
            return None;
        }
        GetFinalPathNameByHandleW(
            dir.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            VOLUME_NAME_GUID,
        )
    };
    // Exclude SUBST aliases: their final path contains a directory after the GUID.
    let text = String::from_utf16(name.get(..len as usize)?).ok()?;
    let guid = text
        .strip_prefix(r"\\?\Volume{")?
        .strip_suffix(r"}\")?
        .as_bytes()
        .try_into()
        .ok()?;
    Some(Volume { guid, serial })
}

#[cfg(not(windows))]
fn volume(_: &Path, _: u8) -> Option<Volume> {
    None
}

fn location(root: &Path) -> Option<PathBuf> {
    let drive = char::from(letter(root)?);
    let dir = env::var_os("DASHAOHUO_CONFIG_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("LOCALAPPDATA")
                .filter(|s| !s.is_empty())
                .map(|s| PathBuf::from(s).join("DashaoHuo"))
        })?;
    Some(dir.join("rust-index").join(format!("{drive}.bin")))
}

impl Index {
    pub fn restore(root: &Path) -> Option<Self> {
        Self::restore_with_target(root).map(|(index, _)| index)
    }

    pub(crate) fn restore_with_target(root: &Path) -> Option<(Self, RefreshTarget)> {
        Self::load(root, false)
    }

    // Stale indexes require verified journal replay before any reuse.
    pub(crate) fn load(root: &Path, allow_stale: bool) -> Option<(Self, RefreshTarget)> {
        let now = Stamp::capture(root)?;
        let path = location(root)?;
        let file = File::open(&path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE as u64 {
            return None;
        }
        let mut data = Vec::with_capacity(meta.len() as usize);
        file.take(MAX_FILE as u64 + 1).read_to_end(&mut data).ok()?;
        let index = Self::decode(&data, root, now, allow_stale)?;
        let checksum = u32::from_le_bytes(*data.last_chunk::<4>()?);
        let target = RefreshTarget {
            root: root.to_owned(),
            stamp: index.snapshot?,
            checksum,
        };
        Some((index, target))
    }

    pub fn persist(&self) -> io::Result<()> {
        let (Some(stamp), Some(path)) = (self.snapshot, location(&self.root)) else {
            return Ok(());
        };
        if !Stamp::capture(&self.root).is_some_and(|now| stamp.valid(now)) {
            return Ok(());
        }
        let bytes = self.encode(stamp).ok_or(io::ErrorKind::InvalidData)?;
        publish(&path, &bytes)
    }

    pub fn forget(root: &Path) -> io::Result<()> {
        let Some(path) = location(root) else {
            return Ok(());
        };
        match fs::remove_file(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    fn encode(&self, stamp: Stamp) -> Option<Vec<u8>> {
        if !self.dirty.is_empty() || self.directories() + 1 != self.totals.len() {
            return None;
        }
        let cursor = self.cursor().filter(|_| !self.truncated);
        if cursor.is_some_and(|c| {
            c.volume_guid != stamp.volume.guid
                || c.volume_serial != stamp.volume.serial
                || c.id == 0
                || c.next < 0
        }) {
            return None;
        }
        // ID order lets the reader validate every parent before inserting a child.
        let mut rows = vec![None; self.totals.len()];
        for ((parent, name), &id) in &self.children {
            *rows.get_mut(id)? = Some((*parent, name));
        }
        let mut data =
            Vec::with_capacity(128 + self.directories() * ROW_BYTES + self.name_bytes * 2);
        data.extend_from_slice(MAGIC);
        data.push(u8::from(stamp.admin));
        data.extend_from_slice(&stamp.volume.guid);
        data.extend_from_slice(&stamp.volume.serial.to_le_bytes());
        data.extend_from_slice(&stamp.time.to_le_bytes());
        data.extend_from_slice(&(self.directories() as u32).to_le_bytes());
        data.push(u8::from(self.truncated));
        data.extend_from_slice(&cursor.map_or(0, |c| c.id).to_le_bytes());
        data.extend_from_slice(&cursor.map_or(0, |c| c.next).to_le_bytes());
        write_total(&mut data, self.totals[0]);
        for (id, row) in rows.into_iter().enumerate().skip(1) {
            let (parent, name) = row?;
            data.extend_from_slice(&(parent as u32).to_le_bytes());
            write_total(&mut data, self.totals[id]);
            #[cfg(windows)]
            let units = std::os::windows::ffi::OsStrExt::encode_wide(name.as_os_str());
            #[cfg(not(windows))]
            let units = name.to_str()?.encode_utf16();
            let len = data.len();
            data.extend_from_slice(&[0, 0]);
            data.extend(units.flat_map(u16::to_le_bytes));
            let count = (data.len() - len - 2) / 2;
            if !(1..=255).contains(&count) {
                return None;
            }
            data[len..len + 2].copy_from_slice(&(count as u16).to_le_bytes());
        }
        data.extend_from_slice(&crc32fast::hash(&data).to_le_bytes());
        Some(data)
    }

    fn decode(bytes: &[u8], root: &Path, now: Stamp, allow_stale: bool) -> Option<Self> {
        if bytes.len() > MAX_FILE {
            return None;
        }
        let (mut data, check) = bytes.split_last_chunk::<4>()?;
        if crc32fast::hash(data) != u32::from_le_bytes(*check) {
            return None;
        }
        data = data.strip_prefix(MAGIC)?;
        let admin = match take::<1>(&mut data)?[0] {
            0 => false,
            1 => true,
            _ => return None,
        };
        let stamp = Stamp {
            volume: Volume {
                guid: take(&mut data)?,
                serial: u32::from_le_bytes(take(&mut data)?),
            },
            time: u64::from_le_bytes(take(&mut data)?),
            admin,
        };
        if !stamp.same_volume(now) {
            return None;
        }
        let count = u32::from_le_bytes(take(&mut data)?) as usize;
        let truncated = match take::<1>(&mut data)?[0] {
            0 => false,
            1 => true,
            _ => return None,
        };
        let id = u64::from_le_bytes(take(&mut data)?);
        let next = i64::from_le_bytes(take(&mut data)?);
        let cursor = match (id, next) {
            (0, 0) => None,
            (1.., 0..) if !truncated => Some(Cursor {
                id,
                next,
                volume_guid: stamp.volume.guid,
                volume_serial: stamp.volume.serial,
            }),
            _ => return None,
        };
        if !(stamp.valid(now) || allow_stale && cursor.is_some()) {
            return None;
        }
        if count >= MAX_TOTALS || count * (ROW_BYTES + 2) + TOTAL_BYTES > data.len() {
            return None;
        }
        let mut index = Self::empty(root, Some(stamp));
        index.set_cursor(cursor);
        index.truncated = truncated;
        index.set(0, total(&mut data)?);
        for id in 1..=count {
            let parent = u32::from_le_bytes(take(&mut data)?) as usize;
            let size = total(&mut data)?;
            let n = u16::from_le_bytes(take(&mut data)?) as usize;
            if parent >= id || !(1..=255).contains(&n) {
                return None;
            }
            let mut units = [0u16; 255];
            for unit in &mut units[..n] {
                *unit = u16::from_le_bytes(take(&mut data)?);
                if matches!(*unit, 0 | 47 | 58 | 92) {
                    return None;
                }
            }
            let units = &units[..n];
            if units == [46] || units == [46, 46] {
                return None;
            }
            #[cfg(windows)]
            let name = <OsString as std::os::windows::ffi::OsStringExt>::from_wide(units);
            #[cfg(not(windows))]
            let name = OsString::from(String::from_utf16(units).ok()?);
            index.insert(parent, name)?;
            if index.directories() != id {
                return None;
            }
            index.set(id, size);
        }
        data.is_empty().then_some(index)
    }
}

fn take<const N: usize>(data: &mut &[u8]) -> Option<[u8; N]> {
    let (head, tail) = data.split_first_chunk::<N>()?;
    *data = tail;
    Some(*head)
}

fn write_total(data: &mut Vec<u8>, total: Total) {
    data.extend_from_slice(&total.bytes.to_le_bytes());
    data.extend_from_slice(&total.skipped.to_le_bytes());
    data.extend_from_slice(&total.modified.to_le_bytes());
    data.extend_from_slice(&total.facts.to_bytes());
}

fn total(data: &mut &[u8]) -> Option<Total> {
    Some(Total {
        bytes: u64::from_le_bytes(take(data)?),
        skipped: u64::from_le_bytes(take(data)?),
        modified: u64::from_le_bytes(take(data)?),
        facts: Facts::from_bytes(take(data)?),
    })
}

fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, bytes, |temp| {
        fs::rename(temp, path)?;
        Ok(true)
    })
    .map(|_| ())
}

fn stage(
    path: &Path,
    bytes: &[u8],
    commit: impl FnOnce(&Path) -> io::Result<bool>,
) -> io::Result<bool> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let temp = dir.join(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = File::create_new(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        commit(&temp)
    })();
    if !matches!(result, Ok(true)) {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: Stamp = Stamp {
        volume: Volume {
            guid: [b'0'; 36],
            serial: 7,
        },
        time: 5000,
        admin: false,
    };
    const CURSOR: Cursor = Cursor {
        id: 11,
        next: 100,
        volume_guid: [b'0'; 36],
        volume_serial: 7,
    };

    #[test]
    fn stale_refresh_cannot_resurrect_a_forgotten_snapshot_or_replace_a_newer_one() {
        let dir = env::temp_dir().join(format!("snapshot-refresh-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("X.bin");
        let mut first = Index::empty(Path::new("sample"), Some(STAMP));
        first.set_cursor(Some(CURSOR));
        let bytes = first.encode(STAMP).unwrap();
        let target = RefreshTarget {
            root: first.root.clone(),
            stamp: STAMP,
            checksum: u32::from_le_bytes(*bytes.last_chunk::<4>().unwrap()),
        };
        publish(&path, &bytes).unwrap();
        assert!(target.unchanged(&path));
        let newer = first
            .encode(Stamp {
                time: STAMP.time + 1,
                ..STAMP
            })
            .unwrap();
        let committed = stage(&path, &bytes, |_| {
            publish(&path, &newer)?;
            Ok(target.unchanged(&path))
        })
        .unwrap();
        assert!(!committed);
        assert_eq!(fs::read(&path).unwrap(), newer);
        fs::remove_file(&path).unwrap();
        assert!(!target.unchanged(&path));
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn replace_and_reload_nested_summary_from_isolated_file() {
        let dir = env::temp_dir().join(format!("rust-snapshot-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("sample.bin");
        let root = Path::new("sample");
        let mut index = Index::empty(root, Some(STAMP));
        index.set_cursor(Some(CURSOR));
        let a = index.insert(0, "照片".into()).unwrap();
        publish(&file, &index.encode(STAMP).unwrap()).unwrap();
        let b = index.insert(a, "summer".into()).unwrap();
        let mut total = Total {
            bytes: 30_000_000_000,
            skipped: 4,
            modified: super::super::ticks(Some(UNIX_EPOCH)),
            ..Total::default()
        };
        total
            .facts
            .observe("Cargo.toml".as_ref(), false, Some(UNIX_EPOCH));
        assert_ne!(total.facts, Facts::default());
        index.set(b, total);
        publish(&file, &index.encode(STAMP).unwrap()).unwrap();
        let bytes = fs::read(&file).unwrap();
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
        let rebuilt = Index::decode(&bytes, root, STAMP, false).unwrap();
        assert_eq!(rebuilt.cursor(), Some(CURSOR));
        assert_eq!(rebuilt.get(&root.join("照片/夏天")), None);
        assert_eq!(rebuilt.get(&root.join("照片/summer")), Some(total));
    }

    #[test]
    fn rejects_changed_volume_stale_time_torn_data_and_invalid_parent() {
        let root = Path::new("sample");
        let mut index = Index::empty(root, Some(STAMP));
        index.set_cursor(Some(CURSOR));
        index.insert(0, "folder".into()).unwrap();
        let mut bytes = index.encode(STAMP).unwrap();
        for now in [
            Stamp {
                volume: Volume {
                    serial: 8,
                    ..STAMP.volume
                },
                ..STAMP
            },
            Stamp {
                admin: true,
                ..STAMP
            },
        ] {
            assert!(Index::decode(&bytes, root, now, true).is_none());
        }
        // Age alone does not invalidate a checkpoint; the USN reader verifies
        // that the journal still covers its cursor before reusing any totals.
        let later = Stamp {
            time: STAMP.time + TTL,
            ..STAMP
        };
        assert!(Index::decode(&bytes, root, later, false).is_none());
        assert!(Index::decode(&bytes, root, later, true).is_some());
        index.set_cursor(Some(Cursor {
            volume_serial: 8,
            ..CURSOR
        }));
        assert!(index.encode(STAMP).is_none());
        index.set_cursor(None);
        let ordinary = index.encode(STAMP).unwrap();
        assert!(Index::decode(&ordinary, root, STAMP, false).is_some());
        assert!(Index::decode(&ordinary, root, later, true).is_none());
        index.set_cursor(Some(CURSOR));
        index.truncated = true;
        let partial = Index::decode(&index.encode(STAMP).unwrap(), root, STAMP, false).unwrap();
        assert!(!partial.is_complete() && partial.cursor().is_none());
        for len in 0..bytes.len() {
            assert!(Index::decode(&bytes[..len], root, STAMP, false).is_none());
        }
        let mut old = bytes.clone();
        old[7] = 2; // Old snapshots have no directory evidence.
        let end = old.len() - 4;
        let crc = crc32fast::hash(&old[..end]);
        old[end..].copy_from_slice(&crc.to_le_bytes());
        assert!(Index::decode(&old, root, STAMP, false).is_none());
        bytes[78 + TOTAL_BYTES] = 1; // First directory references itself, not the root.
        assert!(Index::decode(&bytes, root, STAMP, false).is_none());
        bytes.truncate(bytes.len() - 4);
        bytes.extend_from_slice(&crc32fast::hash(&bytes).to_le_bytes());
        assert!(Index::decode(&bytes, root, STAMP, false).is_none());
    }
}
