//! Decode one raw NTFS FILE record. Keep the sequence bits in every reference:
//! a reused record number is not necessarily the original parent or owner.
use std::ffi::OsString;

#[derive(Debug)]
pub(super) struct Link {
    pub parent: u64,
    pub name: OsString,
}

#[derive(Debug)]
pub(super) struct Record {
    pub sequence: u16,
    pub base: u64,
    pub directory: bool,
    pub reparse: bool,
    pub has_list: bool,
    pub size: Option<u64>,
    pub modified: u64,
    pub links: Vec<Link>,
}

type Parsed<T> = Result<T, &'static str>;

pub(super) fn diagnosis(reason: &'static str) -> &'static str {
    use crate::tr;
    match reason {
        "invalid NTFS file signature" => tr!("文件表记录签名无效"),
        "invalid NTFS update sequence array" | "inconsistent NTFS sector trailer" => {
            tr!("文件表扇区校验失败")
        }
        _ => tr!("文件表记录属性异常"),
    }
}

fn field<const N: usize>(buf: &[u8], offset: usize) -> Parsed<[u8; N]> {
    buf.get(offset..offset + N)
        .and_then(|slice| slice.try_into().ok())
        .ok_or("truncated NTFS field")
}

// Check all update sequence numbers before replacing the protected words.
fn fixup(buf: &mut [u8], first: usize) -> Parsed<()> {
    let start = u16::from_le_bytes(field(buf, 4)?) as usize;
    let count = u16::from_le_bytes(field(buf, 6)?) as usize;
    if count != buf.len() / 512 + 1
        || start < 42
        || !start.is_multiple_of(2)
        || start + count * 2 > first.min(510)
    {
        return Err("invalid NTFS update sequence array");
    }
    let expected = field::<2>(buf, start)?;
    if buf
        .as_chunks::<512>()
        .0
        .iter()
        .any(|sector| sector[510..] != expected)
    {
        return Err("inconsistent NTFS sector trailer");
    }
    for i in 1..count {
        let src = start + i * 2;
        buf.copy_within(src..src + 2, i * 512 - 2);
    }
    Ok(())
}

pub(super) fn resident(attr: &[u8]) -> Parsed<&[u8]> {
    let length = u32::from_le_bytes(field(attr, 16)?) as usize;
    let start = u16::from_le_bytes(field(attr, 20)?) as usize;
    if attr[8] != 0 || start < 24 {
        return Err("invalid resident NTFS attribute");
    }
    attr.get(start..)
        .and_then(|value| value.get(..length))
        .ok_or("truncated resident NTFS attribute")
}

fn add_link(record: &mut Record, value: &[u8]) -> Parsed<()> {
    let [length, namespace] = field(value, 64)?;
    let count = usize::from(length);
    if count == 0 || namespace > 3 || value.len() < 66 + count * 2 {
        return Err("invalid NTFS file name");
    }
    // Namespace 2 is a separate DOS alias; 3 is a single name valid in both.
    if namespace == 2 {
        return Ok(());
    }
    let parent = u64::from_le_bytes(field(value, 0)?);
    let mut units = [0_u16; 255];
    for (unit, pair) in units[..count]
        .iter_mut()
        .zip(value[66..].as_chunks::<2>().0)
    {
        *unit = u16::from_le_bytes(*pair);
        if matches!(*unit, 0 | 0x2f | 0x3a | 0x5c) {
            return Err("invalid NTFS path component");
        }
    }
    let units = &units[..count];
    if units == [46, 46] || (units == [46] && parent & 0xffff_ffff_ffff != 5) {
        return Err("invalid NTFS relative component");
    }
    #[cfg(windows)]
    let name = {
        use std::os::windows::ffi::OsStringExt;
        OsString::from_wide(units)
    };
    #[cfg(not(windows))]
    let name = OsString::from(String::from_utf16_lossy(units));
    record.links.push(Link { parent, name });
    Ok(())
}

pub(super) fn parse(buf: &mut [u8]) -> Result<Option<Record>, &'static str> {
    parse_with(buf, |_, _| {})
}

// The bootstrap reader needs the raw mapping pairs after the same sector
// fixups and attribute bounds checks as the streaming parser.
pub(super) fn parse_with<'a>(
    buf: &'a mut [u8],
    mut visit: impl FnMut(u32, &'a [u8]),
) -> Parsed<Option<Record>> {
    if buf.is_empty() || !buf.len().is_multiple_of(512) {
        return Err("invalid NTFS record size");
    }
    if !buf.starts_with(b"FILE") {
        return if buf.iter().all(|&b| b == 0) {
            Ok(None)
        } else {
            Err("invalid NTFS file signature")
        };
    }
    let flags = u16::from_le_bytes(field(buf, 22)?);
    if flags & 1 == 0 {
        return Ok(None);
    }
    let first = u16::from_le_bytes(field(buf, 20)?) as usize;
    let used = u32::from_le_bytes(field(buf, 24)?) as usize;
    fixup(buf, first)?;
    let mut record = Record {
        sequence: u16::from_le_bytes(field(buf, 16)?),
        base: u64::from_le_bytes(field(buf, 32)?),
        directory: flags & 2 != 0,
        reparse: false,
        has_list: false,
        size: None,
        modified: 0,
        links: Vec::new(),
    };
    let mut remaining = buf.get(first..used).ok_or("invalid NTFS attribute range")?;
    loop {
        let kind = u32::from_le_bytes(field(remaining, 0)?);
        if kind == u32::MAX {
            return Ok(Some(record));
        }
        let len = u32::from_le_bytes(field(remaining, 4)?) as usize;
        let (attr, rest) = remaining
            .split_at_checked(len)
            .ok_or("truncated NTFS attribute")?;
        if len < 24 || !len.is_multiple_of(8) || attr[8] > 1 || (attr[8] == 1 && len < 64) {
            return Err("invalid NTFS attribute header");
        }
        visit(kind, attr);
        match kind {
            0x10 => {
                let info = resident(attr)?;
                record.reparse |= u32::from_le_bytes(field(info, 32)?) & 0x400 != 0;
                record.modified = u64::from_le_bytes(field(info, 8)?);
            }
            0x20 => record.has_list = true,
            0x30 => add_link(&mut record, resident(attr)?)?,
            0x80 if attr[9] == 0 && !record.directory => {
                // Only the first extent carries the logical length. For sparse
                // files this can differ from both allocated and initialized size.
                if attr[8] == 0 {
                    record.size = Some(resident(attr)?.len() as u64);
                } else if u64::from_le_bytes(field(attr, 16)?) == 0 {
                    let size = i64::from_le_bytes(field(attr, 48)?);
                    record.size = Some(size.try_into().map_err(|_| "negative NTFS file size")?);
                }
            }
            0xc0 => record.reparse = true,
            _ => (),
        }
        remaining = rest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(attrs: &[Vec<u8>]) -> Vec<u8> {
        let mut buf = vec![0u8; 56];
        buf[..4].copy_from_slice(b"FILE");
        buf[4] = 48;
        buf[6] = 3;
        buf[16] = 9;
        buf[20] = 56;
        buf[22] = 1;
        for attr in attrs {
            buf.extend_from_slice(attr);
        }
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        let used = buf.len() as u32;
        buf[24..28].copy_from_slice(&used.to_le_bytes());
        buf.resize(1024, 0);
        buf[48..50].copy_from_slice(&[0x22, 0x33]);
        for i in 1..=2 {
            buf.copy_within(512 * i - 2..512 * i, 48 + i * 2);
            buf.copy_within(48..50, 512 * i - 2);
        }
        buf
    }

    fn value(kind: u8, bytes: &[u8]) -> Vec<u8> {
        let len = (24 + bytes.len()).next_multiple_of(8);
        let mut attr = vec![0; len];
        attr[0] = kind;
        attr[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        attr[16..20].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        attr[20] = 24;
        attr[24..24 + bytes.len()].copy_from_slice(bytes);
        attr
    }

    fn link(parent: u64, name: &str, namespace: u8) -> Vec<u8> {
        let mut bytes = vec![0; 66];
        bytes[..8].copy_from_slice(&parent.to_le_bytes());
        bytes[64] = name.encode_utf16().count() as u8;
        bytes[65] = namespace;
        bytes.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
        value(0x30, &bytes)
    }

    #[test]
    fn scan_resolves_split_files_hard_links_and_out_of_order_parents() {
        use std::{path::Path, sync::atomic::AtomicBool};
        let path = Path::new("sample");
        let id = |n: u64| (9u64 << 48) | n;
        let mut table = vec![0; 1024 * 25];
        let mut put = |n: usize, directory: bool, mut record: Vec<u8>| {
            if directory {
                record[22] |= 2;
            }
            table[n * 1024..(n + 1) * 1024].copy_from_slice(&record);
        };
        put(5, true, raw(&[link(id(5), ".", 1)]));
        put(11, true, raw(&[link(id(5), "$Extend", 1)]));
        put(22, false, raw(&[link(id(11), "$UsnJrnl", 1)]));
        let mut ext = raw(&[value(0x80, &[3; 10])]);
        ext[32..40].copy_from_slice(&id(18).to_le_bytes());
        put(16, false, ext);
        put(17, true, raw(&[link(id(20), "子目录", 1)]));
        put(
            18,
            false,
            raw(&[
                value(0x20, &[]),
                link(id(17), "core.dll", 1),
                link(id(21), "alias", 1),
            ]),
        );
        put(
            19,
            true,
            raw(&[link(id(20), "junction", 1), value(0xc0, &[])]),
        );
        put(20, true, raw(&[link(id(5), "a", 1)]));
        put(21, true, raw(&[link(id(5), "b", 1)]));
        put(23, true, raw(&[link(id(19), "hidden", 1)]));
        put(
            24,
            false,
            raw(&[link(id(23), "ignored.txt", 1), value(0x80, &[7; 42])]),
        );
        let stop = AtomicBool::new(false);
        let len = table.len() as u64;
        let scan = |mut data: &[u8]| {
            super::super::read(&mut data, path, 1024, len, &stop, &mut None, |_, _| {})
        };
        let (index, _) = scan(&table).unwrap();
        assert_eq!(index.get(&path.join("a/子目录")).unwrap().bytes, 10);
        let mut folder = crate::insight::Facts::default();
        folder.observe("core.dll".as_ref(), false, None);
        assert_eq!(index.get(&path.join("a/子目录")).unwrap().facts, folder);
        let mut owner = crate::insight::Facts::default();
        owner.observe("子目录".as_ref(), true, None);
        owner.absorb_newest(&folder);
        assert_eq!(index.get(&path.join("a")).unwrap().facts, owner);
        assert_eq!(index.get(&path.join("a")).unwrap().skipped, 1);
        assert!(index.get(&path.join("a/junction")).is_none());
        assert!(index.get(&path.join("a/junction/hidden")).is_none());
        assert_eq!(index.get(&path.join("b")).unwrap().bytes, 10);
        assert_eq!(index.get(path).unwrap().bytes, 20);
        assert!(scan(&table[..table.len() - 1]).is_err());
        table[20 * 1024 + 80..20 * 1024 + 88].copy_from_slice(&id(17).to_le_bytes());
        assert!(scan(&table).is_err(), "directory cycle");
        table[20 * 1024 + 80..20 * 1024 + 88].copy_from_slice(&5_u64.to_le_bytes());
        let mut orphans = None;
        assert!(
            super::super::read(
                &mut table.as_slice(),
                path,
                1024,
                len,
                &stop,
                &mut orphans,
                |_, _| {}
            )
            .is_err(),
            "wrong parent sequence"
        );
        assert_eq!(
            orphans,
            Some(1),
            "orphaned folder counted once before fallback"
        );
    }

    #[test]
    fn keeps_long_names_across_sector_boundaries_and_distinct_links() {
        let long = "a".repeat(205);
        let parent = (8u64 << 48) | 43;
        let mut buf = raw(&[
            link(parent, &long, 1),
            link(parent, "AAAAAA~1", 2),
            link(91, "notes", 3),
            value(0x80, &[0; 13]),
        ]);
        let record = parse(&mut buf).unwrap().unwrap();
        assert_eq!(record.sequence, 9);
        assert_eq!(record.links.len(), 2);
        assert_eq!(record.links[0].name, long.as_str());
        assert_eq!(record.links[0].parent, parent);
        assert_eq!(record.links[1].name, "notes");
        assert_eq!(record.size, Some(13));
    }

    #[test]
    fn respects_base_reference_and_unnamed_logical_size() {
        let mut extent = vec![0; 64];
        extent[0] = 0x80;
        extent[4] = 64;
        extent[8] = 1;
        extent[40] = 16;
        extent[48..56].copy_from_slice(&(1u64 << 35).to_le_bytes());
        extent[56] = 20;
        let mut next = extent.clone();
        next[16] = 1;
        next[48..56].fill(0);
        let mut named = value(0x80, b"additional");
        named[9] = 1;
        let mut buf = raw(&[extent, next, named]);
        let owner = (444u64 << 48) | 152;
        buf[32..40].copy_from_slice(&owner.to_le_bytes());
        let record = parse(&mut buf).unwrap().unwrap();
        assert_eq!(record.base, owner);
        assert_eq!(record.size, Some(1 << 35));
        assert!(record.links.is_empty());
    }

    #[test]
    fn distinguishes_unused_records_and_directory_reparse_points() {
        let mut info = [0; 48];
        info[33] = 4;
        info[8..16].copy_from_slice(&133_333_333_333_333_337_u64.to_le_bytes());
        let mut buf = raw(&[value(0x10, &info)]);
        buf[22] = 3;
        let record = parse(&mut buf).unwrap().unwrap();
        assert!(record.directory && record.reparse);
        assert_eq!(record.modified, 133_333_333_333_333_337);
        buf[22] = 0;
        assert!(parse(&mut buf).unwrap().is_none());
        assert!(parse(&mut [0; 1024]).unwrap().is_none());
    }

    #[test]
    fn rejects_torn_records_and_out_of_bounds_attributes() {
        let source = raw(&[link(5, "name", 1)]);
        for (pos, value) in [
            (0, 0),
            (6, 1),
            (510, 9),
            (1022, 0),
            (60, 0),
            (76, 250),
            (144, 80),
        ] {
            let mut invalid = source.clone();
            invalid[pos] = value;
            assert!(parse(&mut invalid).is_err(), "byte {pos}");
        }
        assert!(parse(&mut raw(&[link(5, "..", 0)])).is_err());
    }
}
