mod record;
mod volume;

pub(crate) use volume::open_device_with_guid;

use crate::index::{Index, Total, timestamp};
use crate::tr;
use record::{Link, Record};
use std::{
    collections::HashMap,
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

type Result<T> = std::result::Result<T, &'static str>;
fn invalid() -> &'static str {
    tr!("文件表记录不完整")
}
fn missing_parent() -> &'static str {
    tr!("父目录记录缺失或已变更")
}
fn stopped() -> &'static str {
    tr!("已停止")
}
const NUMBER: u64 = (1 << 48) - 1;
const ROOT: u64 = 5;

#[derive(Default)]
struct Directory {
    link: Option<Link>,
    sum: Total,
    pending: usize,
    index: Option<usize>,
    reparse: bool,
}

#[derive(Default)]
struct Tree {
    dirs: HashMap<u64, Directory>,
    // Only split records need to survive the streaming pass. A normal file
    // is charged directly to each of its parents, then discarded.
    split: HashMap<u64, Record>,
    split_links: usize,
    split_name_bytes: usize,
    root: Option<u64>,
}

impl Tree {
    fn push(&mut self, number: u64, record: Record) -> Result<()> {
        let id = number | ((record.sequence as u64) << 48);
        if number == ROOT {
            if !record.directory || record.base != 0 {
                return Err(tr!("根目录记录无效"));
            }
            self.root = Some(id);
            self.dirs.entry(id).or_default();
            return Ok(());
        }
        // $Extend (record 11) has children with ordinary record numbers. Keep
        // that parent so they cannot invalidate an otherwise complete tree.
        let owner = if record.base == 0 {
            number
        } else {
            record.base & NUMBER
        };
        if owner < 16 && owner != 11 {
            return Ok(());
        }
        if record.base == 0 && !record.has_list {
            return self.place(id, record);
        }
        // Large Windows installations can have over 100k split owners.
        // Bound retained names and links as well as the number of owners.
        self.split_links += record.links.len();
        self.split_name_bytes += record
            .links
            .iter()
            .map(|link| link.name.len())
            .sum::<usize>();
        if self.split_links > 1_000_000 || self.split_name_bytes > 48 * 1024 * 1024 {
            return Err(tr!("分段记录超出预算"));
        }
        let key = if record.base == 0 { id } else { record.base };
        if let Some(existing) = self.split.get_mut(&key) {
            if record.base == 0 {
                existing.base = 0;
                existing.directory = record.directory;
            }
            existing.reparse |= record.reparse;
            existing.modified = existing.modified.max(record.modified);
            existing.size = existing.size.max(record.size);
            existing.links.extend(record.links);
        } else {
            if self.split.len() >= 300_000 {
                return Err(tr!("分段记录超出预算"));
            }
            self.split.insert(key, record);
        }
        Ok(())
    }

    fn place(&mut self, id: u64, mut record: Record) -> Result<()> {
        if self.dirs.len() >= crate::index::MAX_TOTALS {
            return Err(tr!("目录索引超出预算"));
        }
        if record.directory {
            if record.links.len() != 1 {
                return Err(tr!("目录链接记录异常"));
            }
            // Cloud placeholders can have real children in the file table.
            // Retain the link for validation but exclude the whole subtree.
            let dir = self.dirs.entry(id).or_default();
            dir.link = record.links.pop();
            dir.reparse = record.reparse;
            dir.sum.modified = record.modified;
        } else {
            for link in record.links {
                let sum = &mut self.dirs.entry(link.parent).or_default().sum;
                if record.reparse {
                    sum.skipped += 1;
                } else {
                    sum.bytes = sum.bytes.saturating_add(record.size.unwrap_or_default());
                    sum.facts
                        .observe(&link.name, false, timestamp(record.modified));
                }
            }
        }
        Ok(())
    }

    fn finish(
        mut self,
        path: &Path,
        cancel: &AtomicBool,
        orphans: &mut Option<u64>,
    ) -> Result<Index> {
        let mut missing_bases = 0u64;
        for (id, record) in std::mem::take(&mut self.split) {
            if cancel.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            if record.base != 0 {
                missing_bases += 1;
                continue;
            }
            self.place(id, record)?;
        }
        if missing_bases != 0 {
            *orphans = Some(missing_bases);
            return Err(tr!("分段记录缺少主记录"));
        }
        let root = self.root.ok_or_else(|| tr!("根目录记录无效"))?;
        let mut order: Vec<_> = self.dirs.keys().copied().collect();
        // Count broken directory references while visiting the existing map.
        // A node without a link represents a missing parent record; do not
        // count every child of that same placeholder a second time.
        let mut missing = 0;
        for &id in &order {
            if id == root {
                continue;
            }
            if let Some(parent) = self.dirs[&id].link.as_ref().map(|link| link.parent)
                && let Some(owner) = self.dirs.get_mut(&parent)
            {
                owner.pending += 1;
            } else {
                missing += 1;
            }
        }
        *orphans = Some(missing);
        if missing > 0 {
            return Err(missing_parent());
        }
        // Kahn's algorithm, leaves first. Missing parents or cycles invalidate
        // the entire snapshot instead of silently undercounting a subtree.
        order.retain(|id| self.dirs[id].pending == 0);
        let mut at = 0;
        while let Some(&id) = order.get(at) {
            if cancel.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            at += 1;
            let dir = self.dirs.get_mut(&id).ok_or_else(invalid)?;
            if let Some(link) = dir.link.take() {
                let (parent, sum, reparse) = (link.parent, dir.sum, dir.reparse);
                let owner = self.dirs.get_mut(&parent).ok_or_else(missing_parent)?;
                if reparse {
                    owner.sum.skipped += 1;
                } else {
                    owner
                        .sum
                        .facts
                        .observe(&link.name, true, timestamp(sum.modified));
                    owner.sum.add(sum);
                }
                owner.pending -= 1;
                if owner.pending == 0 {
                    order.push(parent);
                }
                self.dirs.get_mut(&id).ok_or_else(invalid)?.link = Some(link);
            }
        }
        if order.len() != self.dirs.len() {
            return Err(tr!("目录引用存在循环"));
        }
        let mut index = Index::new(path);
        for id in order.into_iter().rev() {
            if cancel.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            let dir = self.dirs.get_mut(&id).ok_or_else(invalid)?;
            if dir.reparse {
                continue;
            }
            let sum = dir.sum;
            let key = match dir.link.take() {
                None => Some(0),
                Some(link) => self.dirs[&link.parent]
                    .index
                    .and_then(|p| index.insert(p, link.name)),
            };
            if let Some(key) = key {
                index.set(key, sum);
                self.dirs.get_mut(&id).ok_or_else(invalid)?.index = Some(key);
            }
        }
        Ok(index)
    }
}

pub(super) fn scan(
    path: &Path,
    cancel: &AtomicBool,
    orphans: &mut Option<u64>,
    progress: impl FnMut(u64, u64),
) -> Result<(Index, u64)> {
    let mut stream = volume::open(path)?;
    let (size, len) = (stream.record_size, stream.len);
    read(&mut stream, path, size, len, cancel, orphans, progress)
}

fn read(
    stream: &mut impl Read,
    path: &Path,
    size: usize,
    mut len: u64,
    cancel: &AtomicBool,
    orphans: &mut Option<u64>,
    mut progress: impl FnMut(u64, u64),
) -> Result<(Index, u64)> {
    if !(512..=65536).contains(&size) || !size.is_power_of_two() || !len.is_multiple_of(size as u64)
    {
        return Err(invalid());
    }
    // The stream length is the exact record count, so progress can report
    // a real (records read, total records) pair instead of a bare count.
    let total_records = len / size as u64;
    let mut tree = Tree::default();
    let mut block = vec![0; len.min(4 * 1024 * 1024) as usize];
    let (mut number, mut count) = (0, 0);
    while len > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let n = len.min(block.len() as u64) as usize;
        stream
            .read_exact(&mut block[..n])
            .map_err(|_| tr!("文件表读取中断"))?;
        for buf in block[..n].chunks_exact_mut(size) {
            if let Some(record) = record::parse(buf).map_err(record::diagnosis)? {
                if record.base == 0 && number >= 16 {
                    count += 1;
                }
                tree.push(number, record)?;
            }
            number += 1;
        }
        len -= n as u64;
        progress(number, total_records);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(stopped());
    }
    Ok((tree.finish(path, cancel, orphans)?, count))
}
