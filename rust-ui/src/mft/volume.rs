//! Read only the valid prefix of the NTFS master file table. Any unsupported
//! layout or short read is a reason to fall back to directory enumeration.
use crate::tr;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    mem::size_of_val,
    ops::Range,
    os::windows::{
        fs::{FileExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_MORE_DATA, GENERIC_READ, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_SEQUENTIAL_SCAN,
        FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdType, GetDriveTypeW, GetFinalPathNameByHandleW,
        GetVolumeInformationByHandleW, OpenFileById, VOLUME_NAME_GUID,
    },
    System::{
        IO::DeviceIoControl,
        Ioctl::{
            FSCTL_GET_NTFS_VOLUME_DATA, FSCTL_GET_RETRIEVAL_POINTERS, NTFS_VOLUME_DATA_BUFFER,
        },
    },
};

mod runlist;

const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

pub(super) struct Volume {
    pub record_size: usize,
    pub len: u64,
    reader: io::Take<Box<dyn Read + Send>>,
}

impl Read for Volume {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, tr!("NTFS 文件表信息不完整"))
}

fn root_letter(root: &Path) -> io::Result<u8> {
    match root.as_os_str().as_encoded_bytes() {
        [drive, b':', b'\\' | b'/'] if drive.is_ascii_alphabetic() => Ok(*drive),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

pub(crate) fn open_device_with_guid(root: &Path) -> io::Result<(File, [u8; 36])> {
    let path = [root_letter(root)? as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: NUL-terminated drive root. Only local removable and fixed disks.
    if !matches!(unsafe { GetDriveTypeW(path.as_ptr()) }, 2 | 3) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let dir = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root)?;
    let mut fs = [0u16; 32];
    // SAFETY: dir stays open; only the file-system name output is requested.
    if unsafe {
        GetVolumeInformationByHandleW(
            dir.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if !fs[..5].iter().copied().eq("NTFS\0".encode_utf16()) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    // A SUBST drive can resolve to a subdirectory. Require a bare GUID root
    // and open that same volume, even if the letter is reassigned meanwhile.
    let mut name = [0u16; 64];
    // SAFETY: name is writable for the advertised number of UTF-16 units.
    let n = unsafe {
        GetFinalPathNameByHandleW(
            dir.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            VOLUME_NAME_GUID,
        )
    } as usize;
    if n == 0 {
        return Err(io::Error::last_os_error());
    }
    let name = name
        .get(..n)
        .and_then(|s| String::from_utf16(s).ok())
        .ok_or_else(invalid)?;
    if !name.starts_with(r"\\?\Volume{") || !name.ends_with(r"}\") || name.len() != 49 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let guid = name.as_bytes()[11..47].try_into().map_err(|_| invalid())?;
    let device = OpenOptions::new()
        .read(true)
        .share_mode(SHARE)
        .open(name.trim_end_matches('\\'))?;
    Ok((device, guid))
}

fn mft_handle(volume: &File, access: u32) -> io::Result<File> {
    let descriptor = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: 0 },
    };
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
    if access == GENERIC_READ {
        flags |= FILE_FLAG_SEQUENTIAL_SCAN;
    }
    // SAFETY: the live volume and initialized FileId descriptor outlive the call.
    let handle = unsafe {
        OpenFileById(
            volume.as_raw_handle(),
            &descriptor,
            access,
            SHARE,
            null(),
            flags,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success OpenFileById transfers a unique, closable file handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn volume_info(device: &File) -> io::Result<NTFS_VOLUME_DATA_BUFFER> {
    let mut info = NTFS_VOLUME_DATA_BUFFER::default();
    let mut returned = 0;
    // SAFETY: the typed output buffer and byte count are valid until this
    // synchronous request returns. The control code takes no input buffer.
    if unsafe {
        DeviceIoControl(
            device.as_raw_handle(),
            FSCTL_GET_NTFS_VOLUME_DATA,
            null(),
            0,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
            &mut returned,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let record_size = info.BytesPerFileRecordSegment as usize;
    let len = u64::try_from(info.MftValidDataLength).map_err(|_| invalid())?;
    if returned as usize != size_of_val(&info)
        || !(512..=65536).contains(&record_size)
        || !record_size.is_power_of_two()
        || !len.is_multiple_of(record_size as u64)
        || len < 16 * record_size as u64
    {
        return Err(invalid());
    }
    Ok(info)
}

pub(super) fn open(root: &Path) -> super::Result<Volume> {
    let (device, _) = open_device_with_guid(root).map_err(|err| match err.kind() {
        io::ErrorKind::PermissionDenied => tr!("当前权限不可用"),
        io::ErrorKind::Unsupported => tr!("此磁盘不支持"),
        _ => tr!("无法打开磁盘卷"),
    })?;
    let info = volume_info(&device).map_err(|_| tr!("NTFS 文件表信息不完整"))?;
    let record_size = info.BytesPerFileRecordSegment as usize;
    let len = info.MftValidDataLength as u64;
    let reader: Box<dyn Read + Send> = match mft_handle(&device, GENERIC_READ) {
        Ok(file) => Box::new(file),
        Err(_) => Box::new(Fragmented::new(device, &info, len).map_err(
            |err| match err.kind() {
                io::ErrorKind::PermissionDenied => tr!("当前权限不可用"),
                _ => tr!("无法定位文件表分段"),
            },
        )?),
    };
    Ok(Volume {
        record_size,
        len,
        reader: reader.take(len),
    })
}

// Kernel retrieval pointers are ordered by virtual cluster, not by physical
// position. Never infer a contiguous table from MftStartLcn alone.
fn extents(words: &[i64], info: &NTFS_VOLUME_DATA_BUFFER, len: u64) -> io::Result<Vec<Range<u64>>> {
    if words.get(3) != Some(&info.MftStartLcn) {
        return Err(invalid());
    }
    checked_ranges(words, info, len)
}

fn checked_ranges(
    words: &[i64],
    info: &NTFS_VOLUME_DATA_BUFFER,
    len: u64,
) -> io::Result<Vec<Range<u64>>> {
    // RETRIEVAL_POINTERS_BUFFER on Windows x64: DWORD count, padding,
    // StartingVcn, then (NextVcn, Lcn) pairs. Ignore the padding bits.
    let cluster = i64::from(info.BytesPerCluster);
    if words.len() < 4
        || words[0] as u32 as usize * 2 + 2 != words.len()
        || words[1] != 0
        || cluster == 0
    {
        return Err(invalid());
    }
    let mut vcn = 0;
    let mut ranges = Vec::new();
    for pair in words[2..].as_chunks::<2>().0 {
        let (next, lcn) = (pair[0], pair[1]);
        if next <= vcn || lcn < 0 {
            return Err(invalid());
        }
        let end = lcn
            .checked_add(next - vcn)
            .filter(|&n| n <= info.TotalClusters)
            .ok_or_else(invalid)?;
        let end_bytes = end.checked_mul(cluster).ok_or_else(invalid)?;
        ranges.push((lcn * cluster) as u64..end_bytes as u64);
        vcn = next;
    }
    if (vcn as u64)
        .checked_mul(cluster as u64)
        .ok_or_else(invalid)?
        < len
    {
        return Err(invalid());
    }
    let mut physical = ranges.clone();
    physical.sort_unstable_by_key(|r| r.start);
    if physical.windows(2).any(|r| r[0].end > r[1].start) {
        return Err(invalid());
    }
    Ok(ranges)
}

// Retry from VCN zero rather than joining pages from different points in
// time. Only a complete response may be used to address the raw volume.
fn read_map(mut fetch: impl FnMut(&mut [i64]) -> io::Result<u32>) -> io::Result<Vec<i64>> {
    let mut words = vec![0i64; 8192];
    loop {
        match fetch(&mut words) {
            Ok(bytes) => {
                if !bytes.is_multiple_of(8) || bytes as usize > size_of_val(&words[..]) {
                    return Err(invalid());
                }
                words.truncate(bytes as usize / 8);
                return Ok(words);
            }
            Err(e)
                if e.raw_os_error() == Some(ERROR_MORE_DATA as i32)
                    && size_of_val(&words[..]) < 4 * 1024 * 1024 =>
            {
                words.resize(words.len() * 2, 0);
            }
            Err(e) => return Err(e),
        }
    }
}

struct Fragmented {
    volume: File,
    runs: std::vec::IntoIter<Range<u64>>,
    // Volume handles can require sector-aligned reads. Decouple their buffer
    // and transfer sizes from the arbitrary slices supplied to Read::read.
    buffer: Vec<u8>,
    pending: Range<usize>,
    alignment: usize,
    remaining: u64,
}

impl Fragmented {
    fn new(volume: File, info: &NTFS_VOLUME_DATA_BUFFER, len: u64) -> io::Result<Self> {
        let alignment = info.BytesPerSector as usize;
        if !(512..=65536).contains(&alignment)
            || !alignment.is_power_of_two()
            || !(info.BytesPerCluster as usize).is_multiple_of(alignment)
            || !len.is_multiple_of(alignment as u64)
        {
            return Err(invalid());
        }
        // Some NTFS volumes allow raw reads but reject OpenFileById(0)
        // or FSCTL_GET_RETRIEVAL_POINTERS. Bootstrap from record zero
        // independently of both handles, never assume a contiguous MFT.
        let runs = Self::kernel_runs(&volume, info, len)
            .or_else(|_| runlist::from_device(&volume, info))?;
        Ok(Self {
            volume,
            runs: runs.into_iter(),
            buffer: vec![0; (1 << 20) + alignment],
            pending: 0..0,
            alignment,
            remaining: len,
        })
    }

    fn kernel_runs(
        volume: &File,
        info: &NTFS_VOLUME_DATA_BUFFER,
        len: u64,
    ) -> io::Result<Vec<Range<u64>>> {
        let file = mft_handle(volume, FILE_READ_ATTRIBUTES)?;
        let start = 0i64;
        let words = read_map(|words| {
            let mut returned = 0;
            // SAFETY: both buffers are aligned for LARGE_INTEGER and valid for
            // the duration of this synchronous call.
            if unsafe {
                DeviceIoControl(
                    file.as_raw_handle(),
                    FSCTL_GET_RETRIEVAL_POINTERS,
                    (&raw const start).cast(),
                    size_of_val(&start) as u32,
                    words.as_mut_ptr().cast(),
                    size_of_val(words) as u32,
                    &mut returned,
                    null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(returned)
        })?;
        extents(&words, info, len)
    }
}

impl Read for Fragmented {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.pending.is_empty() {
            if self.remaining == 0 {
                return Ok(0);
            }
            let run = self.runs.as_mut_slice().first_mut().ok_or_else(invalid)?;
            let n = (run.end - run.start).min(self.remaining).min(1 << 20) as usize;
            let pos = self.buffer.as_ptr().align_offset(self.alignment);
            let block = self
                .buffer
                .get_mut(pos..pos.saturating_add(n))
                .ok_or_else(invalid)?;
            if self.volume.seek_read(block, run.start)? != n {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            run.start += n as u64;
            self.remaining -= n as u64;
            if run.is_empty() {
                self.runs.next();
            }
            self.pending = pos..pos + n;
        }
        let n = buf.len().min(self.pending.len());
        let start = self.pending.start;
        buf[..n].copy_from_slice(&self.buffer[start..start + n]);
        self.pending.start += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_plain_drive_roots_are_candidates() {
        assert_eq!(root_letter(Path::new(r"D:\")).unwrap(), b'D');
        for path in [
            r"D:",
            r"D:\folder",
            r"D:\folder\..",
            r"\\?\C:\",
            r"\\server\share\",
        ] {
            assert!(root_letter(Path::new(path)).is_err());
        }
    }

    #[test]
    fn retries_large_extent_maps_and_rejects_partial_replies() {
        let mut first = true;
        let words = read_map(|buffer| {
            if first {
                first = false;
                buffer[0] = 41;
                return Err(io::Error::from_raw_os_error(ERROR_MORE_DATA as i32));
            }
            assert!(buffer.len() > 8192);
            buffer[..4].copy_from_slice(&[1, 0, 4, 8]);
            Ok(32)
        })
        .unwrap();
        assert_eq!(words, [1, 0, 4, 8]);
        assert!(read_map(|_| Ok(31)).is_err());
        assert!(read_map(|_| Ok(u32::MAX - 7)).is_err());
        assert!(read_map(|_| Err(io::Error::from_raw_os_error(ERROR_MORE_DATA as i32))).is_err());
    }

    #[test]
    fn fragmented_runs_must_cover_the_table_in_logical_order() {
        let info = NTFS_VOLUME_DATA_BUFFER {
            MftStartLcn: 8,
            BytesPerCluster: 4096,
            TotalClusters: 16,
            ..Default::default()
        };
        let read = |words: &[i64]| extents(words, &info, 4 * 4096);
        assert_eq!(
            read(&[2, 0, 1, 8, 4, 2]).unwrap(),
            vec![32768..36864, 8192..20480]
        );
        for bad in [
            [2, 0, 1, 8, 3, 2],
            [2, 0, 1, 8, 4, 7],
            [2, 0, 1, 8, 4, -1],
            [2, 0, 1, 8, 4, 14],
            [2, 0, 3, 8, 1, 2],
            [3, 0, 1, 8, 4, 2],
        ] {
            assert!(read(&bad).is_err());
        }
    }
}
