//! Directory-level explanations are separate from the cleaning policy. Only
//! direct children of the current view can trigger additional metadata reads.
use super::{Entry, Index, is_link, open_dir};
use crate::{
    insight::Facts,
    model::{self, Advice, Kind},
    tr,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

const MIB: u64 = 1024 * 1024;
const MAX_INDEXED: usize = 16_384;
const MAX_FOLDERS: usize = 16;
const MAX_ITEMS: usize = 4096;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct FolderHint {
    unpacked: u64,
    old_packages: u64,
    unfinished: u64,
    media: u64,
    dependencies: u64,
    versions: usize,
}

impl FolderHint {
    pub(crate) fn text(&self) -> String {
        let mut details = Vec::new();
        if self.unpacked > 0 {
            details.push(tr!(
                "有同名解压目录的压缩包 {}",
                model::bytes(self.unpacked)
            ));
        }
        if self.old_packages > 0 {
            details.push(tr!(
                "至少 90 天未修改的安装包、压缩包或镜像 {}",
                model::bytes(self.old_packages)
            ));
        }
        if self.unfinished > 0 {
            details.push(tr!(
                "至少 30 天未修改的未完成下载 {}",
                model::bytes(self.unfinished)
            ));
        }
        if self.media > 0 {
            details.push(tr!(
                "至少 180 天未修改的大视频 {}",
                model::bytes(self.media)
            ));
        }
        if self.dependencies > 0 {
            details.push(tr!("开发依赖 {}", model::bytes(self.dependencies)));
        }
        if self.versions >= 2 {
            details.push(tr!("{} 个并存的版本目录", self.versions));
        }
        tr!(
            "{}。请进入目录逐项核对，保留原件和仍在使用的内容。",
            details.join(" · ")
        )
    }
    fn file(
        &mut self,
        name: &str,
        size: u64,
        modified: Option<SystemTime>,
        siblings: &HashSet<String>,
    ) {
        if size < 8 * MIB {
            return;
        }
        let Some((stem, ext)) = name.rsplit_once('.') else {
            return;
        };
        let days = modified
            .and_then(|date| date.elapsed().ok())
            .map_or(0, |age| age.as_secs() / 86_400);
        let ext = ext.to_ascii_lowercase();
        let archive = matches!(
            ext.as_str(),
            "zip" | "7z" | "rar" | "tar" | "tgz" | "gz" | "xz"
        );
        // Classify each file once, even when old and already unpacked.
        let bucket = if archive && siblings.contains(&stem.to_lowercase()) {
            &mut self.unpacked
        } else if days >= 30
            && matches!(
                ext.as_str(),
                "part" | "crdownload" | "aria2" | "bc!" | "xltd" | "qkdownloading"
            )
        {
            &mut self.unfinished
        } else if days >= 90
            && (matches!(ext.as_str(), "msi" | "msix" | "appx" | "apk")
                || size >= 256 * MIB
                    && (archive || matches!(ext.as_str(), "iso" | "img" | "esd" | "wim")))
        {
            &mut self.old_packages
        } else if days >= 180
            && size >= 1024 * MIB
            && matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "webm" | "avi" | "wmv")
        {
            &mut self.media
        } else {
            return;
        };
        *bucket = bucket.saturating_add(size);
    }
}

/// Directory totals include descendants. Rank only bytes attributable to
/// direct files, so large trees cannot crowd out an isolated old archive.
#[derive(Default)]
pub(super) struct FileProbes(std::collections::BTreeSet<(bool, u64, PathBuf, usize)>);

impl FileProbes {
    pub(super) fn consider(
        &mut self,
        path: PathBuf,
        depth: usize,
        total: super::Total,
        bytes: u64,
    ) {
        if bytes < 8 * MIB || total.facts.direct_counts().0 == 0 {
            return;
        }
        let (kind, advice) = model::classify(&path, true, None);
        if advice == Advice::Protected {
            return;
        }
        let priority = matches!(kind, Kind::Docs | Kind::Media | Kind::Installers)
            || total.facts.file_mix()[2] > 0;
        self.0.insert((priority, bytes, path, depth));
        if self.0.len() > 128 {
            self.0.pop_first();
        }
    }

    pub(super) fn collect(self, cancel: &AtomicBool) -> Vec<(Entry, Facts)> {
        let mut results = Vec::new();
        let mut remaining = 16_384usize;
        for (_, mut bytes, parent, depth) in self.0.into_iter().rev() {
            if remaining == 0 || cancel.load(Ordering::Relaxed) {
                break;
            }
            if super::insights::current_directory(&parent, depth).is_none() {
                continue;
            }
            let Ok(dir) = open_dir(&parent) else {
                continue;
            };
            for item in dir.take(remaining.min(2048)) {
                remaining -= 1;
                if cancel.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                let Ok(item) = item else { continue };
                let Ok(meta) = item.metadata() else { continue };
                if !meta.is_file() || is_link(&meta) || meta.len() == 0 || meta.len() > bytes {
                    continue;
                }
                let path = item.path();
                let modified = meta.modified().ok();
                if model::hidden_file(&path)
                    && !model::historical_installer(&path, modified, meta.len())
                {
                    continue;
                }
                let mut entry = Entry {
                    name: item.file_name().to_string_lossy().into_owned(),
                    path,
                    is_dir: false,
                    size: meta.len(),
                    complete: true,
                    modified,
                    kind: Kind::Other,
                    advice: Advice::Review,
                };
                (entry.kind, entry.advice, _) = model::analyze(&entry);
                if entry.advice == Advice::Suggested {
                    bytes -= entry.size;
                    results.push((entry, Facts::default()));
                }
            }
        }
        results
    }
}

pub(super) fn collect(
    _scope: &Path,
    rows: &[(Entry, Facts)],
    fresh: &Index,
    cached: Option<&Index>,
    cancel: &AtomicBool,
) -> Vec<(PathBuf, FolderHint)> {
    // Evidence is path-keyed, not scope-keyed: an indexed folder at any
    // depth earns the same hint here and on its parent page. Project or
    // source folders are excluded — their dependencies are project
    // structure, not a cleanup hint, at every scope.
    let mut candidates: Vec<_> = rows
        .iter()
        .filter(|(entry, facts)| {
            entry.complete
                && entry.size >= 100 * MIB
                && matches!(entry.advice, Advice::Review | Advice::Suggested)
                && !facts.project()
                && !facts.has_sources()
                && !matches!(entry.kind, Kind::Dev)
        })
        .collect();
    let download = |entry: &Entry| {
        matches!(
            entry.name.to_ascii_lowercase().as_str(),
            "download" | "downloads" | "下载" | "下载目录" | "下载文件"
        )
    };
    candidates.sort_unstable_by_key(|(entry, facts)| {
        std::cmp::Reverse((download(entry), facts.file_mix()[2] > 0, entry.size))
    });
    let mut lookup_budget = MAX_INDEXED;
    let (mut folders, mut items) = (MAX_FOLDERS, MAX_ITEMS);
    let mut result = Vec::new();
    for (entry, facts) in candidates {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let index = if fresh.get(&entry.path).is_some() {
            fresh
        } else if let Some(index) = cached {
            index
        } else {
            continue;
        };
        let mut hint = FolderHint::default();
        let mut siblings = HashSet::new();
        let [media, _, packages] = facts.file_mix();
        let probe = folders > 0
            && items > 0
            && facts.direct_counts().0 > 0
            && (download(entry) || packages > 0 || media > 0 && entry.size >= 1024 * MIB)
            && !facts.software()
            && !facts.has_sources()
            && !matches!(entry.kind, Kind::Games | Kind::Apps | Kind::Cache);
        for (part, total) in index.children_of(&entry.path).take(lookup_budget.min(4096)) {
            lookup_budget -= 1;
            if cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            if total.skipped != 0 || total.bytes == 0 {
                continue;
            }
            let name = part.to_string_lossy().to_lowercase();
            if matches!(name.as_str(), "node_modules" | ".npm")
                || matches!(name.as_str(), "venv" | ".venv")
                    && model::python_app(&entry.path.join(part)).is_none()
            {
                hint.dependencies = hint.dependencies.saturating_add(total.bytes);
            } else if crate::insight::version(&name).is_some() {
                hint.versions += 1;
            }
            if probe && packages > 0 {
                siblings.insert(name);
            }
        }
        if hint.dependencies < 100 * MIB {
            hint.dependencies = 0;
        }
        if hint.versions < 2 {
            hint.versions = 0;
        }
        if probe {
            folders -= 1;
            if let Ok(dir) = open_dir(&entry.path) {
                for item in dir.take(items.min(1024)) {
                    items -= 1;
                    if cancel.load(Ordering::Relaxed) {
                        return Vec::new();
                    }
                    if let Ok(item) = item
                        && let Ok(meta) = item.metadata()
                        && meta.is_file()
                        && !is_link(&meta)
                        && meta.len() >= 8 * MIB
                        && let Ok(name) = item.file_name().into_string()
                    {
                        hint.file(&name, meta.len(), meta.modified().ok(), &siblings);
                    }
                }
            }
        }
        if hint != FolderHint::default() {
            result.push((entry.path.clone(), hint));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        page::{Filter, Page},
        scan::{Update, scan_indexed},
    };
    #[test]
    fn protected_container_exposes_old_files_before_the_first_visit() {
        let root = std::env::temp_dir().join(format!("suggestions-drive-{}", std::process::id()));
        let docs = root.join("文档");
        let guard = docs.join(".git");
        std::fs::create_dir_all(&guard).unwrap();
        let archive = docs.join("old.zip");
        let hidden = docs.join("old.exe");
        let logs = [docs.join("qa-startup.log"), docs.join("ffmpeg.dll.bak")];
        for path in &logs {
            let f = std::fs::File::create(path).unwrap();
            f.set_len(512).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH).unwrap();
            assert!(!crate::duplicates::eligible_path(path));
        }
        for path in [&archive, &hidden] {
            let f = std::fs::File::create(path).unwrap();
            f.set_len(256 * MIB).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        }
        let mut page = Page::new(root.clone());
        let stop = AtomicBool::new(false);
        scan_indexed(&root, &stop, None, |msg| match msg {
            Update::Insights(mut rows) => {
                assert_eq!(rows[0].0.advice, Advice::Protected);
                let mut probes = FileProbes::default();
                probes.consider(
                    docs.clone(),
                    1,
                    super::super::Total {
                        facts: rows[0].1,
                        ..Default::default()
                    },
                    rows[0].0.size,
                );
                let files = probes.collect(&stop);
                assert_eq!(files.len(), 1);
                assert_eq!(files[0].0.path, archive);
                rows.extend(files);
                page.apply(Update::Insights(rows));
            }
            other => page.apply(other),
        });
        std::fs::remove_file(archive).unwrap();
        std::fs::remove_file(hidden).unwrap();
        for path in logs {
            std::fs::remove_file(path).unwrap();
        }
        for path in [guard, docs, root] {
            std::fs::remove_dir(path).unwrap();
        }
        assert_eq!(page.entries[0].advice, Advice::Protected);
        page.mark_ai_analyzed();
        assert_eq!(page.totals[&Filter::Advice(Advice::Suggested)], 256 * MIB);
        assert_eq!(page.totals[&Filter::All], 512 * MIB + 1024);
        assert!(page.mixed_folder(0));
        assert_eq!(page.suggested_inside(0), 256 * MIB);
        page.filter = Filter::Advice(Advice::Protected);
        page.rebuild();
        // The mixed container's unclaimed Protected remainder is part of the
        // Protected total, so it lists as a real row labelled "children only"
        // beside its protected findings, and stays locked as a whole.
        assert_eq!(page.advice_label(0), tr!("仅处理子项"));
        assert!(page.visible.contains(&0));
        let mut basket = crate::basket::Basket::default();
        page.toggle_entry(0, &mut basket, &crate::keep::KeepList::default());
        assert!(basket.is_empty());
    }

    #[test]
    fn overlapping_evidence_counts_each_file_once_and_never_assumes_age() {
        let mut hint = FolderHint::default();
        let dirs = HashSet::from(["manual".to_owned()]);
        for (name, mb) in [
            ("Manual.ZIP", 300),
            ("one.ISO", 512),
            ("clip.mp4", 1200),
            ("task.part", 32),
            ("old.dll", 32),
        ] {
            hint.file(name, mb * MIB, Some(SystemTime::UNIX_EPOCH), &dirs);
        }
        hint.file("unknown.iso", 512 * MIB, None, &dirs);
        assert_eq!(
            (
                hint.unpacked,
                hint.old_packages,
                hint.media,
                hint.unfinished
            ),
            (300 * MIB, 512 * MIB, 1200 * MIB, 32 * MIB)
        );
    }
    #[test]
    fn prior_snapshot_augments_a_new_page_without_overwriting_the_f5_baseline() {
        let root = std::env::temp_dir().join("growth-fixture");
        let entry = Entry {
            path: root.join("large_folder"),
            name: "large_folder".into(),
            is_dir: true,
            size: 4000 * MIB,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![entry.clone()]));
        page.apply(Update::Previous(vec![(entry.path.clone(), 1000 * MIB)]));
        page.apply(Update::Done);
        assert_eq!(page.entries[0].advice, Advice::Suggested);
        let mut next = Page::new(root);
        next.compare_with(&page);
        next.apply(Update::Listed(vec![entry.clone()]));
        next.apply(Update::Previous(vec![(entry.path, 1000 * MIB)]));
        next.apply(Update::Done);
        assert_eq!(next.entries[0].advice, Advice::Review);
    }

    #[test]
    fn project_folder_keeps_one_tier_on_root_index_and_parent_page() {
        // Same facts, two scopes: a project folder reached as a root-page
        // indexed finding and as a direct row on its parent page must not
        // drift between Review and Suggested, and a project folder's
        // dependency hint must not promote it at either scope.
        let root = std::env::temp_dir().join(format!("dataguard-p1-{}", std::process::id()));
        let parent = root.join("3d");
        let frontend = parent.join("frontend");
        let modules = frontend.join("node_modules");
        std::fs::create_dir_all(&modules).unwrap();
        std::fs::write(frontend.join("package.json"), b"{}").unwrap();
        std::fs::write(frontend.join("app.ts"), b"x").unwrap();
        let blob = std::fs::File::create(modules.join("blob.bin")).unwrap();
        blob.set_len(120 * MIB).unwrap();
        drop(blob);
        let scan_page = |scope: &Path, cached| {
            let mut page = Page::new(scope.to_owned());
            let mut index = None;
            crate::scan::scan_indexed(scope, &AtomicBool::new(false), cached, |msg| match msg {
                Update::Indexed(value) => index = Some(value),
                other => page.apply(other),
            });
            (page, index)
        };
        let (root_page, index) = scan_page(&root, None);
        let (parent_page, _) = scan_page(&parent, index);
        let pick = |page: &Page| {
            let i = page.direct_count();
            let _ = i;
            page.entries
                .iter()
                .position(|e| e.path == frontend)
                .map(|i| (page.entries[i].advice, page.explanation(i).to_owned()))
        };
        let root_row = pick(&root_page);
        let parent_row = pick(&parent_page);
        for path in [
            modules.join("blob.bin"),
            frontend.join("package.json"),
            frontend.join("app.ts"),
        ] {
            std::fs::remove_file(path).unwrap();
        }
        for dir in [&modules, &frontend, &parent, &root] {
            std::fs::remove_dir(dir).unwrap();
        }
        assert_eq!(
            root_row, parent_row,
            "root {root_row:?} vs parent {parent_row:?}"
        );
        assert_eq!(root_row.map(|row| row.0), Some(Advice::Review));
    }

    #[test]
    fn parent_suggestion_is_visible_without_entering_it_including_on_reuse() {
        let root = std::env::temp_dir().join(format!("directory-hints-{}", std::process::id()));
        let dir = root.join("collection");
        let sub = dir.join("bundle");
        std::fs::create_dir_all(&sub).unwrap();
        let data = sub.join("data.dat");
        let package = dir.join("Bundle.zip");
        std::fs::File::create(&data)
            .unwrap()
            .set_len(94 * MIB)
            .unwrap();
        std::fs::File::create(&package)
            .unwrap()
            .set_len(10 * MIB)
            .unwrap();
        let mut cached = None;
        for _ in 0..2 {
            let mut page = Page::new(root.clone());
            scan_indexed(
                &root,
                &AtomicBool::new(false),
                cached.take(),
                |msg| match msg {
                    Update::Indexed(index) => cached = Some(index),
                    other => page.apply(other),
                },
            );
            page.mark_ai_analyzed();
            page.filter = Filter::Advice(Advice::Suggested);
            page.rebuild();
            assert_eq!(page.visible, vec![0]);
            assert!(
                page.explanation(0).contains("10 MB"),
                "{}",
                page.explanation(0)
            );
            assert_eq!(page.totals[&Filter::All], 104 * MIB);
        }
        std::fs::remove_file(data).unwrap();
        std::fs::remove_file(package).unwrap();
        for path in [sub, dir, root] {
            std::fs::remove_dir(path).unwrap();
        }
    }
}
