//! Recover the $MFT layout when the volume is readable but opening file ID
//! zero isn't supported. Never read beyond the already verified mapping to
//! locate an extension record, and never treat a missing run as contiguous.
use super::{NTFS_VOLUME_DATA_BUFFER, extents, invalid};
use crate::mft::{NUMBER, record};
use std::{fs::File, io, ops::Range, os::windows::fs::FileExt};

const MAX_LIST: usize = 4 * 1024 * 1024;
const MAX_EXTENSIONS: usize = 512;

fn get<const N: usize>(bytes: &[u8], start: usize) -> io::Result<[u8; N]> {
    bytes
        .get(start..start + N)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(invalid)
}

fn number(bytes: &mut &[u8], width: usize, signed: bool) -> io::Result<i64> {
    if !(1..=8).contains(&width) || bytes.len() < width {
        return Err(invalid());
    }
    let (value, rest) = bytes.split_at(width);
    let mut buf = [if signed && value[width - 1] & 0x80 != 0 {
        0xff
    } else {
        0
    }; 8];
    buf[..width].copy_from_slice(value);
    *bytes = rest;
    Ok(i64::from_le_bytes(buf))
}

// Build the same (next VCN, physical LCN) pairs as the kernel. Deltas are
// relative to the preceding LCN within THIS attribute, not across records.
fn append(words: &mut Vec<i64>, attr: &[u8]) -> io::Result<()> {
    let mut vcn = i64::from_le_bytes(get(attr, 16)?);
    let last = i64::from_le_bytes(get(attr, 24)?);
    let offset = u16::from_le_bytes(get(attr, 32)?) as usize;
    if attr[8] != 1
        || attr[9] != 0
        || u16::from_le_bytes(get(attr, 12)?) != 0
        || offset < 64
        || last < vcn
        || vcn != words[words.len() - 2]
    {
        return Err(invalid());
    }
    let mut data = attr.get(offset..).ok_or_else(invalid)?;
    let mut lcn = 0i64;
    loop {
        let (&code, rest) = data.split_first().ok_or_else(invalid)?;
        if code == 0 {
            break;
        }
        data = rest;
        let length = number(&mut data, usize::from(code & 15), false)?;
        let delta = number(&mut data, usize::from(code >> 4), true)?;
        if length <= 0 || words.len() >= MAX_LIST / 8 {
            return Err(invalid());
        }
        vcn = vcn.checked_add(length).ok_or_else(invalid)?;
        lcn = lcn.checked_add(delta).ok_or_else(invalid)?;
        words.extend([vcn, lcn]);
    }
    if vcn.checked_sub(1) != Some(last) {
        return Err(invalid());
    }
    words[0] = (words.len() / 2 - 1) as i64;
    Ok(())
}

// Each returned tuple identifies a continuation of the unnamed data stream.
fn continuations(mut data: &[u8], base: u64) -> io::Result<Vec<(i64, u64, u16)>> {
    let mut records = Vec::new();
    let mut found_base = false;
    while !data.is_empty() {
        let len = u16::from_le_bytes(get(data, 4)?) as usize;
        if len < 26 || !len.is_multiple_of(8) || len > data.len() {
            return Err(invalid());
        }
        let (entry, rest) = data.split_at(len);
        if u32::from_le_bytes(get(entry, 0)?) == 0x80 && entry[6] == 0 {
            let vcn = i64::from_le_bytes(get(entry, 8)?);
            let owner = u64::from_le_bytes(get(entry, 16)?);
            let instance = u16::from_le_bytes(get(entry, 24)?);
            if vcn == 0 && owner == base && !found_base {
                found_base = true;
            } else if vcn > 0 && owner & NUMBER != 0 && records.len() < MAX_EXTENSIONS {
                records.push((vcn, owner, instance));
            } else {
                return Err(invalid());
            }
        }
        data = rest;
    }
    if !found_base {
        return Err(invalid());
    }
    records.sort_unstable();
    Ok(records)
}

struct Device<'a, F> {
    info: &'a NTFS_VOLUME_DATA_BUFFER,
    fetch: F,
}

impl<F: Fn(u64, &mut [u8]) -> io::Result<usize>> Device<'_, F> {
    // Metadata can be shorter than a sector or straddle a run boundary.
    fn read(&self, runs: &[Range<u64>], mut offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let sector = self.info.BytesPerSector as usize;
        let mut out = Vec::with_capacity(len);
        for run in runs {
            let size = run.end - run.start;
            if offset >= size {
                offset -= size;
                continue;
            }
            let n = (len - out.len()).min((size - offset) as usize);
            let skip = offset as usize % sector;
            let bytes = (skip + n).next_multiple_of(sector);
            let start = run.start + offset - skip as u64;
            if bytes as u64 > run.end - start {
                return Err(invalid());
            }
            let mut buffer = vec![0u8; bytes + sector];
            let pos = buffer.as_ptr().align_offset(sector);
            let block = &mut buffer[pos..pos + bytes];
            if (self.fetch)(start, block)? != bytes {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            out.extend_from_slice(&block[skip..skip + n]);
            if out.len() == len {
                return Ok(out);
            }
            offset = 0;
        }
        Err(invalid())
    }

    fn list(&self, attr: &[u8]) -> io::Result<Vec<u8>> {
        if attr[8] == 0 {
            return record::resident(attr)
                .map(<[u8]>::to_vec)
                .map_err(|_| invalid());
        }
        let len = u64::from_le_bytes(get(attr, 48)?);
        if len == 0 || len > MAX_LIST as u64 || u64::from_le_bytes(get(attr, 56)?) < len {
            return Err(invalid());
        }
        let mut words = vec![0, 0];
        append(&mut words, attr)?;
        let runs = super::checked_ranges(&words, self.info, len)?;
        self.read(&runs, 0, len as usize)
    }

    fn layout(&self) -> io::Result<Vec<Range<u64>>> {
        let info = self.info;
        let size = info.BytesPerFileRecordSegment as usize;
        let len = info.MftValidDataLength as u64;
        let cluster = u64::from(info.BytesPerCluster);
        let first = u64::try_from(info.MftStartLcn).map_err(|_| invalid())?;
        let total = u64::try_from(info.TotalClusters).map_err(|_| invalid())?;
        if cluster == 0 || first == 0 || first >= total {
            return Err(invalid());
        }
        let start = first.checked_mul(cluster).ok_or_else(invalid)?;
        let end = total.checked_mul(cluster).ok_or_else(invalid)?;
        let mut buf = self.read(std::slice::from_ref(&(start..end)), 0, size)?;
        let mut words = vec![0, 0];
        let mut list = None;
        let mut stream = Vec::new();
        let base = record::parse_with(&mut buf, |kind, attr| match kind {
            0x80 if attr[9] == 0 => stream.push(attr),
            0x20 => list = Some(attr),
            _ => (),
        })
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
        if base.directory
            || base.reparse
            || base.base != 0
            || base.sequence == 0
            || !base
                .links
                .iter()
                .any(|l| l.name == "$MFT" && l.parent & NUMBER == 5)
            || base.size.is_none_or(|bytes| bytes < len)
        {
            return Err(invalid());
        }
        let base_id = u64::from(base.sequence) << 48;
        for attr in stream {
            append(&mut words, attr)?;
        }
        // Validate the prefix before reading any continuation record.
        let mut runs = extents(&words, info, 0)?;
        if let Some(list) = list {
            for (vcn, owner, instance) in continuations(&self.list(list)?, base_id)? {
                let offset = (owner & NUMBER)
                    .checked_mul(size as u64)
                    .ok_or_else(invalid)?;
                if offset > len.saturating_sub(size as u64) || vcn != words[words.len() - 2] {
                    return Err(invalid());
                }
                let mut buf = self.read(&runs, offset, size)?;
                let mut data = None;
                let extra = record::parse_with(&mut buf, |kind, attr| {
                    if kind == 0x80 && attr[9] == 0 && attr[14..16] == instance.to_le_bytes() {
                        data = Some(attr);
                    }
                })
                .map_err(|_| invalid())?
                .ok_or_else(invalid)?;
                if extra.base != base_id || u64::from(extra.sequence) != owner >> 48 {
                    return Err(invalid());
                }
                append(&mut words, data.ok_or_else(invalid)?)?;
                runs = extents(&words, info, 0)?;
            }
        }
        extents(&words, info, len)
    }
}

pub(super) fn from_device(
    file: &File,
    info: &NTFS_VOLUME_DATA_BUFFER,
) -> io::Result<Vec<Range<u64>>> {
    Device {
        info,
        fetch: |pos, buf: &mut [u8]| file.seek_read(buf, pos),
    }
    .layout()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(first: i64, end: i64, pairs: &[u8]) -> Vec<u8> {
        let len = (64 + pairs.len()).next_multiple_of(8);
        let mut attr = vec![0; len];
        attr[0] = 0x80;
        attr[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        attr[8] = 1;
        attr[16..24].copy_from_slice(&first.to_le_bytes());
        attr[24..32].copy_from_slice(&(end - 1).to_le_bytes());
        attr[32] = 64;
        attr[48..56].copy_from_slice(&(24u64 * 1024).to_le_bytes());
        attr[64..64 + pairs.len()].copy_from_slice(pairs);
        attr
    }

    fn resident(kind: u8, body: &[u8]) -> Vec<u8> {
        let len = (24 + body.len()).next_multiple_of(8);
        let mut attr = vec![0; len];
        attr[0] = kind;
        attr[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        attr[16..20].copy_from_slice(&(body.len() as u32).to_le_bytes());
        attr[20] = 24;
        attr[24..24 + body.len()].copy_from_slice(body);
        attr
    }

    fn raw(base: u64, attrs: &[Vec<u8>]) -> Vec<u8> {
        let mut file = vec![0; 56];
        file[..4].copy_from_slice(b"FILE");
        file[4] = 48;
        file[6] = 3;
        file[16] = 1;
        file[20] = 56;
        file[22] = 1;
        file[32..40].copy_from_slice(&base.to_le_bytes());
        for attr in attrs {
            file.extend_from_slice(attr);
        }
        file.extend_from_slice(&u32::MAX.to_le_bytes());
        let len = file.len() as u32;
        file[24..28].copy_from_slice(&len.to_le_bytes());
        file.resize(1024, 0);
        file[48] = 42;
        file[510] = 42;
        file[1022] = 42;
        file
    }

    #[test]
    fn bootstrap_reads_a_fragmented_mft_with_a_verified_continuation() {
        let info = NTFS_VOLUME_DATA_BUFFER {
            BytesPerSector: 512,
            BytesPerCluster: 1024,
            BytesPerFileRecordSegment: 1024,
            MftStartLcn: 20,
            MftValidDataLength: 24 * 1024,
            TotalClusters: 64,
            ..Default::default()
        };
        let id = 1u64 << 48;
        let mut name = vec![0; 66];
        name[0] = 5;
        name[64] = 4;
        name[65] = 3;
        name.extend("$MFT".encode_utf16().flat_map(u16::to_le_bytes));
        let mut list = [0u8; 64];
        {
            let entry = &mut list[..32];
            entry[0] = 0x80;
            entry[4] = 32;

            entry[16..24].copy_from_slice(&id.to_le_bytes());
        }
        list.copy_within(0..32, 32);
        list[40] = 18;
        list[48] = 16;
        let test = |bad_owner: bool, corrupt: bool, short: bool, external: bool| {
            let attr = if external {
                let mut attr = data(0, 1, &[0x11, 1, 54, 0]);
                attr[0] = 0x20;
                attr[48..56].copy_from_slice(&64u64.to_le_bytes());
                attr[56..64].copy_from_slice(&64u64.to_le_bytes());
                attr
            } else {
                resident(0x20, &list)
            };
            let mut first = raw(
                0,
                &[
                    resident(0x30, &name),
                    attr,
                    data(0, 18, &[0x11, 12, 20, 0x11, 6, 0xf0, 0]),
                ],
            );
            if corrupt {
                first[510] ^= 1;
            }
            let extra = raw(
                if bad_owner { id + 1 } else { id },
                &[data(18, 24, &[0x11, 6, 40, 0])],
            );
            let fetch = |pos: u64, block: &mut [u8]| {
                assert_eq!(block.as_ptr().align_offset(512), 0);
                assert!(block.len().is_multiple_of(512));
                match pos {
                    20480 => block.copy_from_slice(&first),
                    8192 => block.copy_from_slice(&extra),
                    55296 => block[..64].copy_from_slice(&list),
                    _ => panic!("read outside expected extents: {pos}"),
                }
                Ok(block.len() - usize::from(short))
            };
            Device { info: &info, fetch }.layout()
        };
        for external in [false, true] {
            assert_eq!(
                test(false, false, false, external).unwrap(),
                vec![20480..32768, 4096..10240, 40960..47104]
            );
        }
        assert!(test(true, false, false, false).is_err());
        assert!(test(false, true, false, false).is_err());
        assert!(test(false, false, true, false).is_err());
    }

    #[test]
    fn rejects_holes_nonconsecutive_vcns_and_truncated_pairs() {
        for bad in [
            data(1, 2, &[0x11, 1, 1, 0]),
            data(0, 1, &[1, 1, 0]),
            data(0, 2, &[0x11, 1, 1, 0]),
            data(0, 1, &[0x88, 1]),
            data(0, 1, &[0x11, 0, 1, 0]),
        ] {
            assert!(append(&mut vec![0, 0], &bad).is_err());
        }
    }
}
