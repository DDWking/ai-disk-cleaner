//! A visited folder can have evidence absent from the bounded drive scan:
//! individual files, sibling hints, AI decisions and verified duplicates.
//! Share actual rows, never the sum of a filtered view or a second copy of a
//! folder's bytes. The normal facet projection handles overlapping paths.
use super::*;
use std::{collections::VecDeque, path::Path};

#[derive(Clone)]
struct Finding {
    entry: Entry,
    reason: String,
    purpose: Option<(String, &'static str)>,
    copy: Option<Duplicate>,
}

#[derive(Default)]
pub struct SuggestionHistory(VecDeque<(PathBuf, Vec<Finding>)>);

#[derive(Default)]
pub(super) struct Rollup {
    start: Option<usize>,
    previous: HashMap<usize, Entry>,
    details: HashMap<usize, Finding>,
    pub(super) copies: HashMap<usize, Duplicate>,
}

impl SuggestionHistory {
    pub fn invalidate(&mut self, path: &Path) {
        self.0
            .retain(|(scope, _)| !crate::scan::overlaps(scope, path));
    }

    /// Record only native rows. Inherited rows stay owned by the more specific
    /// scope, so visiting a parent never re-publishes stale child evidence.
    pub fn remember(&mut self, page: &mut Page) {
        if page.status != Status::Ready || page.sample() {
            return;
        }
        if page.clear_shared() {
            page.rebuild();
        }
        if page.path.parent().is_none() {
            return;
        }
        self.0.retain(|(scope, _)| scope != &page.path);
        let rows: Vec<_> = page
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| {
                if !entry.complete || entry.size == 0 || entry.advice != Advice::Suggested {
                    return None;
                }
                Some(Finding {
                    entry: entry.clone(),
                    reason: page.explanation(i).to_owned(),
                    purpose: page
                        .purpose(i)
                        .map(|(label, source)| (label.to_owned(), source)),
                    copy: page.duplicate(i).cloned(),
                })
            })
            .collect();
        if !rows.is_empty() {
            self.0.push_back((page.path.clone(), rows));
        }
        // Bound memory independently of the number of file browser visits.
        while self.0.len() > 1
            && (self.0.len() > 64
                || self.0.iter().map(|(_, rows)| rows.len()).sum::<usize>() > 50_000)
        {
            self.0.pop_front();
        }
    }

    pub fn apply(&self, page: &mut Page, keep: &KeepList) {
        if page.status != Status::Ready || page.sample() {
            return;
        }
        let changed = page.clear_shared();
        let mut sources: Vec<_> = self
            .0
            .iter()
            .filter(|(scope, _)| scope != &page.path && scope.starts_with(&page.path))
            .collect();
        sources.sort_by_key(|(p, _)| std::cmp::Reverse(p.components().count()));
        if !sources.is_empty() {
            let mut lookup: HashMap<_, _> = page
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.path.clone(), i))
                .collect();
            let start = page.entries.len();
            let mut group_id = page
                .duplicates
                .as_ref()
                .and_then(|hits| hits.values().map(|d| d.group).max())
                .unwrap_or_default();
            for (_, rows) in sources {
                let mut groups = HashMap::new();
                for finding in rows {
                    let e = &finding.entry;
                    if keep.covers(&e.path) || model::analyze(e).1 == Advice::Protected {
                        continue;
                    }
                    let Some(i) = page.register(&mut lookup, e.clone()) else {
                        continue;
                    };
                    if i < start {
                        let old = &page.entries[i];
                        if i < page.direct
                            || !old.complete
                            || old.size != e.size
                            || old.advice == Advice::Protected
                            || page.rollup.details.contains_key(&i)
                            || page.is_duplicate(i)
                            || page
                                .decision(i)
                                .is_some_and(|d| d.advice == Some(Advice::Review))
                        {
                            continue;
                        }
                        page.rollup.previous.insert(i, old.clone());
                        page.entries[i] = e.clone();
                    } else if page.rollup.details.contains_key(&i) {
                        continue;
                    }
                    if let Some(mut hit) = finding.copy.clone() {
                        // Keep the group id distinct from this page's verified groups.
                        hit.group = *groups.entry(hit.group).or_insert_with(|| {
                            group_id += 1;
                            group_id
                        });
                        hit.reason = tr!("第 {} 组 · 内容相同，共 {} 份", hit.group, hit.copies);
                        page.rollup.copies.insert(i, hit);
                    }
                    page.rollup.start = Some(start);
                    page.rollup.details.insert(i, finding.clone());
                }
            }
        }
        if changed || page.rollup.start.is_some() {
            page.index_parents();
            page.ordered_by = None;
            page.rebuild();
        }
    }
}

impl Page {
    pub(super) fn clear_shared(&mut self) -> bool {
        let Some(start) = self.rollup.start else {
            return false;
        };
        self.entries.truncate(start);
        self.measured.retain(|i| *i < start);
        self.hints.retain(|i, _| *i < start);
        self.before_ai.retain(|i, _| *i < start);
        for (i, row) in std::mem::take(&mut self.rollup).previous {
            self.entries[i] = row;
        }
        self.index_parents();
        self.ordered_by = None;
        true
    }
    pub(super) fn duplicate(&self, i: usize) -> Option<&Duplicate> {
        self.duplicates
            .as_ref()
            .and_then(|m| m.get(&i))
            .or_else(|| self.rollup.copies.get(&i))
    }
    pub(super) fn shared_purpose(&self, i: usize) -> Option<(&str, &'static str)> {
        let (text, source) = self.rollup.details.get(&i)?.purpose.as_ref()?;
        Some((text, source))
    }
    pub(super) fn shared_reason(&self, i: usize) -> Option<&str> {
        Some(&self.rollup.details.get(&i)?.reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const GIB: u64 = 1024 * 1024 * 1024;
    const ORANGE: Filter = Filter::Advice(Advice::Suggested);
    fn entry(path: &str, gb: u64, is_dir: bool) -> Entry {
        let path = PathBuf::from(path);
        Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            is_dir,
            size: gb * GIB,
            complete: true,
            modified: Some(std::time::UNIX_EPOCH),
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }
    fn drive() -> Page {
        let mut root = Page::new("Q:/".into());
        let mut docs = entry("Q:/文档", 109, true);
        docs.complete = false;
        let mut facts = Facts::default();
        facts.observe(".git".as_ref(), true, None);
        root.apply(Update::Listed(vec![
            docs.clone(),
            entry("Q:/other.zip", 10, false),
        ]));
        root.apply(Update::Insights(vec![(docs, facts)]));
        root.apply(Update::Done);
        root.mark_ai_analyzed();
        root.filter = Filter::Advice(Advice::Protected);
        root.rebuild();
        assert_eq!(root.visible, [0]);
        root
    }
    #[test]
    fn a_protected_parent_shares_only_real_suggestions_with_the_drive() {
        let mut root = drive();
        let mut docs = Page::new("Q:/文档".into());
        docs.apply(Update::Listed(vec![
            entry("Q:/文档/a.zip", 8, false),
            entry("Q:/文档/b.iso", 6, false),
            entry("Q:/文档/.git", 1, true),
        ]));
        docs.apply(Update::Done);
        docs.mark_ai_analyzed();
        assert_eq!(docs.totals[&ORANGE], 14 * GIB);
        assert_eq!(root.totals[&ORANGE], 10 * GIB);
        docs.query = "no match".into();
        docs.rebuild();
        let keep = KeepList::default();
        let mut history = SuggestionHistory::default();
        history.remember(&mut docs);
        for _ in 0..2 {
            history.apply(&mut root, &keep);
            // Protected view lists the mixed folder itself (its
            // unclaimed remainder is in the Protected total) instead
            // of an empty list under a nonzero total.
            assert_eq!(root.visible, [0]);
            assert!(root.mixed_folder(0));
            assert_eq!(root.entries[0].advice, Advice::Protected);
            assert_eq!(root.suggested_inside(0), 14 * GIB);
            assert_eq!(root.totals[&ORANGE], 24 * GIB);
            assert_eq!(root.totals[&Filter::All], 119 * GIB);
        }
        root.filter = ORANGE;
        root.rebuild();
        // Flattened: the shared suggestion files themselves list at the
        // drive beside the direct other.zip row, each with its source
        // parent (文档); the mixed 文档 folder stays Protected.
        assert_eq!(root.visible, [1, 2, 3]);
        assert!(root.visible.iter().all(|&i| !root.browse_only(i)));
        assert_eq!(root.relative_parent(2), Some(Path::new("文档")));
        assert_eq!(root.relative_parent(3), Some(Path::new("文档")));
        root.query = "a.zip".into();
        root.rebuild();
        let shared = root
            .visible
            .iter()
            .find(|&&i| root.entries[i].name == "a.zip")
            .unwrap();
        assert_eq!(root.relative_parent(*shared), Some(Path::new("文档")));
        root.query.clear();
        root.rebuild();
        assert_eq!(root.visible, [1, 2, 3]);
        root.apply_duplicates(&[], &keep);
        history.apply(&mut root, &keep);
        assert_eq!(root.totals[&ORANGE], 24 * GIB);
        history.invalidate(Path::new("Q:/文档/a.zip"));
        history.apply(&mut root, &keep);
        assert_eq!(root.totals[&ORANGE], 10 * GIB);
        assert_eq!(root.visible, [1]);
        root.filter = Filter::Advice(Advice::Protected);
        root.rebuild();
        assert_eq!(root.visible, [0]);
        assert_eq!(root.suggested_inside(0), 0);
    }
    #[test]
    fn shared_copies_merge_into_drive_results_without_double_charging_old_files() {
        let mut root = drive();
        let mut docs = Page::new("Q:/文档".into());
        let copies = vec![
            entry("Q:/文档/a.zip", 7, false),
            entry("Q:/文档/b.zip", 7, false),
        ];
        let groups = vec![copies.clone()];
        docs.apply(Update::Listed(copies.clone()));
        docs.apply(Update::Done);
        docs.mark_ai_analyzed();
        let keep = KeepList::default();
        docs.apply_duplicates(&groups, &keep);
        let mut history = SuggestionHistory::default();
        history.remember(&mut docs);
        root.apply(Update::Insights(vec![(
            copies[0].clone(),
            Facts::default(),
        )]));
        root.finish_batch();
        root.filter = ORANGE;
        root.rebuild();
        history.apply(&mut root, &keep);
        assert_eq!(root.totals[&ORANGE], 24 * GIB);
        // Flattened at the drive: the two verified copies fold into one
        // copies group beside the direct other.zip row, and expansion
        // reveals both real paths without double-charging (24 GiB total).
        assert_eq!(root.group_count(), 1);
        assert_eq!(root.visible, [1, 2, 3]);
        assert!(root.visible.iter().all(|&i| !root.browse_only(i)));
        assert_eq!(root.suggested_inside(0), 14 * GIB);
        let group_pos = (0..root.row_count())
            .find(|&n| matches!(root.row_at(n), Some(TableRow::Group(_))))
            .expect("copies group");
        let Some(TableRow::Group(group_id)) = root.row_at(group_pos) else {
            panic!("group row");
        };
        assert_eq!(root.result_group(group_id).unwrap().members, [2, 3]);
        assert!(root.toggle_group(group_pos));
        assert_eq!(root.row_at(group_pos + 1), Some(TableRow::Child(2)));
        assert_eq!(root.row_at(group_pos + 2), Some(TableRow::Child(3)));
        // On the 文档 page itself the same-layer copies still fold.
        docs.filter = ORANGE;
        docs.rebuild();
        assert_eq!(docs.group_count(), 1);
        root.apply_duplicates(&groups, &keep);
        history.apply(&mut root, &keep);
        assert_eq!(root.totals[&ORANGE], 24 * GIB);
        assert_eq!(root.group_count(), 1);
        assert_eq!(root.visible.len(), 3);
    }

    #[test]
    fn existing_folder_and_its_child_share_bytes_without_merging_unrelated_drives() {
        let mut root = drive();
        let folder = entry("Q:/文档/Downloads", 15, true);
        root.apply(Update::Insights(vec![(folder.clone(), Facts::default())]));
        root.finish_batch();
        let mut docs = Page::new("Q:/文档".into());
        docs.apply(Update::Listed(vec![folder]));
        docs.apply(Update::Done);
        let mut nested = Page::new("Q:/文档/Downloads".into());
        nested.apply(Update::Listed(vec![entry(
            "Q:/文档/Downloads/old.zip",
            14,
            false,
        )]));
        nested.apply(Update::Done);
        let mut another = Page::new("R:/文档".into());
        another.apply(Update::Listed(vec![entry("R:/文档/other.zip", 20, false)]));
        another.apply(Update::Done);
        let mut history = SuggestionHistory::default();
        history.remember(&mut nested);
        history.remember(&mut docs);
        history.remember(&mut another);
        root.filter = ORANGE;
        root.rebuild();
        history.apply(&mut root, &KeepList::default());
        assert_eq!(root.totals[&ORANGE], 25 * GIB);
        assert_eq!(root.visible.len(), 2);
        root.query = "old.zip".into();
        root.rebuild();
        assert_eq!(root.totals[&ORANGE], 14 * GIB);
        assert_eq!(root.visible.len(), 1);
        root.refresh_protection(&KeepList::default());
        assert!(root.visible.is_empty());
    }
}
