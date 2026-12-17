//! One row per path. The first `direct` rows are the actual directory listing;
//! the rest are bounded, searchable findings, never additional disk usage.
use super::*;
use crate::basket::Basket;
use std::path::Path;

#[derive(Default)]
pub(super) struct Inside {
    clean: u64,
    suggested: u64,
    mixed: bool,
}

impl Page {
    pub fn direct_count(&self) -> usize {
        self.direct
    }
    pub fn clean_inside(&self, i: usize) -> u64 {
        self.inside.get(&i).map_or(0, |s| s.clean)
    }
    pub fn suggested_inside(&self, i: usize) -> u64 {
        self.inside.get(&i).map_or(0, |s| s.suggested)
    }
    pub fn mixed_folder(&self, i: usize) -> bool {
        self.inside.get(&i).is_some_and(|s| s.mixed)
    }
    // The folder remains locked for selection, recognition and cleanup. Only
    // its individual findings have an advice facet; the folder is for browsing.
    fn display_advice(&self, i: usize) -> Option<Advice> {
        let advice = self.entries[i].advice;
        (advice != Advice::Protected || !self.mixed_folder(i)).then_some(advice)
    }
    pub fn advice_label(&self, i: usize) -> &'static str {
        self.display_advice(i)
            .map_or_else(|| tr!("仅处理子项"), Advice::label)
    }
    fn summarize_inside(&mut self) {
        self.inside.clear();
        // Aggregate before filtering or sorting: hiding a sibling must not turn
        // a mixed folder back into a protected result. Each advice counts only
        // the outermost complete finding on a branch, never the folder total.
        for (&i, &parent) in &self.parents {
            let e = &self.entries[i];
            if !e.complete || e.size == 0 || !matches!(e.advice, Advice::Clean | Advice::Suggested)
            {
                continue;
            }
            let mut ancestor = Some(parent);
            while let Some(p) = ancestor {
                let folder = &self.entries[p];
                // An actionable parent (Clean/Suggested) owns its entire
                // subtree for this path scope, even when a descendant carries
                // a different recommendation. Never count the same bytes in
                // two summary buckets.
                if folder.complete
                    && folder.size > 0
                    && matches!(folder.advice, Advice::Clean | Advice::Suggested)
                {
                    break;
                }
                let summary = self.inside.entry(p).or_default();
                let bytes = if e.advice == Advice::Clean {
                    &mut summary.clean
                } else {
                    &mut summary.suggested
                };
                *bytes = bytes.saturating_add(e.size);
                ancestor = self.parents.get(&p).copied();
            }
        }
        // An explicitly kept subtree has no eligible children. A kept sibling
        // can still lock its parent; preserve intrinsically protected paths.
        for (&i, summary) in &mut self.inside {
            let e = &self.entries[i];
            summary.mixed =
                e.advice == Advice::Protected && model::analyze(e).1 != Advice::Protected;
        }
    }
    pub fn decision(&self, i: usize) -> Option<&Decision> {
        let e = self.entries.get(i)?;
        if !e.complete || self.imported.contains_key(&e.path) {
            return None;
        }
        self.purposes.get(&e.path)
    }
    pub(super) fn local(&self, i: usize) -> (Kind, Advice, &'static str) {
        let e = &self.entries[i];
        if self.stats.inside_application {
            return model::component();
        }
        let (kind, advice, reason) = match self.facts.get(&i) {
            Some(facts) => insight::classify(e, facts),
            None => model::analyze(e),
        };
        let kind = self
            .identities
            .get(&e.path)
            .map_or(kind, |role| role.kind());
        (kind, advice, reason)
    }
    pub(super) fn refresh_decisions(&mut self) {
        self.changed_decisions = false;
        for (i, (kind, advice)) in self.before_ai.drain() {
            self.entries[i].kind = kind;
            self.entries[i].advice = advice;
        }
        if self.sort == Sort::Kind {
            self.ordered_by = None;
        }
        if self.purposes.is_empty() {
            return;
        }
        // AI descriptions stay available on every row (purpose/reason text
        // is read from `purposes` directly), but a decision must not rewrite
        // a parent folder's tier: flipping one ancestor used to release or
        // cover hundreds of descendants at once and reshuffle their groups.
        // Parents keep their local-rule kind/advice; only leaf rows take the
        // AI kind/advice, and library-guarded rows never take AI advice.
        let parents: std::collections::HashSet<usize> = self.parents.values().copied().collect();
        for (i, e) in self.entries.iter_mut().enumerate() {
            if !e.is_dir
                || !e.complete
                || e.advice == Advice::Protected
                || parents.contains(&i)
                || self.imported.contains_key(&e.path)
            {
                continue;
            }
            let Some(d) = self.purposes.get(&e.path) else {
                continue;
            };
            self.before_ai.insert(i, (e.kind, e.advice));
            if let Some(kind) = d.kind.filter(|k| *k != Kind::Other)
                && !self
                    .identities
                    .get(&e.path)
                    .is_some_and(|r| r.specific() || r.kind() == Kind::Cache)
            {
                e.kind = kind;
            }
            // Only a local rule can grant the green batch-selection tier,
            // and never on a library-guarded path (originals/backup/preview).
            if model::library_guard(&e.path).is_none()
                && let Some(a @ (Advice::Suggested | Advice::Review)) = d.advice
            {
                e.advice = a;
            }
        }
    }
    pub(super) fn index_parents(&mut self) {
        self.parents.clear();
        if self.entries.len() == self.direct {
            return;
        }
        let dirs: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.is_dir)
            .map(|(i, e)| (e.path.as_path(), i))
            .collect();
        for (i, e) in self.entries.iter().enumerate().skip(self.direct) {
            if let Some(parent) = e.path.ancestors().skip(1).find_map(|p| dirs.get(p)) {
                self.parents.insert(i, *parent);
            }
        }
    }
    pub(super) fn protect_parents(&mut self) {
        for &i in self.parents.keys() {
            if self.entries[i].advice != Advice::Protected {
                continue;
            }
            let mut child = i;
            while let Some(&parent) = self.parents.get(&child) {
                self.entries[parent].advice = Advice::Protected;
                child = parent;
            }
        }
    }
    pub(super) fn register(
        &mut self,
        lookup: &mut HashMap<PathBuf, usize>,
        e: Entry,
    ) -> Option<usize> {
        if let Some(&i) = lookup.get(&e.path) {
            return (self.entries[i].is_dir == e.is_dir).then_some(i);
        }
        if self.stats.inside_application {
            return None;
        }
        let mut relative = e.path.strip_prefix(&self.path).ok()?.iter();
        let top = self.path.join(relative.next()?);
        let top_index = *lookup.get(&top)?;
        if self
            .facts
            .get(&top_index)
            .is_some_and(|f| f.application(&top))
        {
            return None;
        }
        let parent = &self.entries[top_index];
        if !parent.is_dir || relative.next().is_none() || e.size > parent.size {
            return None;
        }
        let i = self.entries.len();
        lookup.insert(e.path.clone(), i);
        if e.is_dir {
            self.measured.insert(i);
        }
        self.entries.push(e);
        Some(i)
    }
    pub(super) fn merge_insights(&mut self, rows: Vec<(Entry, Facts)>, keep: &KeepList) {
        if self.sample() || rows.is_empty() {
            return;
        }
        let mut lookup: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.path.clone(), i))
            .collect();
        for (e, facts) in rows {
            if let Some(i) = self.register(&mut lookup, e) {
                self.facts.insert(i, facts);
                let (kind, advice, _) = self.local(i);
                let entry = &mut self.entries[i];
                entry.kind = kind;
                entry.advice = if keep.covers(&entry.path) {
                    Advice::Protected
                } else {
                    advice
                };
            }
        }
        self.indexed_len = self.entries.len();
        self.index_parents();
        self.protect_parents();
        self.ordered_by = None;
        self.needs_rebuild = true;
    }
    pub fn duplicates_checked(&self) -> bool {
        self.duplicates.is_some()
    }
    pub fn is_duplicate(&self, i: usize) -> bool {
        self.duplicate(i).is_some()
    }
    pub(super) fn clear_duplicates(&mut self) {
        let Some(hits) = self.duplicates.take() else {
            return;
        };
        // Only files were appended; existing rows and their indices stay stable.
        for (i, hit) in hits {
            self.entries[i].advice = hit.previous;
        }
        self.entries.truncate(self.indexed_len);
        self.parents.retain(|&i, _| i < self.indexed_len);
        self.ordered_by = None;
    }
    /// Only groups verified by the content checker belong here; sibling name
    /// hints alone never create a duplicate. Reuse current-level file rows.
    pub fn apply_duplicates(&mut self, groups: &[Vec<Entry>], keep: &KeepList) {
        if self.status != Status::Ready || self.sample() {
            return;
        }
        self.clear_shared();
        self.clear_duplicates();
        let mut hits = HashMap::new();
        if !self.stats.inside_application && !groups.is_empty() {
            let mut lookup: HashMap<_, _> = self
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.path.clone(), i))
                .collect();
            for (number, group) in groups.iter().enumerate() {
                let group: Vec<_> = group
                    .iter()
                    .filter(|e| crate::duplicates::eligible_path(&e.path))
                    .collect();
                if group.len() < 2 {
                    continue;
                }
                // A stale or protected sibling must not turn the remaining
                // file into an apparent duplicate without a second copy.
                let mut paths = BTreeSet::new();
                let eligible = group.iter().all(|file| {
                    if file.is_dir
                        || !file.complete
                        || file.advice == Advice::Protected
                        || file.size != group[0].size
                        || !paths.insert(&file.path)
                        || keep.covers(&file.path)
                        || model::analyze(file).1 == Advice::Protected
                    {
                        return false;
                    }
                    if let Some(&i) = lookup.get(&file.path) {
                        let current = &self.entries[i];
                        return !current.is_dir
                            && current.complete
                            && current.advice != Advice::Protected
                            && current.size == file.size
                            && current.modified == file.modified
                            && !hits.contains_key(&i);
                    }
                    let Ok(relative) = file.path.strip_prefix(&self.path) else {
                        return false;
                    };
                    let mut components = relative.iter();
                    let Some(top) = components.next() else {
                        return false;
                    };
                    components.next().is_some()
                        && lookup.get(&self.path.join(top)).is_some_and(|&i| {
                            let parent = &self.entries[i];
                            parent.is_dir
                                && file.size <= parent.size
                                && !self
                                    .facts
                                    .get(&i)
                                    .is_some_and(|f| f.application(&parent.path))
                        })
                });
                if !eligible {
                    continue;
                }
                let reason = tr!("第 {} 组 · 内容相同，共 {} 份", number + 1, group.len());
                for &file in &group {
                    let Some(i) = self.register(&mut lookup, file.clone()) else {
                        continue;
                    };
                    let entry = &mut self.entries[i];
                    hits.insert(
                        i,
                        Duplicate {
                            group: number + 1,
                            copies: group.len(),
                            previous: entry.advice,
                            reason: reason.clone(),
                        },
                    );
                    entry.advice = Advice::Suggested;
                }
            }
            self.index_parents();
            self.ordered_by = None;
        }
        self.duplicates = Some(hits);
        self.rebuild();
    }
    fn matches_text(&self, i: usize, q: &str) -> bool {
        let e = &self.entries[i];
        let hit = |s: &str| s.contains(q) || s.to_lowercase().contains(q);
        hit(&e.name)
            || hit(&e.path.to_string_lossy())
            || hit(e.kind.label())
            || hit(self.advice_label(i))
            || self.purpose(i).is_some_and(|(text, _)| hit(text))
            || self
                .decision(i)
                .is_some_and(|d| hit(&d.reason) || hit(&d.risk))
            || hit(self.explanation(i))
    }
    fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parents.get(&i).copied(), |p| {
            self.parents.get(p).copied()
        })
    }
    pub(super) fn project(&mut self) {
        self.totals.clear();
        self.summarize_inside();
        self.visible.clear();
        let query = self.query.trim().to_lowercase();
        let search = !query.is_empty();
        let matches: Vec<_> = if search {
            (0..self.entries.len())
                .map(|i| self.matches_text(i, &query))
                .collect()
        } else {
            vec![]
        };
        let (advice, kind) = match self.filter {
            Filter::All => (None, None),
            Filter::Advice(a) => (Some(a), None),
            Filter::Kind(k) => (None, Some(k)),
            Filter::Both(a, k) => (Some(a), Some(k)),
        };
        // Precompute one small coverage mask per entry in O(entries * depth).
        // Bit 0 Clean, bit 1 Suggested, bit 2 Review, bit 3 Protected.
        // An actionable Clean/Suggested ancestor owns its whole subtree; Review
        // and Protected only fold their own advice to keep independently
        // handleable caches visible inside mixed/protected containers.
        let bit = |a: Advice| match a {
            Advice::Clean => 1u8,
            Advice::Suggested => 2,
            Advice::Review => 4,
            Advice::Protected => 8,
        };
        let mut masks = vec![0u8; self.entries.len()];
        for (i, slot) in masks.iter_mut().enumerate().skip(self.direct) {
            let mut mask = 0u8;
            for p in self.ancestors(i) {
                if search && !matches[p] {
                    continue;
                }
                if let Some(parent_advice) = self.display_advice(p) {
                    mask |= match parent_advice {
                        Advice::Clean | Advice::Suggested => 0b0111,
                        other => bit(other),
                    };
                }
            }
            *slot = mask;
        }
        // Residual partition: deepest rows claim their bytes first; each
        // ancestor keeps only what no registered descendant claimed. Real
        // directory sizes and the basket's outermost-selection dedup are
        // untouched — this only changes how facet totals are attributed.
        let residual = {
            let len = self.entries.len();
            let mut residual = vec![0u64; len];
            if len > self.direct {
                let mut depth = vec![0u32; len];
                let mut deepest = 0u32;
                for i in self.direct..len {
                    if let Some(&parent) = self.parents.get(&i) {
                        depth[i] = depth[parent] + 1;
                        deepest = deepest.max(depth[i]);
                    }
                }
                let mut claimed = vec![0u64; len];
                for level in (0..=deepest).rev() {
                    for i in 0..len {
                        if depth[i] != level || self.entries[i].size == 0 {
                            continue;
                        }
                        residual[i] = self.entries[i].size.saturating_sub(claimed[i]);
                        if let Some(&parent) = self.parents.get(&i) {
                            claimed[parent] = claimed[parent]
                                .saturating_add(self.entries[i].size)
                                .min(self.entries[parent].size);
                        }
                    }
                }
            } else {
                for (i, entry) in self.entries.iter().enumerate() {
                    residual[i] = entry.size;
                }
            }
            residual
        };
        for a in Advice::ALL {
            self.totals.entry(Filter::Advice(a)).or_default();
        }
        for k in Kind::ALL {
            self.totals.entry(Filter::Kind(k)).or_default();
        }
        let mut disk = self.stats.hidden_file_bytes;
        for &i in &self.order {
            let e = &self.entries[i];
            if i < self.direct {
                disk = disk.saturating_add(e.size);
            }
            if search && !matches[i] {
                continue;
            }
            let mask = masks[i];
            let covered_advice = |a: Advice| mask & bit(a) != 0;
            let covered_kind = |a: Advice| mask & (0b0011 | bit(a)) != 0;
            let covered_all = mask != 0;
            let displayed = self.display_advice(i);
            let advice_ok = advice.is_none() || advice == displayed;
            let kind_ok = kind.is_none_or(|k| k == e.kind);
            // Facet amounts answer "what would this tab show with the other facet held?"
            // Each entry contributes only its residual (see below), so with
            // complete data the four advice facets partition the All total
            // exactly: no byte is counted for both a parent and a child,
            // and a mixed parent's unclaimed remainder stays in its own
            // advice bucket instead of vanishing or double-counting.
            let a = Filter::Advice(e.advice);
            let k = Filter::Kind(e.kind);
            let count_a = kind_ok;
            let count_k = advice_ok;
            let covered_current = match self.filter {
                Filter::All => covered_all,
                Filter::Advice(_) | Filter::Both(..) => covered_advice(e.advice),
                Filter::Kind(_) => covered_kind(e.advice),
            };
            if advice_ok
                && kind_ok
                && (i < self.direct || search || self.filter != Filter::All)
                // Show verified files even under an already suggested folder.
                // Facet totals above still count the containing folder only once.
                && (!covered_current
                    || (advice == Some(Advice::Suggested) && self.is_duplicate(i)))
            {
                self.visible.push(i);
            }
            if count_a && residual[i] > 0 {
                let n = self.totals.entry(a).or_default();
                *n = n.saturating_add(residual[i]);
            }
            if count_k && residual[i] > 0 {
                let n = self.totals.entry(k).or_default();
                *n = n.saturating_add(residual[i]);
            }
        }
        self.totals.insert(Filter::All, disk);
    }
    pub fn batch_clean(&self, basket: &mut Basket, keep: &KeepList) {
        if self.status != Status::Ready {
            return;
        }
        for &i in &self.visible {
            let e = &self.entries[i];
            if e.advice == Advice::Clean
                && e.complete
                && !basket.contains(&e.path)
                && !basket.covered(&e.path)
                && !basket.last_copy(&e.path)
            {
                basket.toggle(e, keep);
            }
        }
    }
    pub fn relative_parent(&self, i: usize) -> Option<&Path> {
        if i < self.direct {
            return None;
        }
        self.entries
            .get(i)?
            .path
            .parent()?
            .strip_prefix(&self.path)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(path: &str, size: u64) -> Entry {
        let path = PathBuf::from(path);
        Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            is_dir: true,
            size,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }
    fn workspace() -> Page {
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/Studio", 100),
            folder("Q:/Other", 50),
        ]));
        p.apply(Update::Insights(vec![
            (
                folder("Q:/Studio/Browser/GPUCache/Code Cache", 12),
                Facts::default(),
            ),
            (folder("Q:/Studio/Browser/GPUCache", 30), Facts::default()),
            (folder("Q:/Other/GPUCache", 13), Facts::default()),
        ]));
        p.apply(Update::Done);
        p
    }
    #[test]
    fn drill_down_counts_each_branch_once_and_never_preselects() {
        let mut p = workspace();
        let clean = Filter::Advice(Advice::Clean);
        assert_eq!(p.visible, vec![0, 1]);
        assert_eq!(p.totals[&Filter::All], 150);
        assert_eq!(p.totals[&clean], 43);
        assert_eq!(p.clean_inside(0), 30);
        let mut basket = Basket::default();
        p.filter = p.filter.toggle(clean);
        p.rebuild();
        assert_eq!(p.visible, vec![3, 4]);
        assert!(basket.is_empty());
        p.query = "browser".into();
        p.rebuild();
        assert_eq!(p.visible, vec![3]);
        assert_eq!(p.totals[&clean], 30);
        let keep = KeepList::default();
        p.batch_clean(&mut basket, &keep);
        p.batch_clean(&mut basket, &keep);
        assert_eq!(basket.bytes(), 30);
        assert_eq!(basket.len(), 1);
        p.query = "code cache".into();
        p.rebuild();
        assert_eq!(p.visible, vec![2]);
        p.batch_clean(&mut basket, &keep);
        assert_eq!(basket.bytes(), 30);
    }
    #[test]
    fn verified_files_are_individually_visible_without_double_counting_their_directory() {
        use crate::duplicates::{MIN_SIZE, find};
        use std::{fs, sync::atomic::AtomicBool};
        let root = std::env::temp_dir().join(format!("page-duplicates-{}", std::process::id()));
        let sub = root.join("Videos");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&sub).unwrap();
        let original = root.join("one.mp4");
        let copy = sub.join("two.mp4");
        for path in [&original, &copy] {
            fs::File::create(path).unwrap().set_len(MIN_SIZE).unwrap();
        }
        let keep = KeepList::default();
        let groups = find(&root, &keep, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert_eq!(groups.len(), 1);
        let direct = groups[0]
            .iter()
            .find(|e| e.path == original)
            .unwrap()
            .clone();
        let rows = vec![folder(sub.to_str().unwrap(), MIN_SIZE), direct];
        let mut p = Page::new(root.clone());
        p.apply(Update::Listed(rows.clone()));
        p.apply(Update::Done);
        let before = p.entries[1].advice;
        assert_eq!(p.entries[0].advice, Advice::Suggested);
        let suggested = Filter::Advice(Advice::Suggested);
        p.filter = suggested;
        for _ in 0..2 {
            p.apply_duplicates(&groups, &keep);
            assert!(p.duplicates_checked());
            assert_eq!(p.visible.len(), 3);
            assert_eq!(p.entries.len(), 3);
            assert_eq!(p.totals[&Filter::All], MIN_SIZE * 2);
            assert_eq!(p.totals[&suggested], MIN_SIZE * 2);
            assert_eq!(p.relative_parent(2), Some(Path::new("Videos")));
            for i in [1, 2] {
                assert!(p.is_duplicate(i));
                assert_eq!(p.purpose(i).unwrap().0, tr!("重复文件"));
                assert_eq!(p.explanation(i), tr!("第 {} 组 · 内容相同，共 {} 份", 1, 2));
            }
        }
        p.filter = Filter::Both(Advice::Suggested, Kind::Media);
        p.rebuild();
        assert_eq!(p.visible.len(), 3);
        assert_eq!(p.totals[&Filter::Kind(Kind::Media)], MIN_SIZE * 2);
        p.query = tr!("重复文件").into();
        p.relocalize();
        assert_eq!(p.visible.len(), 2);
        assert_eq!(p.totals[&suggested], MIN_SIZE * 2);
        let mut basket = Basket::default();
        p.batch_clean(&mut basket, &keep);
        assert!(basket.is_empty());
        p.query.clear();
        p.filter = Filter::All;
        p.rebuild();
        assert_eq!(p.visible.len(), 2);
        p.apply_duplicates(&[], &keep);
        assert!(p.duplicates_checked());
        assert_eq!(p.entries.len(), 2);
        assert_eq!(p.entries[1].advice, before);
        assert!(!p.is_duplicate(1));
        p.apply_duplicates(&groups, &keep);
        p.refresh_protection(&keep);
        assert!(!p.duplicates_checked());
        assert_eq!(p.entries.len(), 2);
        p.apply_duplicates(&groups, &keep);
        p.apply(Update::Listed(rows));
        assert!(!p.duplicates_checked());
        assert_eq!(p.entries.len(), 2);
        fs::remove_file(original).unwrap();
        fs::remove_file(copy).unwrap();
        fs::remove_dir(sub).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn protected_or_changed_file_invalidates_the_group() {
        let mut p = workspace();
        let file = |path| Entry {
            is_dir: false,
            ..folder(path, 10)
        };
        let group = vec![file("Q:/Studio/a.txt"), file("Q:/Other/b.txt")];
        let config =
            std::env::temp_dir().join(format!("duplicates-keep-{}.json", std::process::id()));
        std::fs::write(&config, r#"[{"Path":"Q:\\Studio\\a.txt"}]"#).unwrap();
        let keep = KeepList::open(config.clone()).unwrap();
        std::fs::remove_file(config).unwrap();
        p.apply_duplicates(std::slice::from_ref(&group), &keep);
        assert!(p.duplicates.as_ref().unwrap().is_empty());
        p.apply_duplicates(std::slice::from_ref(&group), &KeepList::default());
        assert_eq!(p.duplicates.as_ref().unwrap().len(), 2);
        p.refresh_protection(&keep);
        assert!(!p.duplicates_checked());
        assert_eq!(p.entries[0].advice, Advice::Protected);
        let mut stale = group[0].clone();
        stale.size += 1;
        let mut page = Page::new(PathBuf::from("Q:/Studio"));
        page.apply(Update::Listed(vec![stale, file("Q:/Studio/b.txt")]));
        page.apply(Update::Done);
        page.apply_duplicates(
            &[vec![group[0].clone(), file("Q:/Studio/b.txt")]],
            &KeepList::default(),
        );
        assert!(!page.is_duplicate(1));
    }
    #[test]
    fn nested_insights_recheck_incomplete_rows_and_protect_parents() {
        let mut p = workspace();
        let mut protected = folder("Q:/Studio/App/GPUCache", 14);
        protected.complete = false;
        p.apply(Update::Insights(vec![(protected, Facts::default())]));
        p.finish_batch();
        assert_eq!(p.entries.last().unwrap().advice, Advice::Review);
        let guard = folder("Q:/Studio/.codex", 14);
        p.apply(Update::Insights(vec![(guard, Facts::default())]));
        p.finish_batch();
        assert_eq!(p.entries[0].advice, Advice::Protected);
        assert_eq!(p.clean_inside(0), 30);
    }
    #[test]
    fn mixed_folders_show_real_children_without_unlocking_or_counting_the_parent() {
        let mut p = workspace();
        let guard = folder("Q:/Studio/.git", 7);
        let downloads = folder("Q:/Studio/Downloads", 24);
        p.apply(Update::Insights(vec![
            (guard, Facts::default()),
            (downloads, Facts::default()),
            (folder("Q:/Studio/Downloads/backup", 8), Facts::default()),
        ]));
        p.finish_batch();
        let protected = Filter::Advice(Advice::Protected);
        let suggested = Filter::Advice(Advice::Suggested);
        let clean = Filter::Advice(Advice::Clean);
        assert_eq!(p.visible, [0, 1]);
        assert!(p.mixed_folder(0));
        assert_eq!(p.entries[0].advice, Advice::Protected);
        assert_eq!(p.clean_inside(0), 30);
        assert_eq!(p.suggested_inside(0), 24);
        // Residual partition: .git keeps its own 7 Protected bytes and the
        // mixed Studio parent keeps its unclaimed remainder (39) in the
        // same bucket, so the four facets sum to the All total exactly.
        assert_eq!(p.totals[&protected], 46);
        assert_eq!(p.totals[&suggested], 24);
        assert_eq!(p.totals[&clean], 43);
        assert_eq!(p.totals[&Filter::All], 150);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            150
        );
        let mut basket = Basket::default();
        basket.toggle(&p.entries[0], &KeepList::default());
        assert!(basket.is_empty());
        p.filter = protected;
        p.rebuild();
        assert_eq!(p.visible, [5]);
        p.filter = protected.toggle(Filter::Kind(p.entries[5].kind));
        p.query = "studio".into();
        p.rebuild();
        assert_eq!(p.visible, [5]);
        assert_eq!(p.totals[&protected], 7);
        p.filter = suggested;
        p.rebuild();
        assert_eq!(p.visible, [6]);
        p.query = "backup".into();
        p.rebuild();
        assert_eq!(p.visible, [7]);
        assert_eq!(p.totals[&suggested], 8);
        assert_eq!(p.suggested_inside(0), 24);
    }
    #[test]
    fn protected_system_and_explicitly_kept_folders_stay_in_protection() {
        let mut p = workspace();
        let config = std::env::temp_dir().join(format!("mixed-keep-{}.json", std::process::id()));
        let contents = serde_json::json!([
            {"Path": "Q:/Studio"},
            {"Path": "Q:/Other/personal"}
        ]);
        std::fs::write(&config, contents.to_string()).unwrap();
        let keep = KeepList::open(config.clone()).unwrap();
        std::fs::remove_file(config).unwrap();
        p.filter = Filter::Advice(Advice::Protected);
        p.refresh_protection(&keep);
        assert_eq!(p.visible, [0]);
        assert_eq!(p.clean_inside(0), 0);
        assert!(p.mixed_folder(1));
        assert_eq!(p.clean_inside(1), 13);
        // Kept Studio contributes its full 100 to Protected and the mixed
        // Other parent its 37-byte residual; Clean keeps the 13-byte child,
        // so the facets still partition the 150-byte All total.
        assert_eq!(p.totals[&p.filter], 137);
        assert_eq!(
            p.totals[&p.filter] + p.totals[&Filter::Advice(Advice::Clean)],
            p.totals[&Filter::All]
        );
        p.refresh_protection(&KeepList::default());
        assert!(!p.mixed_folder(1));
        assert!(p.visible.is_empty());
        p.apply(Update::Listed(vec![folder("Q:/Users", 50)]));
        p.apply(Update::Insights(vec![(
            folder("Q:/Users/Example/GPUCache", 12),
            Facts::default(),
        )]));
        p.apply(Update::Done);
        assert_eq!(p.visible, [0]);
        assert!(!p.mixed_folder(0));
        assert_eq!(p.clean_inside(0), 12);
    }
    #[test]
    fn decisions_describe_parents_without_rewriting_tiers_and_never_grant_clean() {
        let mut p = workspace();
        let kind = Filter::Kind(Kind::Games);
        let suggested = Filter::Advice(Advice::Suggested);
        p.filter = kind.toggle(suggested);
        p.rebuild();
        assert!(p.visible.is_empty());
        // Studio is a parent of registered rows. An AI decision may
        // describe it, but must not rewrite its kind/advice tier: flipping
        // a parent used to release or cover every descendant at once.
        let path = p.entries[0].path.clone();
        p.decided(
            path.clone(),
            Decision {
                purpose: "游戏资源".into(),
                kind: Some(Kind::Games),
                advice: Some(Advice::Suggested),
                reason: "内容分布".into(),
                risk: "可能含有存档".into(),
            },
        );
        p.finish_batch();
        assert!(p.visible.is_empty());
        assert_ne!(p.entries[0].kind, Kind::Games);
        assert_ne!(p.entries[0].advice, Advice::Suggested);
        assert_eq!(p.purpose(0).unwrap().0, "游戏资源");
        assert_eq!(p.filter.toggle(suggested), kind);
        assert_eq!(p.filter.toggle(kind), suggested);
        p.filter = Filter::All;
        for term in ["游戏资源", "内容分布", "存档"] {
            p.query = term.into();
            p.rebuild();
            assert_eq!(p.visible, vec![0]);
        }
        p.query.clear();
        p.decided(
            path,
            Decision {
                purpose: "测试".into(),
                advice: Some(Advice::Clean),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_ne!(p.entries[0].advice, Advice::Clean);
        // A leaf row still takes AI kind/advice, but AI can never grant the
        // local Clean tier.
        p.apply(Update::Insights(vec![(
            folder("Q:/Studio/UnknownFolder", 24),
            Facts::default(),
        )]));
        p.finish_batch();
        let leaf = p.entries.len() - 1;
        assert_eq!(p.entries[leaf].advice, Advice::Review);
        let leaf_path = p.entries[leaf].path.clone();
        p.decided(
            leaf_path.clone(),
            Decision {
                purpose: "测试".into(),
                advice: Some(Advice::Clean),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_ne!(p.entries[leaf].advice, Advice::Clean);
        p.decided(
            leaf_path,
            Decision {
                purpose: "测试".into(),
                kind: Some(Kind::Games),
                advice: Some(Advice::Suggested),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[leaf].kind, Kind::Games);
        assert_eq!(p.entries[leaf].advice, Advice::Suggested);
    }

    #[test]
    fn review_parent_and_suggested_children_partition_without_double_counting() {
        // Mirrors the security-course page: a Review parent whose complete
        // size already contains Suggested chapter children. The four
        // facets must sum to All exactly — children keep their tier, the
        // parent keeps only its residual, nothing is truncated away.
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![folder("Q:/SecurityPlus", 100)]));
        p.apply(Update::Insights(vec![
            (folder("Q:/SecurityPlus/01 - Intro", 30), Facts::default()),
            (folder("Q:/SecurityPlus/02 - Core", 40), Facts::default()),
        ]));
        p.apply(Update::Done);
        p.entries[1].advice = Advice::Suggested;
        p.entries[2].advice = Advice::Suggested;
        p.rebuild();
        assert_eq!(p.entries[0].advice, Advice::Review);
        assert_eq!(p.totals[&Filter::Advice(Advice::Suggested)], 70);
        assert_eq!(p.totals[&Filter::Advice(Advice::Review)], 30);
        assert_eq!(p.totals[&Filter::All], 100);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            p.totals[&Filter::All]
        );
        // Real directory size is untouched and the chapters stay listed
        // under Suggested even though the parent is Review.
        assert_eq!(p.entries[0].size, 100);
        p.filter = Filter::Advice(Advice::Suggested);
        p.rebuild();
        // Default order is size descending, so the 40-byte chapter leads.
        assert_eq!(p.visible, [2, 1]);
    }

    #[test]
    fn library_originals_cannot_enter_the_basket_or_take_ai_advice() {
        let mut p = Page::new(PathBuf::from("D:/"));
        let mut original = folder("D:/素材库/.bf/.recycle/IMG_0001.CR3", 200);
        original.is_dir = false;
        original.name = "IMG_0001.CR3".into();
        let preview = folder("D:/素材库/.bf/.preview", 80);
        p.apply(Update::Listed(vec![folder("D:/素材库", 280)]));
        p.apply(Update::Insights(vec![
            (original.clone(), Facts::default()),
            (preview, Facts::default()),
        ]));
        p.apply(Update::Done);
        // Even a stale Suggested MP4/CR3 row is locked by the path guard.
        let cr3 = p.entries[1].clone();
        assert_eq!(cr3.advice, Advice::Protected);
        let mut stale = cr3.clone();
        stale.advice = Advice::Suggested;
        let mut basket = Basket::default();
        basket.toggle(&stale, &KeepList::default());
        assert!(basket.is_empty());
        // Preview folders are capped at Review locally, and an AI decision
        // (even a cached/restored one) cannot upgrade them to Suggested.
        let preview_index = 2;
        assert_eq!(p.entries[preview_index].advice, Advice::Review);
        p.decided(
            p.entries[preview_index].path.clone(),
            Decision {
                purpose: "预览缓存".into(),
                advice: Some(Advice::Suggested),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[preview_index].advice, Advice::Review);
        assert_eq!(p.purpose(preview_index).unwrap().0, "预览缓存");
    }
}
