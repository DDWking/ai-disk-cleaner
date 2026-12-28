//! The guide projects published evidence; it never owns or changes a cleanup basket.
use crate::model::{Advice, Entry};
use crate::page::{AdviceSource, Page};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Include,
    Keep,
    Later,
    /// Item-level withdrawal from an otherwise-included group. Never a
    /// Keep guard and not offered as a normal guide button; used when the
    /// plan preview removes one member without touching another source.
    Exclude,
}
#[derive(Debug)]
pub struct TourGroup {
    pub key: String,
    pub title: String,
    /// Clean/Suggested/Review tier of a published decision. `None` marks
    /// an evidence-detail group for file rows: it is a directory's published
    /// explanation shown in place, never a cleanup tier for the file.
    pub advice: Option<Advice>,
    /// Exact directory row/page root whose published decision supplied
    /// `advice == None` file details. Stable path identity, never the file.
    pub evidence_from: Option<PathBuf>,
    pub items: Vec<Entry>,
    pub bytes: u64,
    pub reasons: HashMap<PathBuf, (String, String)>,
}
#[derive(Debug)]
enum History {
    Group {
        index: usize,
        key: String,
        previous: Option<Choice>,
        item_overrides: Vec<(String, Choice)>,
    },
    Item {
        index: usize,
        key: String,
        previous: Option<Choice>,
    },
}
#[derive(Debug)]
pub struct Tour {
    pub groups: Vec<TourGroup>,
    pub index: usize,
    pub paused: bool,
    pub finished: bool,
    pub expanded: bool,
    pub generation: u64,
    choices: HashMap<String, Choice>,
    item_choices: HashMap<String, Choice>,
    history: Vec<History>,
    pub revisiting: bool,
    pub excluded: (usize, usize),
}
pub(crate) fn path_key(p: &Path) -> String {
    let raw = p.to_string_lossy().replace('/', "\\").to_lowercase();
    let raw = raw.trim_end_matches('\\');
    match raw.strip_prefix(r"\\?\unc\") {
        Some(rest) => format!(r"\\{rest}"),
        None => raw.strip_prefix(r"\\?\").unwrap_or(raw).to_owned(),
    }
}
pub(crate) fn under_root(root: &Path, path: &Path) -> bool {
    let root = path_key(root);
    let path = path_key(path);
    path == root || path.starts_with(&format!("{root}\\"))
}
fn unique_bytes<'a>(entries: impl Iterator<Item = &'a Entry> + Clone) -> u64 {
    let paths: HashSet<_> = entries.clone().map(|e| path_key(&e.path)).collect();
    entries
        .filter(|e| {
            !e.path
                .ancestors()
                .skip(1)
                .any(|p| paths.contains(&path_key(p)))
        })
        .fold(0u64, |sum, e| sum.saturating_add(e.size))
}
impl Tour {
    /// Every directory object across all walk groups, in path identity order
    /// without duplicates. Used by proactive same-stem ZIP probing so the
    /// check covers all groups/items rather than only the first one.
    #[allow(dead_code)] // Used by coverage fixtures to enumerate the full walk.
    pub fn directory_items(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for group in &self.groups {
            for e in &group.items {
                if e.is_dir && !out.contains(&e.path) {
                    out.push(e.path.clone());
                }
            }
        }
        out
    }
    pub fn current(&self) -> Option<&TourGroup> {
        (!self.finished)
            .then(|| self.groups.get(self.index))
            .flatten()
    }
    pub fn choice(&self, key: &str) -> Option<Choice> {
        self.choices.get(key).copied()
    }
    pub fn includes(&self, g: &TourGroup) -> bool {
        // R4 fix: only the user's own "add to cleanup plan" click puts a
        // group in the plan. AI/scan publication never pre-checks a Clean
        // or Suggested group; `Keep` and unanswered groups stay out.
        matches!(g.advice, Some(Advice::Clean | Advice::Suggested))
            && self.choice(&g.key) == Some(Choice::Include)
    }
    fn item_choice_for(&self, path: &Path) -> Option<Choice> {
        self.item_choices.get(&path_key(path)).copied()
    }
    /// Explicit single-item decision saved by normalized object identity.
    #[cfg(test)]
    pub fn item_choice(&self, path: &Path) -> Option<Choice> {
        self.item_choice_for(path)
    }
    /// Item override when present, otherwise the group choice (or default).
    pub fn item_effective_choice(&self, g: &TourGroup, e: &Entry) -> Option<Choice> {
        self.item_choice_for(&e.path)
            .or_else(|| self.choice(&g.key))
    }
    pub fn item_included(&self, g: &TourGroup, e: &Entry) -> bool {
        if !matches!(g.advice, Some(Advice::Clean | Advice::Suggested)) {
            return false;
        }
        match self.item_choice_for(&e.path) {
            Some(c) => c == Choice::Include,
            None => self.includes(g),
        }
    }
    pub fn item_kept(&self, g: &TourGroup, e: &Entry) -> bool {
        self.item_effective_choice(g, e) == Some(Choice::Keep)
    }
    /// A parent folder cannot silently include an item that was left out.
    pub fn plan_items(&self) -> Vec<(usize, &Entry)> {
        let mut blocked = HashSet::new();
        let mut included = HashSet::new();
        for g in &self.groups {
            // Evidence-only file details are not cleanup decisions. They
            // never join the plan, and they block an ancestor only after
            // the user explicitly chose Keep for that file. An unanswered
            // detail must not silently shrink a parent's existing plan.
            if g.advice.is_none() {
                for e in &g.items {
                    if self.item_kept(g, e) {
                        blocked.insert(path_key(&e.path));
                        blocked.extend(e.path.ancestors().skip(1).map(path_key));
                    }
                }
                continue;
            }
            for e in &g.items {
                if self.item_included(g, e) {
                    included.insert(path_key(&e.path));
                } else if self.item_kept(g, e) {
                    // Only an explicit Keep guards the object and its covering
                    // ancestors. An unanswered/withdrawn item must not make
                    // including its parent folder impossible.
                    blocked.insert(path_key(&e.path));
                    blocked.extend(e.path.ancestors().skip(1).map(path_key));
                }
            }
        }
        included.retain(|k| !blocked.contains(k));
        self.groups
            .iter()
            .enumerate()
            .flat_map(|(i, g)| g.items.iter().map(move |e| (i, e)))
            .filter(|(_, e)| {
                included.contains(&path_key(&e.path))
                    && !e
                        .path
                        .ancestors()
                        .skip(1)
                        .any(|p| included.contains(&path_key(p)))
            })
            .collect()
    }
    pub fn plan_bytes(&self) -> u64 {
        self.plan_items()
            .iter()
            .fold(0u64, |n, (_, e)| n.saturating_add(e.size))
    }
    pub fn choose(&mut self, key: &str, c: Choice) {
        let Some(i) = self.groups.iter().position(|g| g.key == key) else {
            return;
        };
        let include_allowed = matches!(
            self.groups[i].advice,
            Some(Advice::Clean | Advice::Suggested)
        );
        if c == Choice::Include && !include_allowed {
            return;
        }
        let previous = self.choice(key);
        // A group-level Keep/Include is a deliberate decision for the whole
        // group and clears finer per-item overrides in it (undo restores
        // them). Later only defers the group, so item decisions survive the
        // revisit round.
        let mut item_overrides = Vec::new();
        if c != Choice::Later {
            let keys: Vec<String> = self.groups[i]
                .items
                .iter()
                .map(|e| path_key(&e.path))
                .collect();
            for key in keys {
                if let Some(old) = self.item_choices.remove(&key) {
                    item_overrides.push((key, old));
                }
            }
        }
        if previous == Some(c) && item_overrides.is_empty() {
            return;
        }
        self.history.push(History::Group {
            index: i,
            key: key.to_owned(),
            previous,
            item_overrides,
        });
        self.choices.insert(key.to_owned(), c);
    }
    /// Clear a group's decision (and any per-item overrides under it) back to undecided,
    /// recording ordinary undo history so card-wall "吐出重选" / "重选" stays reversible.
    pub fn clear_group_choice(&mut self, key: &str) {
        let Some(i) = self.groups.iter().position(|g| g.key == key) else {
            return;
        };
        let previous = self.choices.remove(key);
        let mut item_overrides = Vec::new();
        let keys: Vec<String> = self.groups[i]
            .items
            .iter()
            .map(|e| path_key(&e.path))
            .collect();
        for k in keys {
            if let Some(old) = self.item_choices.remove(&k) {
                item_overrides.push((k, old));
            }
        }
        if previous.is_none() && item_overrides.is_empty() {
            return;
        }
        self.history.push(History::Group {
            index: i,
            key: key.to_owned(),
            previous,
            item_overrides,
        });
        self.index = i;
        self.finished = false;
        self.revisiting = false;
    }
    /// Save one file's own Keep/Include decision by normalized path identity.
    /// It refines a multi-file group without splitting or re-tiering it and
    /// never touches the manual cleanup basket.
    pub fn choose_item(&mut self, path: &Path, c: Choice) {
        if c == Choice::Later {
            return;
        }
        let key = path_key(path);
        let Some((i, is_dir)) = self.groups.iter().enumerate().find_map(|(i, g)| {
            g.items
                .iter()
                .find(|e| path_key(&e.path).as_str() == key.as_str() && !e.is_dir)
                .map(|e| (i, e.is_dir))
        }) else {
            return;
        };
        let Some(advice) = self.groups[i].advice else {
            return;
        };
        if is_dir || (c == Choice::Include && !matches!(advice, Advice::Clean | Advice::Suggested))
        {
            return;
        }
        let previous = self.item_choices.get(&key).copied();
        if previous == Some(c) {
            return;
        }
        self.history.push(History::Item {
            index: i,
            key: key.clone(),
            previous,
        });
        self.item_choices.insert(key, c);
    }
    /// Remove one object from the explicit plan while preserving the rest
    /// of its group (for example removing setup.msi from an included group
    /// or withdrawing one preview row). This records ordinary item history
    /// so Undo restores the exact previous plan without touching the manual
    /// basket or the Keep guard.
    pub fn withdraw_from_plan(&mut self, path: &Path) -> bool {
        let key = path_key(path);
        let Some((i, group)) = self
            .groups
            .iter()
            .enumerate()
            .find(|(_, g)| g.items.iter().any(|e| path_key(&e.path) == key))
        else {
            return false;
        };
        let Some(entry) = group.items.iter().find(|e| path_key(&e.path) == key) else {
            return false;
        };
        if !self.item_included(group, entry) {
            return false;
        }
        let previous = self.item_choices.get(&key).copied();
        if previous == Some(Choice::Exclude) {
            return false;
        }
        self.history.push(History::Item {
            index: i,
            key: key.clone(),
            previous,
        });
        self.item_choices.insert(key, Choice::Exclude);
        true
    }
    /// Clear every explicit cleanup-plan decision in this tour, including
    /// item choices hidden under an included ancestor. Keep guards and
    /// non-plan choices stay untouched, and undo history is reset so a
    /// later undo/selection cannot resurrect cleared children.
    pub fn clear_plan(&mut self) -> bool {
        let mut changed = false;
        let group_keys: Vec<String> = self
            .choices
            .iter()
            .filter(|(_, choice)| matches!(choice, Choice::Include | Choice::Exclude))
            .map(|(key, _)| key.clone())
            .collect();
        for key in group_keys {
            changed |= self.choices.remove(&key).is_some();
        }
        let item_keys: Vec<String> = self
            .item_choices
            .iter()
            .filter(|(_, choice)| matches!(choice, Choice::Include | Choice::Exclude))
            .map(|(key, _)| key.clone())
            .collect();
        for key in item_keys {
            changed |= self.item_choices.remove(&key).is_some();
        }
        let history_cleared = !self.history.is_empty();
        self.history.clear();
        changed || history_cleared
    }
    pub fn undo(&mut self) -> bool {
        let Some(change) = self.history.pop() else {
            return false;
        };
        let i = match change {
            History::Group {
                index,
                key,
                previous,
                item_overrides,
            } => {
                if let Some(c) = previous {
                    self.choices.insert(key, c);
                } else {
                    self.choices.remove(&key);
                }
                for (key, c) in item_overrides {
                    self.item_choices.insert(key, c);
                }
                index
            }
            History::Item {
                index,
                key,
                previous,
            } => {
                if let Some(c) = previous {
                    self.item_choices.insert(key, c);
                } else {
                    self.item_choices.remove(&key);
                }
                index
            }
        };
        self.index = i;
        self.finished = false;
        self.expanded = false;
        // Undo leaves revisit mode: otherwise `next()` scans from index+1
        // and can finish the walk while a Later choice before `index` was
        // never revisited.
        self.revisiting = false;
        true
    }
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }
    pub fn next(&mut self) {
        if self.finished {
            return;
        }
        self.expanded = false;
        if !self.revisiting && self.index + 1 < self.groups.len() {
            self.index += 1;
            return;
        }
        let start = if self.revisiting { self.index + 1 } else { 0 };
        if let Some(i) = (start..self.groups.len())
            .find(|&i| self.choice(&self.groups[i].key) == Some(Choice::Later))
        {
            self.index = i;
            self.revisiting = true;
            return;
        }
        self.finished = true;
    }
    pub fn prev(&mut self) {
        if !self.finished {
            self.index = self.index.saturating_sub(1);
        }
        self.revisiting = false;
        self.finished = false;
        self.expanded = false;
    }
}
fn skipped_counts(pages: &[&Page]) -> (usize, usize) {
    let mut seen = HashSet::new();
    let mut counts = (0, 0);
    for page in pages {
        for (i, e) in page.entries.iter().enumerate() {
            if seen.insert(path_key(&e.path)) {
                if e.advice == Advice::Protected {
                    counts.0 += 1
                } else if page.advice_source(i) == AdviceSource::Manual {
                    counts.1 += 1
                }
            }
        }
    }
    counts
}
pub fn build_tour(drive: PathBuf, generation: u64, pages: &[&Page]) -> Option<Tour> {
    let mut groups: Vec<TourGroup> = vec![];
    let mut keys = HashMap::new();
    let mut seen = HashSet::new();
    for page in pages {
        for (i, e) in page.entries.iter().enumerate() {
            if !under_root(&drive, &e.path) || e.size == 0 || !e.complete {
                continue;
            }
            let Some(tier @ (Advice::Clean | Advice::Suggested | Advice::Review)) =
                page.published_tier(i)
            else {
                continue;
            };
            let Some(d) = page.decision(i) else { continue };
            // Dedup only eligible published rows, so an unpublished or
            // pending echo cannot shadow a later complete publication of
            // the same normalized path.
            if !seen.insert(path_key(&e.path)) {
                continue;
            }
            let title = d.purpose.trim();
            let key = format!("{:?}:{}", tier, title.to_lowercase());
            let idx = *keys.entry(key.clone()).or_insert_with(|| {
                groups.push(TourGroup {
                    key,
                    title: title.into(),
                    advice: Some(tier),
                    evidence_from: None,
                    items: vec![],
                    bytes: 0,
                    reasons: HashMap::new(),
                });
                groups.len() - 1
            });
            groups[idx]
                .reasons
                .insert(e.path.clone(), (d.reason.clone(), d.impact_text().into()));
            groups[idx].items.push(e.clone());
        }
    }
    // Files have no per-file model decision in the current authorization
    // scope. When their containing directory did publish a complete
    // decision, show that directory's evidence detail in its own non-tier
    // group (keyed by the file's exact normalized path) so the user can
    // read it, choose Keep for one file, and never have a parent plan or
    // another same-name file inherit the choice or a manufactured tier.
    for page in pages {
        for (i, e) in page.entries.iter().enumerate() {
            if e.is_dir
                || !under_root(&drive, &e.path)
                || e.size == 0
                || !e.complete
                || !matches!(e.advice, Advice::Clean | Advice::Suggested)
            {
                continue;
            }
            let Some((source, decision)) = page.published_directory_evidence(i) else {
                continue;
            };
            if !under_root(&drive, source) || page.published_tier(i).is_some() {
                continue;
            }
            if !seen.insert(path_key(&e.path)) {
                continue;
            }
            let title = decision.purpose.trim().to_owned();
            groups.push(TourGroup {
                key: format!("evidence:{}", path_key(&e.path)),
                title,
                advice: None,
                evidence_from: Some(source.to_path_buf()),
                items: vec![e.clone()],
                bytes: e.size,
                reasons: HashMap::from([(
                    e.path.clone(),
                    (decision.reason.clone(), decision.impact_text().to_owned()),
                )]),
            });
        }
    }
    if groups.is_empty() {
        return None;
    }
    groups.sort_by_key(|g| match g.advice {
        Some(Advice::Clean) => 0,
        Some(Advice::Suggested) => 1,
        Some(Advice::Review) => 2,
        Some(Advice::Protected) | None => 3,
    });
    for g in &mut groups {
        g.bytes = unique_bytes(g.items.iter());
    }
    Some(Tour {
        generation,
        groups,
        index: 0,
        paused: false,
        finished: false,
        expanded: false,
        choices: HashMap::new(),
        item_choices: HashMap::new(),
        history: vec![],
        revisiting: false,
        excluded: skipped_counts(pages),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Entry;
    use dashao_huo::ai::Decision;

    use crate::scan::Update;

    fn entry(parent: &Path, name: &str, size: u64, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            path: parent.join(name),
            is_dir,
            size,
            complete: true,
            modified: None,
            kind: crate::model::Kind::Other,
            advice: Advice::Review,
        }
    }

    fn complete(purpose: &str, advice: Advice) -> Decision {
        Decision {
            purpose: purpose.into(),
            advice: Some(advice),
            reason: "依据".into(),
            impact: "无".into(),
            ..Default::default()
        }
    }

    /// Published page: folder A (Clean) with nested child, folder B
    /// (Suggested), folder C (Review), all with complete decisions.
    fn published_page() -> Page {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        let a = entry(&root, "GPUCache", 300, true);
        let b = entry(&root, "docs-b", 200, true);
        let c = entry(&root, "misc-c", 100, true);
        let keep = dashao_huo::keep::KeepList::default();
        page.apply(Update::Listed(vec![a.clone(), b.clone(), c.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(a.path.clone(), complete("缓存", Advice::Clean));
        decisions.insert(b.path.clone(), complete("文档", Advice::Suggested));
        decisions.insert(c.path.clone(), complete("杂项", Advice::Review));
        page.apply_recognition(&decisions, &keep);
        page
    }

    #[test]
    fn tour_walks_clean_then_suggested_then_review_without_empty_groups() {
        let page = published_page();
        let tour = build_tour(PathBuf::from(r"Q:\"), 1, &[&page]).expect("tour");
        let tiers: Vec<Advice> = tour.groups.iter().filter_map(|g| g.advice).collect();
        assert_eq!(
            tiers,
            vec![Advice::Clean, Advice::Suggested, Advice::Review]
        );
        assert!(
            tour.groups
                .iter()
                .all(|g| g.bytes > 0 && !g.items.is_empty())
        );
    }

    #[test]
    fn proactive_probe_covers_every_directory_across_all_groups() {
        let page = published_page();
        let tour = build_tour(PathBuf::from(r"Q:\"), 1, &[&page]).expect("tour");
        let dirs = tour.directory_items();
        assert_eq!(dirs.len(), 3);
        for name in ["GPUCache", "docs-b", "misc-c"] {
            assert!(dirs.iter().any(|p| p.ends_with(name)), "{name} missing");
        }
    }

    #[test]
    fn unpublished_local_clean_never_becomes_a_plan_group() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        // A local-rule Clean folder with no published decision at all.
        let mut e = entry(&root, "temp-looking", 500, true);
        e.advice = Advice::Clean;
        page.apply(Update::Listed(vec![e]));
        page.apply(Update::Done);
        assert!(build_tour(root, 1, &[&page]).is_none());
    }

    #[test]
    fn protection_and_manual_rows_are_excluded_and_counted() {
        let root = PathBuf::from(r"Q:\");
        let mut page = published_page();
        page.entries[0].advice = Advice::Protected;
        let (protected, _manual) = skipped_counts(&[&page]);
        assert_eq!(protected, 1);
        let tour = build_tour(root, 1, &[&page]).expect("tour");
        assert!(
            tour.groups
                .iter()
                .all(|g| g.items.iter().all(|i| i.name != "GPUCache"))
        );
    }

    #[test]
    fn choices_never_enter_plan_except_included_suggested_and_undo_restores() {
        let mut page = published_page();
        // Force a preference-shaped Suggested group via complete decision.
        let tour = build_tour(PathBuf::from(r"Q:\"), 1, &[&page]).expect("tour");
        let mut tour = tour;
        assert_eq!(tour.plan_bytes(), 0); // explicit plan only; no default Clean
        let suggested = tour
            .groups
            .iter()
            .find(|g| g.advice == Some(Advice::Suggested))
            .unwrap()
            .key
            .clone();
        tour.choose(&suggested, Choice::Include);
        assert_eq!(tour.plan_bytes(), 200);
        tour.choose(&suggested, Choice::Keep);
        assert_eq!(tour.plan_bytes(), 0);
        assert!(tour.undo());
        assert_eq!(tour.plan_bytes(), 200);
        assert!(tour.undo());
        assert_eq!(tour.plan_bytes(), 0);
        let _ = &mut page;
    }

    #[test]
    fn excluded_child_blocks_parent_and_undo_restores_exact_plan() {
        let page = published_page();
        let mut t = build_tour(page.path.clone(), 1, &[&page]).unwrap();
        t.groups[1].items[0].path = t.groups[0].items[0].path.join("kept");
        let key = t.groups[1].key.clone();
        assert!(t.plan_items().is_empty());
        t.choose(&key, Choice::Include);
        assert_eq!(t.plan_bytes(), 200);
        t.choose(&key, Choice::Keep);
        assert_eq!(t.plan_bytes(), 0);
        assert!(t.undo());
        assert_eq!(t.plan_bytes(), 200);
    }

    #[test]
    fn later_is_revisited_once_before_finish_and_empty_navigation_is_safe() {
        let mut tour = build_tour(PathBuf::from(r"Q:\"), 7, &[&published_page()]).unwrap();
        let first = tour.groups[0].key.clone();
        tour.choose(&first, Choice::Later);
        tour.next();
        tour.next();
        tour.next(); // revisit later group
        assert_eq!(tour.index, 0);
        assert!(!tour.finished);
        tour.next();
        tour.next();
        tour.next();
        assert!(tour.finished);
    }

    #[test]
    fn revisit_only_deferred_groups_and_filter_pending_echoes() {
        let mut p = published_page();
        let mut t = build_tour(p.path.clone(), 1, &[&p, &p]).unwrap();
        assert!(t.groups.iter().all(|g| g.items.len() == 1));
        let k = t.groups[0].key.clone();
        let z = t.groups[2].key.clone();
        t.choose(&k, Choice::Later);
        assert_eq!(t.plan_bytes(), 0);
        t.choose(&k, Choice::Keep);
        assert!(t.undo());
        t.next();
        t.next();
        t.choose(&z, Choice::Later);
        t.next();
        assert_eq!(t.index, 0);
        t.next();
        assert_eq!(t.index, 2);
        t.next();
        assert!(t.finished);
        t.prev();
        assert_eq!(t.index, 2);
        p.set_ai_pending([p.entries[0].path.clone()].into());
        let t = build_tour(p.path.clone(), 1, &[&p]).unwrap();
        assert_eq!(t.groups.len(), 2);
        assert_eq!(t.plan_bytes(), 0);
    }

    #[test]
    fn undo_from_revisit_does_not_skip_deferred_groups() {
        let mut tour = build_tour(PathBuf::from(r"Q:\"), 1, &[&published_page()]).unwrap();
        let a = tour.groups[0].key.clone();
        let b = tour.groups[1].key.clone();
        let c = tour.groups[2].key.clone();

        tour.choose(&a, Choice::Include);
        tour.next(); // -> B
        tour.choose(&b, Choice::Later);
        tour.next(); // -> C
        tour.choose(&c, Choice::Keep);
        tour.next(); // end of main pass -> revisit B
        assert_eq!(tour.index, 1);
        assert!(tour.revisiting);
        assert!(!tour.finished);

        // Undo restores C's previous (unset) choice and lands back on C's index.
        assert!(tour.undo());
        assert_eq!(tour.index, 2);
        assert!(!tour.revisiting);
        assert_eq!(tour.choice(&b), Some(Choice::Later));

        // B is still deferred and must be revisited before finishing.
        tour.next();
        assert!(!tour.finished, "Later group B was skipped after undo");
        assert_eq!(tour.index, 1);
        assert!(tour.revisiting);
    }

    #[test]
    fn path_key_matches_basket_identity_rules_and_root_filter() {
        assert_eq!(
            path_key(Path::new(r"\\?\Q:\Cache\kept")),
            path_key(Path::new(r"Q:\Cache\kept"))
        );
        assert_eq!(
            path_key(Path::new(r"Q:\Cache\")),
            path_key(Path::new(r"Q:\Cache"))
        );
        assert_eq!(
            path_key(Path::new(r"\\?\UNC\SERVER\Share\App")),
            path_key(Path::new(r"\\server\share\app"))
        );
        assert!(under_root(
            Path::new(r"Q:\"),
            Path::new(r"\\?\Q:\Cache\kept")
        ));
        assert!(under_root(
            Path::new(r"Q:\Cache"),
            Path::new(r"Q:\Cache\kept")
        ));
        assert!(!under_root(
            Path::new(r"Q:\Cache"),
            Path::new(r"Q:\Cache-other")
        ));
        assert!(under_root(
            Path::new(r"\\server\share"),
            Path::new(r"\\?\UNC\SERVER\Share\App")
        ));
    }

    #[test]
    fn verbatim_child_blocks_normal_parent_and_stays_in_tour() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        let parent = entry(&root, "GPUCache", 300, true);
        let child = Entry {
            name: "kept".into(),
            path: PathBuf::from(r"\\?\Q:\GPUCache\kept"),
            is_dir: true,
            size: 100,
            complete: true,
            modified: None,
            kind: crate::model::Kind::Other,
            advice: Advice::Suggested,
        };
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(parent.path.clone(), complete("parent-cache", Advice::Clean));
        decisions.insert(
            child.path.clone(),
            complete("child-cache", Advice::Suggested),
        );
        page.apply_recognition(&decisions, &dashao_huo::keep::KeepList::default());
        let tour = build_tour(root, 1, &[&page]).expect("tour");
        assert!(
            tour.groups
                .iter()
                .any(|g| g.items.iter().any(|e| e.path == child.path)),
            "verbatim-prefixed row must not be filtered out by root containment"
        );
        assert!(
            tour.plan_items().iter().all(|(_, e)| e.path != parent.path),
            "prefixed kept child must block its normal parent from the plan"
        );
    }

    #[test]
    fn ineligible_echo_cannot_shadow_later_published_row() {
        let root = PathBuf::from(r"Q:\");
        let item = entry(&root, "GPUCache", 300, true);
        let mut stale = Page::new(root.clone());
        stale.apply(Update::Listed(vec![item.clone()]));
        stale.apply(Update::Done);

        let mut pending = Page::new(root.clone());
        pending.apply(Update::Listed(vec![item.clone()]));
        pending.apply(Update::Done);
        let mut pending_decisions = HashMap::new();
        pending_decisions.insert(item.path.clone(), complete("缓存", Advice::Clean));
        pending.apply_recognition(&pending_decisions, &dashao_huo::keep::KeepList::default());
        pending.set_ai_pending([item.path.clone()].into());

        let mut fresh = Page::new(root.clone());
        fresh.apply(Update::Listed(vec![item.clone()]));
        fresh.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(item.path.clone(), complete("缓存", Advice::Clean));
        fresh.apply_recognition(&decisions, &dashao_huo::keep::KeepList::default());

        let tour = build_tour(root, 1, &[&stale, &pending, &fresh])
            .expect("published row must not be shadowed by earlier ineligible echoes");
        assert_eq!(tour.groups.len(), 1);
        assert_eq!(tour.groups[0].items.len(), 1);
        assert_eq!(tour.groups[0].items[0].path, item.path);
    }

    #[test]
    fn page_root_directory_detail_is_shown_on_files_without_inventing_a_tier() {
        use crate::page::AdviceSource;
        let root = PathBuf::from(r"Q:\Downloads");
        let old = Some(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 86_400));
        let file = |name: &str, size: u64| Entry {
            name: name.into(),
            path: root.join(name),
            is_dir: false,
            size,
            complete: true,
            modified: old,
            kind: crate::model::Kind::Other,
            advice: Advice::Review,
        };
        let installer = file("old-setup.exe", 524_288_000);
        let archive = file("patch.zip", 209_715_200);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![installer.clone(), archive.clone()]));
        page.apply(Update::Done);
        let local: Vec<Advice> = page.entries.iter().map(|e| e.advice).collect();
        assert_eq!(local, vec![Advice::Suggested, Advice::Suggested]);

        let keep = dashao_huo::keep::KeepList::default();
        let mut decisions = HashMap::new();
        decisions.insert(root.clone(), complete("下载与安装包", Advice::Review));
        // Same calls as recognition.rs on a real natural publication.
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending(HashSet::new());
        page.mark_ai_analyzed();

        // The directory decision is not copied onto the files as their own
        // decision, tier source or cleanup tier.
        for (i, expected) in local.into_iter().enumerate() {
            assert_eq!(page.entries[i].advice, expected, "row {i}");
            assert!(page.decision(i).is_none(), "row {i}");
            assert!(page.published_tier(i).is_none(), "row {i}");
            assert_eq!(page.advice_source(i), AdviceSource::Local, "row {i}");
            let (source, decision) = page
                .published_directory_evidence(i)
                .unwrap_or_else(|| panic!("directory detail row {i}"));
            assert_eq!(source, root.as_path());
            assert_eq!(decision.purpose, "下载与安装包");
            assert_eq!(decision.reason, "依据");
            assert_eq!(decision.impact_text(), "无");
        }

        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("file evidence tour");
        assert_eq!(tour.groups.len(), 2);
        assert!(tour.groups.iter().all(|g| g.advice.is_none()));
        assert!(
            tour.groups
                .iter()
                .all(|g| g.evidence_from.as_deref() == Some(root.as_path()))
        );
        assert_ne!(tour.groups[0].key, tour.groups[1].key);
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.plan_bytes(), 0);
        assert!(tour.directory_items().is_empty());
        let installer_group = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == installer.path))
            .expect("installer detail group")
            .key
            .clone();
        let archive_group = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == archive.path))
            .expect("archive detail group")
            .key
            .clone();
        // Include is never offered for non-tier detail, and keeping one
        // file does not also mark its same-directory sibling kept.
        tour.choose(&installer_group, Choice::Include);
        assert_eq!(tour.choice(&installer_group), None);
        tour.choose(&installer_group, Choice::Keep);
        assert_eq!(tour.choice(&installer_group), Some(Choice::Keep));
        assert_eq!(tour.choice(&archive_group), None);
        assert_eq!(
            crate::cleanup::kept_paths(&tour),
            vec![installer.path.clone()]
        );

        // A pending root is the incomplete-run intercept: no detail leaks
        // and no tour is manufactured from local labels alone.
        page.set_ai_pending([root.clone()].into());
        assert!(page.published_directory_evidence(0).is_none());
        assert!(build_tour(root.clone(), 1, &[&page]).is_none());

        // A purpose-only root decision is not complete publication either.
        let mut incomplete_page = Page::new(root.clone());
        incomplete_page.apply(Update::Listed(vec![installer.clone(), archive.clone()]));
        incomplete_page.apply(Update::Done);
        let mut incomplete = HashMap::new();
        incomplete.insert(
            root.clone(),
            Decision {
                purpose: "只有用途".into(),
                ..Default::default()
            },
        );
        incomplete_page.apply_recognition_scoped(&incomplete, &keep, true);
        incomplete_page.set_ai_pending([root.clone()].into());
        incomplete_page.mark_ai_analyzed();
        assert!(incomplete_page.published_directory_evidence(0).is_none());
        assert!(build_tour(root.clone(), 1, &[&incomplete_page]).is_none());
    }

    #[test]
    fn keeping_one_file_detail_blocks_only_its_covering_parent_without_double_counting() {
        use crate::page::AdviceSource;
        use dashao_huo::basket::Basket;
        use dashao_huo::keep::KeepList;
        let root = PathBuf::from(r"Q:\");
        let old = Some(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 86_400));
        let downloads = entry(&root, "Downloads", 734_003_200, true);
        let other = entry(&root, "Other", 310_000_000, true);
        let file = |path: &str, name: &str, size: u64| Entry {
            name: name.into(),
            path: PathBuf::from(path),
            is_dir: false,
            size,
            complete: true,
            modified: old,
            kind: crate::model::Kind::Other,
            advice: Advice::Review,
        };
        let installer = file(r"Q:\Downloads\old-setup.exe", "old-setup.exe", 524_288_000);
        let archive = file(r"Q:\Downloads\patch.zip", "patch.zip", 209_715_200);
        let other_archive = file(r"Q:\Other\patch.zip", "patch.zip", 300_000_000);
        let facts = || dashao_huo::insight::Facts::default();
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![downloads.clone(), other.clone()]));
        page.apply(Update::Insights(vec![
            (installer.clone(), facts()),
            (archive.clone(), facts()),
            (other_archive.clone(), facts()),
        ]));
        page.apply(Update::Done);
        let idx = |page: &Page, path: &std::path::Path| {
            page.entries
                .iter()
                .position(|e| e.path == path)
                .expect("row")
        };
        assert_eq!(
            page.entries[idx(&page, &installer.path)].advice,
            Advice::Suggested
        );
        assert_eq!(
            page.entries[idx(&page, &archive.path)].advice,
            Advice::Suggested
        );
        assert_eq!(
            page.entries[idx(&page, &other_archive.path)].advice,
            Advice::Suggested
        );

        let keep = KeepList::default();
        let mut decisions = HashMap::new();
        decisions.insert(
            downloads.path.clone(),
            complete("下载与安装包", Advice::Suggested),
        );
        decisions.insert(other.path.clone(), complete("其他资料", Advice::Review));
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending(HashSet::new());
        page.mark_ai_analyzed();

        for path in [&installer.path, &archive.path, &other_archive.path] {
            let i = idx(&page, path);
            assert_eq!(page.entries[i].advice, Advice::Suggested, "{path:?}");
            assert!(
                page.decision(i).is_none(),
                "file has no own decision: {path:?}"
            );
            assert!(
                page.published_tier(i).is_none(),
                "file has no AI tier: {path:?}"
            );
            assert_eq!(page.advice_source(i), AdviceSource::Local, "{path:?}");
        }
        let (source, decision) = page
            .published_directory_evidence(idx(&page, &installer.path))
            .expect("installer detail");
        assert_eq!(source, downloads.path.as_path());
        assert_eq!(decision.reason, "依据");
        let (source, _) = page
            .published_directory_evidence(idx(&page, &archive.path))
            .expect("archive detail");
        assert_eq!(source, downloads.path.as_path());
        let (source, _) = page
            .published_directory_evidence(idx(&page, &other_archive.path))
            .expect("same-name other-path detail");
        assert_eq!(source, other.path.as_path());

        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        assert_eq!(tour.groups.iter().filter(|g| g.advice.is_some()).count(), 2);
        assert_eq!(tour.groups.iter().filter(|g| g.advice.is_none()).count(), 3);
        let key_for = |path: &std::path::Path| {
            tour.groups
                .iter()
                .find(|g| g.items.iter().any(|e| e.path == path))
                .expect("group")
                .key
                .clone()
        };
        let parent_key = key_for(&downloads.path);
        let installer_key = key_for(&installer.path);
        let archive_key = key_for(&archive.path);
        let other_key = key_for(&other_archive.path);
        assert_ne!(archive_key, other_key, "same leaf name, distinct paths");
        assert_ne!(installer_key, archive_key);
        assert_eq!(tour.choice(&installer_key), None);
        assert_eq!(tour.choice(&archive_key), None);
        assert_eq!(tour.choice(&other_key), None);
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.plan_bytes(), 0);

        // Including the parent directory offers only that row and its own
        // bytes; child detail groups are never double-counted into the plan.
        tour.choose(&parent_key, Choice::Include);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![downloads.path.clone()]
        );
        assert_eq!(tour.plan_bytes(), downloads.size);

        let downloads_entry = page.entries[idx(&page, &downloads.path)].clone();
        let unrelated = Entry {
            name: "manual.tmp".into(),
            path: PathBuf::from(r"Q:\Other\manual.tmp"),
            is_dir: false,
            size: 7,
            complete: true,
            modified: None,
            kind: crate::model::Kind::Other,
            advice: Advice::Review,
        };
        let mut basket = Basket::default();
        basket.toggle(&downloads_entry, &keep);
        basket.toggle(&unrelated, &keep);
        assert_eq!((basket.len(), basket.bytes()), (2, 734_003_207));

        // Keep one file: its evidence group blocks the covering parent from
        // the plan, while the sibling, the same-name other-path file and the
        // unrelated manual pick keep their own state.
        tour.choose(&installer_key, Choice::Keep);
        assert_eq!(
            crate::cleanup::kept_paths(&tour),
            vec![installer.path.clone()]
        );
        assert!(
            tour.plan_items()
                .iter()
                .all(|(_, e)| e.path != downloads.path)
        );
        assert_eq!(tour.plan_bytes(), 0);
        assert_eq!(tour.choice(&archive_key), None);
        assert_eq!(tour.choice(&other_key), None);

        let mut cleanup = crate::cleanup::Cleanup::default();
        let kept = crate::cleanup::kept_paths(&tour);
        let removed = crate::cleanup::prune_kept_conflicts(&mut basket, &mut cleanup, &kept);
        assert_eq!(removed, vec![downloads.path.clone()]);
        assert!(!basket.contains(&downloads.path));
        assert!(basket.contains(&unrelated.path));
        assert!(!basket.contains(&installer.path));
        assert!(!basket.contains(&archive.path));
        assert!(!basket.contains(&other_archive.path));
        assert_eq!((basket.len(), basket.bytes()), (1, 7));
    }

    #[test]
    fn same_group_single_file_choices_use_object_identity_survive_revisit_and_undo() {
        let root = PathBuf::from(r"Q:\");
        let downloads = entry(&root, "Downloads", 200 * 1024 * 1024, true);
        let old = Some(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 86_400));
        let file = |name: &str, size: u64| Entry {
            name: name.into(),
            path: downloads.path.join(name),
            is_dir: false,
            size,
            complete: true,
            modified: old,
            kind: crate::model::Kind::Other,
            advice: Advice::Review,
        };
        let archive = file("patch.zip", 11 * 1024 * 1024);
        let installer = file("setup.msi", 17 * 1024 * 1024);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![downloads.clone()]));
        page.apply(Update::Insights(vec![
            (archive.clone(), dashao_huo::insight::Facts::default()),
            (installer.clone(), dashao_huo::insight::Facts::default()),
        ]));
        page.apply(Update::Done);
        let keep = dashao_huo::keep::KeepList::default();
        let mut decisions = HashMap::new();
        decisions.insert(
            downloads.path.clone(),
            complete("下载目录", Advice::Suggested),
        );
        decisions.insert(
            archive.path.clone(),
            complete("下载与安装包", Advice::Suggested),
        );
        decisions.insert(
            installer.path.clone(),
            complete("下载与安装包", Advice::Suggested),
        );
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending(HashSet::new());
        page.mark_ai_analyzed();

        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        let file_groups: Vec<_> = tour
            .groups
            .iter()
            .filter(|g| {
                g.items.iter().any(|e| e.path == archive.path)
                    || g.items.iter().any(|e| e.path == installer.path)
            })
            .collect();
        assert_eq!(
            file_groups.len(),
            1,
            "same tier+purpose must remain one group, not split"
        );
        assert_eq!(file_groups[0].items.len(), 2);
        let file_key = file_groups[0].key.clone();
        let parent_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == downloads.path))
            .expect("parent group")
            .key
            .clone();
        assert_ne!(file_key, parent_key);
        assert!(tour.plan_items().is_empty());
        assert!(crate::cleanup::kept_paths(&tour).is_empty());

        // Object identity follows the normalized path (prefix/case), not row
        // order or leaf name.
        tour.choose_item(&PathBuf::from(r"\\?\Q:\Downloads\PATCH.ZIP"), Choice::Keep);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), None);
        assert_eq!(
            crate::cleanup::kept_paths(&tour),
            vec![archive.path.clone()]
        );
        tour.choose_item(&installer.path, Choice::Include);
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(tour.plan_bytes(), installer.size);

        // Including the covering parent cannot re-include the kept ZIP, and
        // the installer remains its own item.
        tour.choose(&parent_key, Choice::Include);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(
            crate::cleanup::kept_paths(&tour),
            vec![archive.path.clone()]
        );

        // Later defers the whole group for revisit without discarding the
        // finer by-object decisions.
        tour.choose(&file_key, Choice::Later);
        assert_eq!(tour.choice(&file_key), Some(Choice::Later));
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        let file_pos = tour
            .groups
            .iter()
            .position(|g| g.key == file_key)
            .expect("file position");
        for _ in 0..(tour.groups.len() * 2 + 2) {
            if tour.revisiting && tour.index == file_pos {
                break;
            }
            tour.next();
        }
        assert!(tour.revisiting && tour.index == file_pos);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(
            crate::cleanup::kept_paths(&tour),
            vec![archive.path.clone()]
        );

        // Undo the Later and parent Include; item overrides stay intact.
        assert!(tour.undo());
        assert_eq!(tour.choice(&file_key), None);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert!(tour.undo());
        assert_eq!(tour.choice(&parent_key), None);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );

        // A whole-group Include supersedes finer overrides; undo restores
        // both the previous group choice and the per-item decisions.
        tour.choose(&file_key, Choice::Include);
        assert_eq!(tour.choice(&file_key), Some(Choice::Include));
        assert_eq!(tour.item_choice(&archive.path), None);
        assert_eq!(tour.item_choice(&installer.path), None);
        let planned: Vec<PathBuf> = tour
            .plan_items()
            .into_iter()
            .map(|(_, e)| e.path.clone())
            .collect();
        assert_eq!(planned.len(), 2);
        assert!(planned.contains(&archive.path) && planned.contains(&installer.path));
        assert_eq!(tour.plan_bytes(), archive.size + installer.size);
        assert!(crate::cleanup::kept_paths(&tour).is_empty());
        assert!(tour.undo());
        assert_eq!(tour.choice(&file_key), None);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );

        // Whole-group Keep still keeps every item; undo restores the split.
        tour.choose(&file_key, Choice::Keep);
        assert_eq!(tour.choice(&file_key), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&archive.path), None);
        assert_eq!(tour.item_choice(&installer.path), None);
        assert!(tour.plan_items().is_empty());
        let kept = crate::cleanup::kept_paths(&tour);
        assert_eq!(kept.len(), 2);
        assert!(kept.contains(&archive.path) && kept.contains(&installer.path));
        assert!(tour.undo());
        assert_eq!(tour.choice(&file_key), None);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
    }

    #[test]
    fn published_single_file_decision_is_a_real_tier_group_not_directory_evidence() {
        use crate::page::AdviceSource;
        let root = PathBuf::from(r"Q:\");
        let parent_size = 20 * 1024 * 1024;
        let downloads = entry(&root, "Downloads", parent_size, true);
        let old = Some(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 86_400));
        let file = Entry {
            name: "setup.msi".into(),
            path: PathBuf::from(r"Q:\Downloads\setup.msi"),
            is_dir: false,
            size: 10 * 1024 * 1024,
            complete: true,
            modified: old,
            kind: crate::model::Kind::Other,
            advice: Advice::Review,
        };
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![downloads.clone()]));
        page.apply(Update::Insights(vec![(
            file.clone(),
            dashao_huo::insight::Facts::default(),
        )]));
        page.apply(Update::Done);
        let file_i = page
            .entries
            .iter()
            .position(|e| e.path == file.path)
            .expect("file row registered under its folder");
        let keep = dashao_huo::keep::KeepList::default();
        let mut decisions = HashMap::new();
        decisions.insert(
            downloads.path.clone(),
            complete("下载目录", Advice::Suggested),
        );
        decisions.insert(file.path.clone(), complete("独立安装包", Advice::Suggested));
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending(HashSet::new());
        page.mark_ai_analyzed();
        assert!(page.decision(file_i).is_some());
        assert_eq!(page.published_tier(file_i), Some(Advice::Suggested));
        assert!(matches!(
            page.advice_source(file_i),
            AdviceSource::AiConfirmed | AdviceSource::AiReclassified | AdviceSource::AiCapped
        ));
        assert!(
            page.published_directory_evidence(file_i).is_none(),
            "an independent file decision must not fall back to directory detail"
        );
        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        assert_eq!(tour.groups.len(), 2);
        assert!(
            tour.groups
                .iter()
                .all(|g| g.advice == Some(Advice::Suggested))
        );
        assert!(tour.groups.iter().all(|g| g.evidence_from.is_none()));
        let key_for = |path: &std::path::Path| {
            tour.groups
                .iter()
                .find(|g| g.items.iter().any(|e| e.path == path))
                .expect("group")
                .key
                .clone()
        };
        let parent_key = key_for(&downloads.path);
        let file_key = key_for(&file.path);
        assert_ne!(parent_key, file_key);
        assert!(tour.plan_items().is_empty());
        // Include the file and the parent: parent/child total dedups to the
        // covering parent only, never parent + child bytes.
        tour.choose(&file_key, Choice::Include);
        assert_eq!(tour.plan_bytes(), file.size);
        tour.choose(&parent_key, Choice::Include);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![downloads.path.clone()]
        );
        assert_eq!(tour.plan_bytes(), downloads.size);
        // Explicit Keep on the file blocks only its covering parent and
        // remains a tour choice, never an automatic basket check.
        tour.choose(&file_key, Choice::Keep);
        assert!(tour.plan_items().is_empty());
        assert_eq!(crate::cleanup::kept_paths(&tour), vec![file.path.clone()]);
        let mut basket = dashao_huo::basket::Basket::default();
        assert!(basket.is_empty());
        let mut cleanup = crate::cleanup::Cleanup::default();
        let removed = crate::cleanup::prune_kept_conflicts(
            &mut basket,
            &mut cleanup,
            &crate::cleanup::kept_paths(&tour),
        );
        assert!(removed.is_empty() && basket.is_empty());
    }

    #[test]
    fn pending_single_file_stays_unfinished_and_unsent_or_published_files_keep_their_own_origin() {
        use crate::page::AdviceSource;
        let root = PathBuf::from(r"Q:\");
        let old = Some(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 86_400));
        let downloads = entry(&root, "Downloads", 1_572_864_000, true);
        let file = |name: &str, size: u64| Entry {
            name: name.into(),
            path: PathBuf::from(r"Q:\Downloads").join(name),
            is_dir: false,
            size,
            complete: true,
            modified: old,
            kind: crate::model::Kind::Other,
            advice: Advice::Review,
        };
        let failed = file("failed-setup.exe", 524_288_000);
        let purpose_only = file("purpose-only.zip", 524_288_000);
        let unsent = file("unsent-setup.exe", 524_288_000);
        let independent = file("independent-setup.exe", 524_288_000);
        let notes = file("notes.txt", 600);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![downloads.clone()]));
        page.apply(Update::Insights(vec![
            (failed.clone(), dashao_huo::insight::Facts::default()),
            (purpose_only.clone(), dashao_huo::insight::Facts::default()),
            (unsent.clone(), dashao_huo::insight::Facts::default()),
            (independent.clone(), dashao_huo::insight::Facts::default()),
            (notes.clone(), dashao_huo::insight::Facts::default()),
        ]));
        page.apply(Update::Done);
        let row = |page: &Page, path: &std::path::Path| {
            page.entries
                .iter()
                .position(|e| e.path.as_path() == path)
                .expect("row")
        };
        let failed_i = row(&page, &failed.path);
        let purpose_i = row(&page, &purpose_only.path);
        let unsent_i = row(&page, &unsent.path);
        let independent_i = row(&page, &independent.path);
        let notes_i = row(&page, &notes.path);
        assert_eq!(page.entries[failed_i].advice, Advice::Suggested);
        assert_eq!(page.entries[purpose_i].advice, Advice::Suggested);
        assert_eq!(page.entries[unsent_i].advice, Advice::Suggested);
        assert_eq!(page.entries[independent_i].advice, Advice::Suggested);
        let notes_local = page.entries[notes_i].advice;

        let keep = dashao_huo::keep::KeepList::default();
        let mut decisions = HashMap::new();
        decisions.insert(
            downloads.path.clone(),
            complete("下载目录", Advice::Suggested),
        );
        decisions.insert(
            purpose_only.path.clone(),
            Decision {
                purpose: "只有用途".into(),
                ..Default::default()
            },
        );
        decisions.insert(
            independent.path.clone(),
            complete("独立安装包", Advice::Review),
        );
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending([failed.path.clone()].into());
        page.mark_ai_analyzed();

        // Sent to the model and failed: real unfinished state, demoted from
        // the local Suggested tier, never cleanup advice or directory
        // evidence.
        assert!(page.ai_pending(failed_i));
        assert_eq!(page.entries[failed_i].advice, Advice::Review);
        assert_eq!(page.advice_source(failed_i), AdviceSource::Pending);
        assert!(page.decision(failed_i).is_none());
        assert!(page.published_tier(failed_i).is_none());
        assert!(page.published_directory_evidence(failed_i).is_none());

        // Sent to the model and answered with purpose only: still unfinished
        // even without a pending-set echo; no local-rule origin or suggestion.
        assert!(!page.ai_pending(purpose_i));
        assert_eq!(page.entries[purpose_i].advice, Advice::Review);
        assert_eq!(page.advice_source(purpose_i), AdviceSource::Pending);
        assert!(page.decision(purpose_i).is_some_and(|d| !d.is_complete()));
        assert!(page.published_tier(purpose_i).is_none());
        assert!(page.published_directory_evidence(purpose_i).is_none());

        // Not sent to the model: local rule remains local, and the parent
        // directory decision is only non-tier evidence, never a file tier.
        assert!(!page.ai_pending(unsent_i));
        assert_eq!(page.entries[unsent_i].advice, Advice::Suggested);
        assert_eq!(page.advice_source(unsent_i), AdviceSource::Local);
        assert!(page.decision(unsent_i).is_none());
        assert!(page.published_tier(unsent_i).is_none());
        assert!(!page.ai_pending(notes_i));
        assert_eq!(page.entries[notes_i].advice, notes_local);
        assert_eq!(page.advice_source(notes_i), AdviceSource::Local);
        assert!(page.decision(notes_i).is_none());
        assert!(page.published_tier(notes_i).is_none());

        // Independently published file: its own Review decision wins over
        // the parent's Suggested decision; it does not inherit the parent
        // and does not fall back to directory evidence.
        assert_eq!(
            page.decision(independent_i).map(|d| d.purpose.as_str()),
            Some("独立安装包")
        );
        assert_eq!(page.entries[independent_i].advice, Advice::Review);
        assert_eq!(page.published_tier(independent_i), Some(Advice::Review));
        assert_eq!(
            page.advice_source(independent_i),
            AdviceSource::AiReclassified
        );
        assert!(page.published_directory_evidence(independent_i).is_none());

        let tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        assert!(
            tour.groups.iter().all(|g| g
                .items
                .iter()
                .all(|e| e.path != failed.path && e.path != purpose_only.path)),
            "unfinished single files must not appear as cleanup suggestion or detail"
        );
        let group_for = |path: &std::path::Path| {
            tour.groups
                .iter()
                .find(|g| g.items.iter().any(|e| e.path.as_path() == path))
                .expect("group")
        };
        let independent_group = group_for(&independent.path);
        assert_eq!(independent_group.advice, Some(Advice::Review));
        assert!(independent_group.evidence_from.is_none());
        let unsent_group = group_for(&unsent.path);
        assert_eq!(unsent_group.advice, None);
        assert_eq!(
            unsent_group.evidence_from.as_deref(),
            Some(downloads.path.as_path())
        );
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.plan_bytes(), 0);
    }
}
