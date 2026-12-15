//! Counters belong to a scan, not to each directory in the index. A reused
//! subtree carries a skip count but no evidence about its historical cause.
use super::{Stats, is_link};
use crate::tr;
use std::{fs, io};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diagnostics {
    pub denied: u64,
    pub path: u64,
    pub read: u64,
    pub links: u64,
    pub cached: u64,
    /// Independent of skips: a failed MFT attempt is followed by a walk.
    /// None means we never reached the file table relationship check.
    pub mft_orphans: Option<u64>,
}

impl Diagnostics {
    pub(super) fn record_error(&mut self, error: &io::Error) {
        use io::ErrorKind::*;
        let bucket = match error.kind() {
            PermissionDenied => &mut self.denied,
            NotFound | InvalidInput | NotADirectory | IsADirectory => &mut self.path,
            #[cfg(windows)]
            _ if matches!(error.raw_os_error(), Some(5 | 1314)) => &mut self.denied,
            #[cfg(windows)]
            _ if matches!(
                error.raw_os_error(),
                Some(2 | 3 | 15 | 53 | 123 | 161 | 206 | 267)
            ) =>
            {
                &mut self.path
            }
            _ => &mut self.read,
        };
        *bucket += 1;
    }

    pub(super) fn open(&mut self, path: &std::path::Path) -> Option<fs::ReadDir> {
        let result = fs::symlink_metadata(path).and_then(|m| {
            if is_link(&m) {
                self.links += 1;
                return Ok(None);
            }
            if !m.is_dir() {
                self.path += 1;
                return Ok(None);
            }
            fs::read_dir(path).map(Some)
        });
        result.unwrap_or_else(|err| {
            self.record_error(&err);
            None
        })
    }
    pub(super) fn entry(
        &mut self,
        item: io::Result<fs::DirEntry>,
    ) -> Option<(fs::DirEntry, fs::Metadata)> {
        match item.and_then(|item| item.metadata().map(|m| (item, m))) {
            Err(err) => self.record_error(&err),
            Ok((_, m)) if is_link(&m) => self.links += 1,
            Ok((_, m)) if !m.is_file() && !m.is_dir() => self.path += 1,
            Ok(value) => return Some(value),
        }
        None
    }

    pub(super) fn merge_reader(&mut self, other: Self) {
        self.denied += other.denied;
        self.path += other.path;
        self.read += other.read;
        self.links += other.links;
    }

    pub(super) fn accounted(&self) -> u64 {
        self.denied
            .saturating_add(self.path)
            .saturating_add(self.read)
            .saturating_add(self.links)
            .saturating_add(self.cached)
    }
}

impl Stats {
    pub fn diagnostics_text(&self, skipped: u64) -> String {
        let q = &self.diagnostics;
        let mut labels = Vec::new();
        for (count, label) in [
            (q.denied, tr!("权限不足")),
            (q.path, tr!("路径异常")),
            (q.read, tr!("读取失败")),
            (q.links, tr!("链接或重解析点")),
            (q.cached, tr!("缓存未记录原因")),
            (skipped.saturating_sub(q.accounted()), tr!("原因待统计")),
        ] {
            if count > 0 {
                labels.push(format!("{label} {count}"));
            }
        }
        if let Some(n) = q.mft_orphans
            && n > 0
        {
            labels.push(tr!("文件表孤立记录 {}（已回退重扫，不计入跳过）", n));
        }
        if labels.is_empty() {
            return tr!("未发现跳过项").into();
        }
        labels.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_failures_and_cached_subtrees_keep_distinct_counts() {
        let mut stats = Stats::default();
        let mut partial = Diagnostics::default();
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
            io::ErrorKind::InvalidInput,
            io::ErrorKind::UnexpectedEof,
        ] {
            partial.record_error(&io::Error::from(kind));
        }
        stats.diagnostics.merge_reader(partial);
        stats.diagnostics.cached = 12;
        stats.diagnostics.mft_orphans = Some(8);
        assert_eq!(
            (
                stats.diagnostics.denied,
                stats.diagnostics.path,
                stats.diagnostics.read
            ),
            (1, 2, 1)
        );
        assert_eq!(stats.diagnostics.accounted(), 16);
        let text = stats.diagnostics_text(16);
        assert!(text.contains("12") && text.contains('8'));
        assert!(!text.contains(tr!("原因待统计")));
    }
}
