//! Read a bounded prefix of the existing NTFS journal. Never create, resize,
//! reset or advance the system journal. An incomplete answer is not a delta.
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cursor {
    pub id: u64,
    pub next: i64,
    pub volume_guid: [u8; 36],
    pub volume_serial: u32,
}

#[derive(Default)]
pub(crate) struct Changes {
    pub parents: Vec<PathBuf>,
    pub replaced: Vec<PathBuf>,
}

#[cfg(not(windows))]
pub(crate) fn capture(_: &Path) -> Option<Cursor> {
    None
}

#[cfg(not(windows))]
pub(crate) fn changes(_: &Path, _: Cursor, _: Cursor, _: &AtomicBool) -> Option<Changes> {
    None
}

#[cfg(windows)]
pub(crate) use ntfs::{capture, changes};

#[cfg(windows)]
mod ntfs {
    use super::*;
    use std::{
        collections::{BTreeSet, HashSet},
        ffi::OsString,
        fs::File,
        os::windows::{
            ffi::OsStringExt,
            io::{AsRawHandle, FromRawHandle},
        },
        path::Component,
        ptr::{null, null_mut},
        sync::atomic::Ordering,
    };
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_DESCRIPTOR,
            FILE_ID_DESCRIPTOR_0, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FileIdType, GetFileInformationByHandle, GetFinalPathNameByHandleW,
            OpenFileById, VOLUME_NAME_NONE,
        },
        System::{
            IO::DeviceIoControl,
            Ioctl::{
                FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, READ_USN_JOURNAL_DATA_V0,
                USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V2, USN_REASON_FILE_CREATE,
                USN_REASON_FILE_DELETE, USN_REASON_HARD_LINK_CHANGE, USN_REASON_RENAME_NEW_NAME,
            },
        },
    };

    const MAX_RANGE: i64 = 8 * 1024 * 1024;
    const MAX_PARENTS: usize = 2048;
    const MAX_FILES: usize = 8192;
    const ROOT: u64 = 5;
    const NUMBER: u64 = (1 << 48) - 1;

    fn open(root: &Path) -> Option<(File, ([u8; 36], u32))> {
        // Get the GUID from the directory handle used to open the volume.
        // Raw device handles need not support final-path queries.
        let (file, guid) = crate::mft::open_device_with_guid(root).ok()?;
        let volume = crate::index::snapshot::identity(root)?;
        (guid == volume.0).then_some((file, volume))
    }

    fn query(device: &File) -> Option<USN_JOURNAL_DATA_V2> {
        let mut info = USN_JOURNAL_DATA_V2::default();
        let mut returned = 0;
        // SAFETY: synchronous read into an initialized buffer. Only the
        // shared V0 prefix is consumed, even on systems returning V1 or V2.
        let ok = unsafe {
            DeviceIoControl(
                device.as_raw_handle(),
                FSCTL_QUERY_USN_JOURNAL,
                null(),
                0,
                (&raw mut info).cast(),
                size_of::<USN_JOURNAL_DATA_V2>() as u32,
                &mut returned,
                null_mut(),
            )
        };
        (ok != 0
            && returned as usize >= size_of::<USN_JOURNAL_DATA_V0>()
            && info.UsnJournalID != 0
            && info.NextUsn >= info.LowestValidUsn.max(info.FirstUsn).max(0))
        .then_some(info)
    }

    pub(crate) fn capture(root: &Path) -> Option<Cursor> {
        let (device, (volume_guid, volume_serial)) = open(root)?;
        let info = query(&device)?;
        Some(Cursor {
            id: info.UsnJournalID,
            next: info.NextUsn,
            volume_guid,
            volume_serial,
        })
    }

    fn valid(
        data: &USN_JOURNAL_DATA_V2,
        since: Cursor,
        until: Cursor,
        volume: ([u8; 36], u32),
    ) -> bool {
        since.volume_guid == until.volume_guid
            && since.volume_serial == until.volume_serial
            && since.volume_guid == volume.0
            && since.volume_serial == volume.1
            && since.id == until.id
            && since.id == data.UsnJournalID
            && since.next >= data.FirstUsn.max(data.LowestValidUsn).max(0)
            && since.next <= until.next
            && until.next <= data.NextUsn
            && until.next - since.next <= MAX_RANGE
    }

    fn by_id(device: &File, id: u64, directory: bool) -> Option<File> {
        let descriptor = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: FileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 },
        };
        // SAFETY: the descriptor and volume outlive the call. Resolve the
        // link itself; a reparse point must not redirect the metadata check.
        let raw = unsafe {
            OpenFileById(
                device.as_raw_handle(),
                &descriptor,
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: the successful call transferred one owned handle.
        let file = unsafe { File::from_raw_handle(raw) };
        let mut meta = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the output is initialized and writable for the entire call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut meta) } == 0
            || (u64::from(meta.nFileIndexHigh) << 32 | u64::from(meta.nFileIndexLow)) != id
            || (meta.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
            || (directory && meta.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0)
            || (!directory && meta.nNumberOfLinks != 1)
        {
            return None;
        }
        Some(file)
    }

    fn resolve(root: &Path, device: &File, parent: u64) -> Option<PathBuf> {
        if parent & NUMBER == ROOT {
            return Some(root.to_owned());
        }
        let dir = by_id(device, parent, true)?;
        let mut name = vec![0u16; 512];
        loop {
            // SAFETY: name is writable for the supplied count of UTF-16 units.
            let n = unsafe {
                GetFinalPathNameByHandleW(
                    dir.as_raw_handle(),
                    name.as_mut_ptr(),
                    name.len() as u32,
                    VOLUME_NAME_NONE,
                )
            } as usize;
            if n == 0 || n > 32768 {
                return None;
            }
            if n >= name.len() {
                name.resize(n + 1, 0);
                continue;
            }
            let units = name[..n].strip_prefix(&[u16::from(b'\\')])?;
            if units.is_empty() || units.contains(&0) || units.contains(&u16::from(b':')) {
                return None;
            }
            let relative = PathBuf::from(OsString::from_wide(units));
            return relative
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
                .then(|| root.join(relative));
        }
    }

    #[derive(Default)]
    struct Delta {
        parents: HashSet<u64>,
        replaced: HashSet<u64>,
        files: HashSet<u64>,
        deleted: HashSet<u64>,
    }

    fn field<const N: usize>(record: &[u8], offset: usize) -> Option<[u8; N]> {
        record.get(offset..offset + N)?.try_into().ok()
    }

    impl Delta {
        fn consume(&mut self, buffer: &[u8], start: i64, end: i64) -> Option<i64> {
            let next = i64::from_le_bytes(field(buffer, 0)?);
            if next <= start {
                return None;
            }
            let mut bytes = &buffer[8..];
            let mut low = start;
            while !bytes.is_empty() {
                let len = u32::from_le_bytes(field(bytes, 0)?) as usize;
                if len < 60 || !len.is_multiple_of(8) {
                    return None;
                }
                let row = bytes.get(..len)?;
                if u16::from_le_bytes(field(row, 4)?) != 2 {
                    return None;
                }
                let usn = i64::from_le_bytes(field(row, 24)?);
                if usn < low || usn >= next {
                    return None;
                }
                if usn >= end {
                    break;
                }
                low = usn + 1;
                let file = u64::from_le_bytes(field(row, 8)?);
                let parent = u64::from_le_bytes(field(row, 16)?);
                let reason = u32::from_le_bytes(field(row, 40)?);
                let attrs = u32::from_le_bytes(field(row, 52)?);
                let name_len = u16::from_le_bytes(field(row, 56)?) as usize;
                let name_offset = u16::from_le_bytes(field(row, 58)?) as usize;
                if reason & USN_REASON_HARD_LINK_CHANGE != 0
                    || name_len == 0
                    || name_offset < 60
                    || !name_offset.is_multiple_of(2)
                    || !name_len.is_multiple_of(2)
                    || name_offset + name_len > len
                    || file == 0
                    || parent == 0
                {
                    return None;
                }
                // Keep both parent IDs of a move. A deleted directory has no
                // live handle, but its own deletion already dirties its parent.
                self.parents.insert(parent);
                if reason & USN_REASON_FILE_DELETE != 0 {
                    self.deleted.insert(file);
                    self.files.remove(&file);
                } else if attrs & FILE_ATTRIBUTE_DIRECTORY == 0 {
                    self.files.insert(file);
                } else if reason & (USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME) != 0 {
                    self.replaced.insert(file);
                }
                if self.parents.len() > MAX_PARENTS
                    || self.replaced.len() > MAX_PARENTS
                    || self.files.len() > MAX_FILES
                    || self.deleted.len() > MAX_FILES
                {
                    return None;
                }
                bytes = &bytes[len..];
            }
            Some(next)
        }
    }

    pub(crate) fn changes(
        root: &Path,
        since: Cursor,
        until: Cursor,
        cancel: &AtomicBool,
    ) -> Option<Changes> {
        let (device, volume) = open(root)?;
        if cancel.load(Ordering::Acquire) || !valid(&query(&device)?, since, until, volume) {
            return None;
        }
        let mut delta = Delta::default();
        let mut input = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: since.next,
            ReasonMask: u32::MAX,
            UsnJournalID: since.id,
            ..Default::default()
        };
        let mut data = vec![0u8; 64 * 1024];
        while input.StartUsn < until.next {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            let mut n = 0;
            // SAFETY: synchronous, bounded reads only. BytesToWaitFor and
            // Timeout are zero so this never subscribes to future activity.
            if unsafe {
                DeviceIoControl(
                    device.as_raw_handle(),
                    FSCTL_READ_USN_JOURNAL,
                    (&raw const input).cast(),
                    size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                    data.as_mut_ptr().cast(),
                    data.len() as u32,
                    &mut n,
                    null_mut(),
                )
            } == 0
            {
                return None;
            }
            input.StartUsn = delta.consume(data.get(..n as usize)?, input.StartUsn, until.next)?;
        }
        // Data changes on an existing hard link may report only one parent.
        // Verify identity and link count for every still-live changed file.
        for id in delta.files {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            by_id(&device, id, false)?;
        }
        let mut paths = BTreeSet::new();
        for id in delta.parents.difference(&delta.deleted) {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            paths.insert(resolve(root, &device, *id)?);
        }
        // Re-open through the drive letter to catch remounts and wraps while
        // resolving file IDs. Changes after `until` belong to the next pass.
        let mut replaced = Vec::new();
        for id in delta.replaced.difference(&delta.deleted) {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            replaced.push(resolve(root, &device, *id)?);
        }
        let (current, current_volume) = open(root)?;
        valid(&query(&current)?, since, until, current_volume).then(|| Changes {
            parents: paths.into_iter().collect(),
            replaced,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::System::Ioctl::{
            USN_REASON_RENAME_NEW_NAME, USN_REASON_RENAME_OLD_NAME,
        };

        fn row(usn: i64, file: u64, parent: u64, reason: u32) -> [u8; 64] {
            let mut row = [0; 64];
            row[..4].copy_from_slice(&64u32.to_le_bytes());
            row[4..6].copy_from_slice(&2u16.to_le_bytes());
            row[8..16].copy_from_slice(&file.to_le_bytes());
            row[16..24].copy_from_slice(&parent.to_le_bytes());
            row[24..32].copy_from_slice(&usn.to_le_bytes());
            row[40..44].copy_from_slice(&reason.to_le_bytes());
            row[56..58].copy_from_slice(&2u16.to_le_bytes());
            row[58..60].copy_from_slice(&60u16.to_le_bytes());
            row[60] = b'a';
            row
        }

        #[test]
        fn moves_invalidate_both_parents_and_deletes_cover_unresolvable_children() {
            let mut d = Delta::default();
            let mut data = 500i64.to_le_bytes().to_vec();
            data.extend(row(100, 20, 30, USN_REASON_RENAME_OLD_NAME));
            data.extend(row(200, 20, 40, USN_REASON_RENAME_NEW_NAME));
            data.extend(row(300, 30, 50, USN_REASON_FILE_DELETE));
            data.extend(row(400, 21, 60, USN_REASON_HARD_LINK_CHANGE));
            assert_eq!(d.consume(&data, 100, 400), Some(500));
            assert_eq!(d.parents, HashSet::from([30, 40, 50]));
            assert_eq!(d.files, HashSet::from([20]));
            assert_eq!(d.deleted, HashSet::from([30]));
            assert!(d.consume(&data, 100, 500).is_none());
        }

        #[test]
        fn corrupt_or_unsupported_records_and_stalled_reads_are_not_empty_deltas() {
            let mut data = 200i64.to_le_bytes().to_vec();
            data.extend(row(100, 20, 30, 1));
            for len in [0, 6, 9, 71] {
                assert!(Delta::default().consume(&data[..len], 100, 200).is_none());
            }
            assert!(Delta::default().consume(&data, 200, 300).is_none());
            data[12] = 3;
            assert!(Delta::default().consume(&data, 100, 200).is_none());
        }

        #[test]
        fn rollover_or_journal_replacement_invalidates_the_checkpoint() {
            let volume = (*b"12345678-1234-1234-1234-123456789abc", 7);
            let before = Cursor {
                id: 5,
                next: 100,
                volume_guid: volume.0,
                volume_serial: volume.1,
            };
            let after = Cursor {
                id: 5,
                next: 200,
                volume_guid: volume.0,
                volume_serial: volume.1,
            };
            let mut journal = USN_JOURNAL_DATA_V2 {
                UsnJournalID: 5,
                FirstUsn: 100,
                NextUsn: 210,
                ..Default::default()
            };
            assert!(valid(&journal, before, after, volume));
            assert!(!valid(
                &journal,
                before,
                after,
                (*b"87654321-4321-4321-4321-cba987654321", 7)
            ));
            journal.FirstUsn = 101;
            assert!(!valid(&journal, before, after, volume));
            journal.FirstUsn = 100;
            journal.UsnJournalID = 6;
            assert!(!valid(&journal, before, after, volume));
        }
    }
}
