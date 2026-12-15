//! Reuse one directory buffer per worker. Only folder names leave the worker.
use super::{Job, ResultPart, Total};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    io,
    mem::offset_of,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
};
use windows_sys::Win32::{
    Foundation::ERROR_NO_MORE_FILES,
    Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FileFullDirectoryInfo, GetFileInformationByHandleEx,
    },
};

const NAME: usize = offset_of!(FILE_FULL_DIR_INFO, FileName);
const BUFFER: usize = 32 * 1024;
pub(super) struct Reader(Box<[u64]>);

fn u32_at(buf: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(pos..pos + 4)?.try_into().ok()?))
}

struct Record<'a> {
    next: usize,
    attrs: u32,
    bytes: u64,
    modified: u64,
    name: &'a [u8],
}
fn record(buf: &[u8]) -> Option<Record<'_>> {
    let next = u32_at(buf, 0)? as usize;
    let len = u32_at(buf, offset_of!(FILE_FULL_DIR_INFO, FileNameLength))? as usize;
    let end = NAME.checked_add(len)?;
    if len == 0
        || !len.is_multiple_of(2)
        || (next != 0
            && (next < end || !next.is_multiple_of(8) || buf.len().checked_sub(next)? < NAME + 2))
    {
        return None;
    }
    let size = offset_of!(FILE_FULL_DIR_INFO, EndOfFile);
    let write_time = offset_of!(FILE_FULL_DIR_INFO, LastWriteTime);
    let bytes = i64::from_le_bytes(buf.get(size..size + 8)?.try_into().ok()?)
        .try_into()
        .ok()?;
    Some(Record {
        next,
        attrs: u32_at(buf, offset_of!(FILE_FULL_DIR_INFO, FileAttributes))?,
        bytes,
        modified: u64::from_le_bytes(buf.get(write_time..write_time + 8)?.try_into().ok()?),
        name: buf.get(NAME..end)?,
    })
}

use crate::scan::Diagnostics;
impl Reader {
    pub(super) fn new() -> Self {
        Self(vec![0u64; BUFFER / 8].into_boxed_slice())
    }

    // False means retry through the portable reader. After reporting even one
    // chunk we can only mark a partial read, never double count a directory.
    pub(super) fn read(
        &mut self,
        job: &Job,
        stop: &AtomicBool,
        tx: &SyncSender<ResultPart>,
    ) -> bool {
        if stop.load(Ordering::Relaxed) {
            return true;
        }
        let Ok(dir) = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&job.1)
        else {
            return false;
        };
        let Ok(meta) = dir.metadata() else {
            return false;
        };
        if !meta.is_dir() || super::is_link(&meta) {
            let _ = tx.send(ResultPart::Complete(
                job.0,
                Total {
                    bytes: 0,
                    skipped: 1,
                    ..Total::default()
                },
                0,
                Diagnostics {
                    links: u64::from(super::is_link(&meta)),
                    path: u64::from(!super::is_link(&meta)),
                    ..Default::default()
                },
            ));
            return true;
        }
        self.read_batches(job, stop, tx, |buffer| {
            // SAFETY: dir is live, buffer is aligned and exactly size_of_val(buffer) bytes long.
            let ok = unsafe {
                GetFileInformationByHandleEx(
                    dir.as_raw_handle(),
                    FileFullDirectoryInfo,
                    buffer.as_mut_ptr().cast(),
                    std::mem::size_of_val(buffer) as u32,
                )
            };
            if ok != 0 {
                return Ok(true);
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                Ok(false)
            } else {
                Err(err)
            }
        })
    }

    fn read_batches(
        &mut self,
        job: &Job,
        stop: &AtomicBool,
        tx: &SyncSender<ResultPart>,
        mut fill: impl FnMut(&mut [u64]) -> io::Result<bool>,
    ) -> bool {
        let mut visited = 0;
        let mut sum = Total::default();
        let mut diagnostics = Diagnostics::default();
        let mut children = Vec::new();
        let mut sent = false;
        'batch: loop {
            if stop.load(Ordering::Relaxed) {
                return true;
            }
            let result = fill(&mut self.0);
            if stop.load(Ordering::Relaxed) {
                return true;
            }
            match result {
                Ok(true) => (),
                Ok(false) => break,
                Err(_) if !sent => return false,
                Err(err) => {
                    diagnostics.record_error(&err);
                    sum.skipped += 1;
                    break;
                }
            }
            // SAFETY: the allocation is initialized and not written during parsing.
            let mut buf =
                unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast::<u8>(), BUFFER) };
            loop {
                if stop.load(Ordering::Relaxed) {
                    return true;
                }
                let Some(row) = record(buf) else {
                    if !sent {
                        return false;
                    }
                    diagnostics.read += 1;
                    sum.skipped += 1;
                    break 'batch;
                };
                if row.name != b".\0" && row.name != b".\0.\0" {
                    visited += 1;
                    if row.attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        diagnostics.links += 1;
                        sum.skipped += 1;
                    } else {
                        // SAFETY: the record and NAME are aligned to u16, and length is even.
                        let units = unsafe {
                            std::slice::from_raw_parts(
                                row.name.as_ptr().cast::<u16>(),
                                row.name.len() / 2,
                            )
                        };
                        if units.iter().any(|c| matches!(*c, 0 | 47 | 58 | 92)) {
                            diagnostics.path += 1;
                            sum.skipped += 1;
                        } else {
                            let name = OsString::from_wide(units);
                            let is_dir = row.attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
                            sum.facts
                                .observe(&name, is_dir, crate::index::timestamp(row.modified));
                            if is_dir {
                                children.push((name, row.modified));
                            } else {
                                sum.bytes = sum.bytes.saturating_add(row.bytes);
                            }
                        }
                        if children.len() == 128 {
                            if tx
                                .send(ResultPart::Children(
                                    job.clone(),
                                    std::mem::take(&mut children),
                                ))
                                .is_err()
                            {
                                return true;
                            }
                            sent = true;
                        }
                    }
                    if visited == 4096 {
                        if tx.send(ResultPart::Progress(visited)).is_err() {
                            return true;
                        }
                        visited = 0;
                        sent = true;
                    }
                }
                if row.next == 0 {
                    break;
                }
                buf = &buf[row.next..];
            }
        }
        if !children.is_empty() {
            let _ = tx.send(ResultPart::Children(job.clone(), children));
        }
        let _ = tx.send(ResultPart::Complete(job.0, sum, visited, diagnostics));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    // Inject one short directory record per read so we can fail or cancel
    // an enumeration at exact boundaries without depending on filesystem timing.
    fn item(buf: &mut [u64], attrs: u32, name: u16) {
        let mut bytes = [0u8; 80];
        let flags = offset_of!(FILE_FULL_DIR_INFO, FileAttributes);
        bytes[flags..flags + 4].copy_from_slice(&attrs.to_le_bytes());
        bytes[offset_of!(FILE_FULL_DIR_INFO, FileNameLength)] = 2;
        bytes[NAME..NAME + 2].copy_from_slice(&name.to_le_bytes());
        bytes[offset_of!(FILE_FULL_DIR_INFO, EndOfFile)] = 3;
        for (word, chunk) in buf.iter_mut().zip(bytes.as_chunks::<8>().0) {
            *word = u64::from_ne_bytes(*chunk);
        }
    }

    #[test]
    fn failure_retries_only_before_publishing_any_children_or_progress() {
        let job = (3, "root".into(), None);
        let stop = AtomicBool::new(false);
        for (count, attrs) in [
            (127, FILE_ATTRIBUTE_DIRECTORY),
            (129, FILE_ATTRIBUTE_DIRECTORY),
            (4097, 0),
        ] {
            let (tx, rx) = mpsc::sync_channel(8);
            let mut n = 0;
            let handled = Reader::new().read_batches(&job, &stop, &tx, |buf| {
                if n == count {
                    return Err(io::Error::other("interrupted directory read"));
                }
                item(buf, attrs, 0x4e00 + n);
                n += 1;
                Ok(true)
            });
            if count == 127 {
                assert!(!handled && rx.try_recv().is_err());
                continue;
            }
            assert!(handled);
            if attrs == FILE_ATTRIBUTE_DIRECTORY {
                for expected in [128, 1] {
                    assert!(
                        matches!(rx.try_recv(), Ok(ResultPart::Children(_, names)) if names.len() == expected)
                    );
                }
            } else {
                assert!(matches!(rx.try_recv(), Ok(ResultPart::Progress(4096))));
            }
            let Ok(ResultPart::Complete(3, total, remainder, diagnostics)) = rx.try_recv() else {
                panic!("expected a single partial result");
            };
            assert_eq!(total.skipped, 1);
            assert_eq!(diagnostics.read, 1);
            assert_eq!(total.bytes, if attrs == 0 { 3 * 4097 } else { 0 });
            assert_eq!(remainder, u64::from(count) % 4096);
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn reparse_points_and_invalid_child_names_are_not_enqueued() {
        let (tx, rx) = mpsc::sync_channel(4);
        let mut rows = [
            (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT, 65),
            (FILE_ATTRIBUTE_REPARSE_POINT, 66),
            (FILE_ATTRIBUTE_DIRECTORY, 92),
            (FILE_ATTRIBUTE_DIRECTORY, 0),
            (FILE_ATTRIBUTE_DIRECTORY, 46),
            (0, 67),
        ]
        .into_iter();
        assert!(Reader::new().read_batches(
            &(1, "root".into(), None),
            &AtomicBool::new(false),
            &tx,
            |buf| {
                let Some((attrs, name)) = rows.next() else {
                    return Ok(false);
                };
                item(buf, attrs, name);
                Ok(true)
            }
        ));
        assert!(matches!(
            rx.try_recv(),
            Ok(ResultPart::Complete(
                1,
                Total {
                    bytes: 3,
                    skipped: 4,
                    ..
                },
                5,
                Diagnostics {
                    links: 2,
                    path: 2,
                    ..
                }
            ))
        ));
    }

    #[test]
    fn cancel_during_read_discards_unpublished_children() {
        let (tx, rx) = mpsc::sync_channel(4);
        let stop = AtomicBool::new(false);
        let mut calls = 0;
        assert!(
            Reader::new().read_batches(&(0, "root".into(), None), &stop, &tx, |buf| {
                calls += 1;
                item(buf, FILE_ATTRIBUTE_DIRECTORY, 65);
                if calls == 2 {
                    stop.store(true, Ordering::Relaxed);
                }
                Ok(true)
            })
        );
        assert_eq!(calls, 2);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn reject_misaligned_overlapping_or_out_of_range_records() {
        let mut buffer = [0u8; 160];
        let length = offset_of!(FILE_FULL_DIR_INFO, FileNameLength);
        buffer[length] = 4;
        buffer[..4].copy_from_slice(&80u32.to_le_bytes());
        assert_eq!(record(&buffer).unwrap().name.len(), 4);
        for next in [1u32, 64, 81, 96, 160, 168, u32::MAX] {
            buffer[..4].copy_from_slice(&next.to_le_bytes());
            assert!(record(&buffer).is_none());
        }
        buffer[..4].fill(0);
        for n in [0u8, 3, 100] {
            buffer[length] = n;
            assert!(record(&buffer).is_none());
        }
        buffer[length..length + 4].copy_from_slice(&(u32::MAX - 1).to_le_bytes());
        assert!(record(&buffer).is_none());
        buffer[length..length + 4].copy_from_slice(&2u32.to_le_bytes());
        let size = offset_of!(FILE_FULL_DIR_INFO, EndOfFile);
        buffer[size..size + 8].fill(0xff);
        assert!(record(&buffer).is_none());
    }
}
