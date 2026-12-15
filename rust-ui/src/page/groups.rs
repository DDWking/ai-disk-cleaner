//! Result groups are only a table presentation. `visible` always contains real
//! paths, so filtering, recognition, the basket and cleanup never see a header.
use super::{Advice, Filter, Kind, Page, Sort, Status};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TableRow {
    Entry(usize),
    Child(usize),
    Group(usize),
}
impl TableRow {
    pub fn entry(self) -> Option<usize> {
        match self {
            Self::Entry(i) | Self::Child(i) => Some(i),
            Self::Group(_) => None,
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
enum Family<'a> {
    Copies(usize),
    Cache(String),
    CodexGit(&'a Path),
}

fn codex_temp(dir: &Path) -> bool {
    dir.file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case(".tmp"))
        && dir
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|s| s.eq_ignore_ascii_case(".codex"))
}

fn git_temp_parent(entry: &crate::model::Entry) -> Option<&Path> {
    // Match the six-character temporary suffix only in Codex's own .tmp.
    // Leave ordinary names such as git-config or git-remote on their own.
    let suffix = entry.name.strip_prefix("git-")?;
    if suffix.len() != 6
        || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        || suffix.bytes().all(|b| b.is_ascii_lowercase())
    {
        return None;
    }
    entry.path.parent().filter(|p| codex_temp(p))
}

#[derive(Default)]
pub struct ResultGroup {
    pub copies: Option<CopyInfo>,
    pub title: String,
    pub members: Vec<usize>,
    pub bytes: u64,
    pub latest: Option<SystemTime>,
    pub expanded: bool,
}

#[derive(Default)]
pub(super) struct Layout {
    groups: HashMap<usize, ResultGroup>,
    rows: Vec<TableRow>,
    copy_locations: HashMap<usize, String>,
    pub(super) open: HashSet<PathBuf>,
}

/// Information shared by verified copies. Directory groups do not have it.
pub struct CopyInfo {
    pub context: Option<String>,
}

impl Page {
    pub fn copy_location(&self, i: usize) -> Option<&str> {
        self.layout.copy_locations.get(&i).map(String::as_str)
    }
    /// Drop the common prefix only in the visible label. The real paths stay
    /// intact for the accessible name, hover, details, preview and selection.
    fn describe_copies(&mut self, members: &[usize]) -> CopyInfo {
        let first = &self.entries[members[0]];
        let mut common = first.path.parent().unwrap_or(&self.path);
        let mut same_name = true;
        for &i in members {
            let e = &self.entries[i];
            same_name &= e.name == first.name;
            while !e.path.starts_with(common) {
                let Some(parent) = common.parent() else { break };
                common = parent;
            }
        }
        let context = common
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        for &i in members {
            let e = &self.entries[i];
            let path = if same_name {
                e.path.parent().unwrap_or(&e.path)
            } else {
                &e.path
            };
            let suffix = path.strip_prefix(common).unwrap_or(path);
            let label = if suffix.as_os_str().is_empty() {
                crate::tr!("直接位于 {}", common.display())
            } else {
                suffix.to_string_lossy().into_owned()
            };
            self.layout.copy_locations.insert(i, label);
        }
        CopyInfo { context }
    }
    pub fn row_count(&self) -> usize {
        if self.layout.groups.is_empty() {
            self.visible.len()
        } else {
            self.layout.rows.len()
        }
    }
    pub fn row_at(&self, n: usize) -> Option<TableRow> {
        if self.layout.groups.is_empty() {
            self.visible.get(n).copied().map(TableRow::Entry)
        } else {
            self.layout.rows.get(n).copied()
        }
    }
    pub fn group_count(&self) -> usize {
        self.layout.groups.len()
    }
    pub fn result_group(&self, id: usize) -> Option<&ResultGroup> {
        self.layout.groups.get(&id)
    }
    /// Only splice the affected rows; no re-sort, disk access or scan on click.
    pub fn toggle_group(&mut self, n: usize) -> bool {
        let Some(TableRow::Group(id)) = self.row_at(n) else {
            return false;
        };
        let Some(group) = self.layout.groups.get_mut(&id) else {
            return false;
        };
        let pos = n + 1;
        if group.expanded {
            self.layout.open.remove(&self.entries[id].path);
            self.layout.rows.drain(pos..pos + group.members.len());
        } else {
            self.layout.open.insert(self.entries[id].path.clone());
            self.layout
                .rows
                .splice(pos..pos, group.members.iter().copied().map(TableRow::Child));
        }
        group.expanded = !group.expanded;
        true
    }
    /// Resolve a real result to a table position, opening only its own group.
    /// A collapsed group also shifts the displayed position of unrelated rows.
    pub fn reveal_row(&mut self, visible_index: usize) -> Option<usize> {
        let &target = self.visible.get(visible_index)?;
        if self.layout.groups.is_empty() {
            return Some(visible_index);
        }
        for (pos, &row) in self.layout.rows.iter().enumerate() {
            if row.entry() == Some(target) {
                return Some(pos);
            }
            if let TableRow::Group(id) = row {
                let group = self.result_group(id)?;
                if !group.expanded
                    && let Some(offset) = group.members.iter().position(|&i| i == target)
                {
                    return self.toggle_group(pos).then_some(pos + 1 + offset);
                }
            }
        }
        None
    }
    // For names that vary within a group, keep each real name in the first line.
    pub fn grouped_name_is_shared(&self, i: usize) -> bool {
        git_temp_parent(&self.entries[i]).is_none()
    }
    pub(super) fn arrange_rows(&mut self) {
        self.layout.rows.clear();
        self.layout.groups.clear();
        self.layout.copy_locations.clear();
        let show_copies = self.filter.active(Filter::Advice(Advice::Suggested))
            && self
                .duplicates
                .as_ref()
                .is_some_and(|hits| !hits.is_empty());
        let show_directories = (self.filter != Filter::All && self.entries.len() > self.direct)
            || codex_temp(&self.path);
        if self.status != Status::Ready
            || !self.query.trim().is_empty()
            || self.visible.len() < 2
            || (!show_copies && !show_directories)
        {
            return;
        }
        let mut buckets = HashMap::new();
        for &i in &self.visible {
            let e = &self.entries[i];
            if !e.complete || e.advice == Advice::Protected {
                continue;
            }
            if !e.is_dir {
                // A matching filename or length never constitutes a duplicate.
                if show_copies && let Some(hit) = self.duplicates.as_ref().and_then(|m| m.get(&i)) {
                    buckets
                        .entry((
                            Family::Copies(hit.group),
                            Kind::Other,
                            Advice::Suggested,
                            "",
                        ))
                        .or_insert_with(Vec::new)
                        .push(i);
                }
                continue;
            }
            let family = if let Some(parent) = git_temp_parent(e) {
                Family::CodexGit(parent)
            } else if i >= self.direct && e.kind == Kind::Cache {
                Family::Cache(e.name.to_ascii_lowercase())
            } else {
                continue;
            };
            let purpose = self.purpose(i).map_or(e.kind.label(), |(text, _)| text);
            buckets
                .entry((family, e.kind, e.advice, purpose))
                .or_insert_with(Vec::new)
                .push(i);
        }
        let mut children = HashSet::new();
        let mut groups = HashMap::new();
        // Finish borrowing labels and paths before building display metadata.
        let candidates: Vec<_> = buckets
            .into_iter()
            .filter_map(|((family, ..), members)| {
                let copies = matches!(family, Family::Copies(_));
                if copies {
                    // A facet can hide a sibling. Do not show a misleading partial total.
                    if members.len() < 2
                        || self.duplicates.as_ref()?.get(&members[0])?.copies != members.len()
                    {
                        return None;
                    }
                } else if members.len() < 3 {
                    return None;
                }
                Some((copies, matches!(family, Family::CodexGit(_)), members))
            })
            .collect();
        for (copies, git, members) in candidates {
            // The first path, unlike a scan index, is stable if the page has
            // to be reloaded from disk on the way back.
            let id = *members
                .iter()
                .min_by_key(|&&i| &self.entries[i].path)
                .unwrap();
            let mut group = ResultGroup {
                copies: copies.then(|| self.describe_copies(&members)),
                title: if git {
                    crate::tr!("Codex Git 临时目录").into()
                } else {
                    self.entries[id].name.clone()
                },
                members,
                expanded: self.layout.open.contains(&self.entries[id].path),
                ..Default::default()
            };
            for &i in &group.members {
                let e = &self.entries[i];
                group.bytes = group.bytes.saturating_add(e.size);
                group.latest = group.latest.max(e.modified);
                if i != id {
                    children.insert(i);
                }
            }
            groups.insert(id, group);
        }
        if groups.is_empty() {
            return;
        }
        let mut top: Vec<_> = self
            .visible
            .iter()
            .copied()
            .filter(|i| !children.contains(i))
            .collect();
        if self.sort == Sort::Name {
            top.sort_by(|&i, &j| {
                let name = |n: usize| groups.get(&n).map_or(&self.entries[n].name, |g| &g.title);
                let cmp = name(i).cmp(name(j));
                if self.ascending { cmp } else { cmp.reverse() }
            });
        } else if matches!(self.sort, Sort::Size | Sort::Date) {
            top.sort_by(|&i, &j| {
                let value = |n: usize| {
                    let e = &self.entries[n];
                    groups
                        .get(&n)
                        .map_or((e.size, e.modified), |g| (g.bytes, g.latest))
                };
                let (a, b) = (value(i), value(j));
                let cmp = if self.sort == Sort::Size {
                    a.0.cmp(&b.0)
                } else {
                    a.1.cmp(&b.1)
                };
                (if self.ascending { cmp } else { cmp.reverse() })
                    .then_with(|| self.entries[i].name.cmp(&self.entries[j].name))
            });
        }
        for i in top {
            if let Some(group) = groups.get(&i) {
                self.layout.rows.push(TableRow::Group(i));
                if group.expanded {
                    self.layout
                        .rows
                        .extend(group.members.iter().copied().map(TableRow::Child));
                }
            } else {
                self.layout.rows.push(TableRow::Entry(i));
            }
        }
        self.layout.groups = groups;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{basket::Basket, keep::KeepList, model::Entry, scan::Update};
    use std::time::{Duration, UNIX_EPOCH};
    fn example() -> Page {
        let mut page = Page::new(PathBuf::from("Q:/"));
        let folder = |s: &str, size: u64| {
            let path = PathBuf::from(s);
            Entry {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                path,
                is_dir: true,
                complete: true,
                size,
                modified: Some(UNIX_EPOCH + Duration::from_secs(size)),
                kind: Kind::Cache,
                advice: Advice::Clean,
            }
        };
        page.apply(Update::Listed(vec![folder("Q:/Studio", 500)]));
        let rows: Vec<_> = [
            ("A/GPUCache", 20),
            ("B/GPUCache", 35),
            ("C/GPUCache", 5),
            ("D/Code Cache", 40),
        ]
        .into_iter()
        .map(|(s, n)| (folder(&format!("Q:/Studio/{s}"), n), Default::default()))
        .collect();
        let roles = rows
            .iter()
            .map(|(e, _)| {
                let role = if e.name == "GPUCache" {
                    crate::identity::Role::Gpu
                } else {
                    crate::identity::Role::Code
                };
                (e.path.clone(), role)
            })
            .collect();
        page.apply(Update::Identities(roles));
        page.apply(Update::Insights(rows));
        page.apply(Update::Done);
        page.filter = Filter::Advice(Advice::Clean);
        page.rebuild();
        page
    }
    #[test]
    fn collapsed_group_preserves_real_candidates_and_selection_through_search_and_sort() {
        let mut page = example();
        let keep = KeepList::default();
        let mut basket = Basket::default();
        assert_eq!(page.row_count(), 2);
        let Some(TableRow::Group(id)) = page.row_at(0) else {
            panic!("aggregate must sort ahead of 40")
        };
        assert_eq!(page.result_group(id).unwrap().bytes, 60);
        assert_eq!(page.totals[&page.filter], 100);
        assert_eq!(page.recognition_items(10).len(), 4);
        assert!(page.toggle_group(0));
        assert!(basket.is_empty());
        assert_eq!(page.row_count(), 5);
        assert_eq!(page.row_at(1), Some(TableRow::Child(2)));
        basket.toggle(&page.entries[2], &keep);
        assert!(page.toggle_group(0));
        assert_eq!((basket.len(), basket.bytes()), (1, 35));
        page.query = "GPUCache".into();
        page.rebuild();
        assert_eq!((page.group_count(), page.row_count()), (0, 3));
        assert_eq!(page.row_at(0), Some(TableRow::Entry(2)));
        page.query.clear();
        page.rebuild();
        page.batch_clean(&mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (4, 100));
        assert!(page.toggle_group(0));
        page.ascending = true;
        page.rebuild();
        assert_eq!(page.row_at(1), Some(TableRow::Group(id)));
        assert_eq!(page.row_at(2), Some(TableRow::Child(3)));
        page.sort = Sort::Date;
        page.ascending = false;
        page.rebuild();
        assert_eq!(page.row_at(0), Some(TableRow::Entry(4)));
        assert_eq!(page.row_at(1), Some(TableRow::Group(id)));
        assert_eq!(page.row_count(), 5);
    }
    #[test]
    fn grouping_respects_purpose_protection_and_completed_measurements() {
        let mut page = example();
        page.filter = Filter::Kind(Kind::Cache);
        page.entries[1].advice = Advice::Protected;
        page.rebuild();
        assert_eq!(page.group_count(), 0);
        page.entries[1].advice = Advice::Clean;
        page.entries[1].complete = false;
        page.rebuild();
        assert_eq!(page.group_count(), 0);
        page.entries[1].complete = true;
        page.rebuild();
        assert_eq!(page.group_count(), 1);
        page.imported.insert(
            page.entries[1].path.clone(),
            crate::legacy::Label {
                text: "不同的自定义用途".into(),
                source: crate::legacy::Source::User,
            },
        );
        page.rebuild();
        assert_eq!(page.group_count(), 0);
        page.filter = Filter::All;
        page.rebuild();
        assert_eq!(page.row_count(), 1);
        assert_eq!(page.row_at(0), Some(TableRow::Entry(0)));
    }
    fn temp_page(root: &str) -> Page {
        let mut page = Page::new(PathBuf::from(root));
        let rows = [
            "git-0BQwTA",
            "git-27EFJQ",
            "git-2GcOoR",
            "git-config",
            "git-87AAaa",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Entry {
            path: page.path.join(name),
            name: name.into(),
            is_dir: i != 4,
            complete: true,
            size: [20, 30, 10, 35, 1][i],
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        })
        .collect();
        page.apply(Update::Listed(rows));
        page.apply(Update::Done);
        page
    }
    #[test]
    fn codex_git_in_all_preserves_actual_rows_and_reveals_the_target_after_folding() {
        let mut page = temp_page("Q:/workspace/.codex/.tmp");
        assert_eq!(page.visible, [3, 1, 0, 2, 4]);
        assert_eq!(page.row_count(), 3);
        assert_eq!(page.row_at(0), Some(TableRow::Group(0)));
        assert_eq!(page.result_group(0).unwrap().bytes, 60);
        assert_eq!(page.totals[&Filter::All], 96);
        assert_eq!(page.reveal_row(0), Some(1));
        assert_eq!(page.reveal_row(4), Some(2));
        assert_eq!(page.row_count(), 3);
        assert_eq!(page.reveal_row(3), Some(3));
        assert_eq!(page.row_at(3), Some(TableRow::Child(2)));
        assert_eq!(page.reveal_row(1), Some(1));
        assert_eq!(page.row_at(1), Some(TableRow::Child(1)));
        assert_eq!(page.reveal_row(4), Some(5));
        page.query = "27EFJQ".into();
        page.rebuild();
        assert_eq!(page.row_count(), 1);
        assert_eq!(page.row_at(0), Some(TableRow::Entry(1)));
        page.query.clear();
        page.filter = Filter::Advice(Advice::Clean);
        page.rebuild();
        assert_eq!(page.group_count(), 1);
        page.entries[1].advice = Advice::Protected;
        page.filter = Filter::All;
        page.rebuild();
        assert_eq!(page.row_count(), 5);
    }
    #[test]
    fn restore_view_after_revisit_or_eviction_uses_paths_not_old_indices() {
        let mut page = temp_page("Q:/workspace/.codex/.tmp");
        assert!(page.toggle_group(0));
        page.filter = Filter::Advice(Advice::Clean);
        page.sort = Sort::Name;
        page.ascending = true;
        page.rebuild();
        let original = page.view(-76.0);
        page.query = "27EFJQ".into();
        page.rebuild();
        let search = page.view(-12.0);
        let mut rows = page.entries.clone();
        rows.reverse();
        let mut restored = Page::new(page.path.clone());
        restored.restore_view(original);
        restored.apply(Update::Listed(rows));
        restored.apply(Update::Done);
        assert_eq!(restored.filter, Filter::Advice(Advice::Clean));
        assert_eq!(restored.sort, Sort::Name);
        assert!(restored.ascending);
        assert_eq!(restored.offset, -76.0);
        assert_eq!(restored.row_count(), 6);
        assert_eq!(restored.row_at(1), Some(TableRow::Child(4)));
        restored.restore_view(search);
        assert_eq!(restored.query, "27EFJQ");
        assert_eq!(restored.offset, -12.0);
        assert_eq!(restored.row_count(), 1);
        assert_eq!(restored.row_at(0), Some(TableRow::Entry(3)));
    }
    #[test]
    fn git_names_in_other_directories_remain_separate() {
        for root in [
            "Q:/workspace/.tmp",
            "Q:/.codex/worktrees",
            "Q:/.codex/.tmp/other",
        ] {
            let page = temp_page(root);
            assert_eq!(page.group_count(), 0);
            assert_eq!(page.row_count(), 5);
        }
    }
    #[test]
    fn only_verified_content_folds_and_variant_paths_survive_sort_and_search() {
        let mut page = Page::new(PathBuf::from("Q:/"));
        let mut top = Entry {
            name: "SteamLibrary".into(),
            path: page.path.join("SteamLibrary"),
            size: 100_000_000,
            complete: true,
            modified: None,
            is_dir: true,
            kind: Kind::Games,
            advice: Advice::Review,
        };
        page.apply(Update::Listed(vec![top.clone()]));
        page.apply(Update::Done);
        top.is_dir = false;
        top.name = "recording.mp4".into();
        top.size = 9 * 1024 * 1024;
        let file = |dir: &str| Entry {
            path: top.path.join("Clips/Example").join(dir).join(&top.name),
            ..top.clone()
        };
        let a = vec![file("Alpha/audio"), file("Beta/audio"), file("Gamma/audio")];
        let b = vec![file("Delta/audio"), file("Epsilon/audio")];
        page.filter = Filter::Advice(Advice::Suggested);
        let mut installed = file("unused");
        installed.path = top.path.join("steamapps/common/Example/recording.mp4");
        page.apply_duplicates(
            &[vec![installed.clone(), a[0].clone()]],
            &KeepList::default(),
        );
        assert_eq!(page.group_count(), 0);
        assert_eq!(page.entries.len(), 1);
        let mut mixed = a.clone();
        mixed.push(installed.clone());
        page.apply_duplicates(&[mixed, b], &KeepList::default());
        assert!(!page.entries.iter().any(|e| e.path == installed.path));
        assert_eq!(page.group_count(), 2);
        let Some(TableRow::Group(id)) = page.row_at(0) else {
            panic!("largest group first")
        };
        let group = page.result_group(id).unwrap();
        assert_eq!(group.bytes, top.size * 3);
        let info = group.copies.as_ref().unwrap();
        assert_eq!(info.context.as_deref(), Some("Example"));
        assert_eq!(
            Path::new(page.copy_location(id).unwrap()),
            Path::new("Alpha/audio")
        );
        assert!(page.toggle_group(0));
        page.ascending = true;
        page.rebuild();
        assert!(page.result_group(id).unwrap().expanded);
        page.query = "Gamma".into();
        page.rebuild();
        assert_eq!(page.group_count(), 0);
        let Some(TableRow::Entry(index)) = page.row_at(0) else {
            panic!("individual match")
        };
        assert_eq!(page.entries[index].path, a[2].path);
        page.query.clear();
        page.filter = Filter::All;
        page.rebuild();
        assert_eq!(page.row_count(), 1);
        assert!(page.copy_location(id).is_none());
    }
    #[test]
    fn two_direct_renamed_copies_keep_both_names_and_real_paths() {
        let mut page = Page::new(PathBuf::from("Q:/Library"));
        let files: Vec<_> = ["photo.png", "saved.png"]
            .into_iter()
            .map(|name| Entry {
                path: page.path.join(name),
                name: name.into(),
                complete: true,
                modified: None,
                size: 10 * 1024 * 1024,
                is_dir: false,
                kind: Kind::Media,
                advice: Advice::Review,
            })
            .collect();
        page.apply(Update::Listed(files.clone()));
        page.apply(Update::Done);
        page.filter = Filter::Advice(Advice::Suggested);
        page.apply_duplicates(&[files], &KeepList::default());
        assert_eq!(page.row_count(), 1);
        assert_eq!(page.copy_location(0), Some("photo.png"));
        assert_eq!(page.copy_location(1), Some("saved.png"));
        assert_eq!(page.reveal_row(1), Some(2));
        assert_eq!(
            page.row_at(2).and_then(TableRow::entry),
            Some(page.visible[1])
        );
    }
}
