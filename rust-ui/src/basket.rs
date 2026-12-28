//! Explicit choices survive navigation. Only outermost choices enter the preview.
use crate::{
    keep::KeepList,
    model::{self, Advice, Entry},
};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashSet},
    path::Path,
};

// Keep the original path for display and preflight. Use a separate Windows
// key for comparison; never collapse a non-Unicode name into a lossy alias.
fn key(path: &Path) -> Option<String> {
    let raw = path.to_str()?.replace('/', "\\").to_lowercase();
    let raw = raw.trim_end_matches('\\');
    let canonical = if let Some(rest) = raw.strip_prefix(r"\\?\unc\") {
        format!(r"\\{rest}")
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(raw).to_owned()
    };
    let tail = if let Some(rest) = canonical.strip_prefix(r"\\") {
        if rest.split('\\').count() < 2 {
            return None;
        }
        rest
    } else if let Some(rest) = canonical
        .strip_prefix(r"<示例>\")
        .or_else(|| canonical.strip_prefix(r"<disk-a>\"))
        .or_else(|| canonical.strip_prefix(r"<disk-b>\"))
    {
        // Synthetic sample/automation roots share the sample namespace so
        // selection math can be exercised without real drives.
        rest
    } else {
        let [drive, b':', ..] = canonical.as_bytes() else {
            return None;
        };
        if !drive.is_ascii_alphabetic() {
            return None;
        }
        if canonical.len() == 2 {
            return Some(canonical);
        }
        canonical[2..].strip_prefix('\\')?
    };
    if tail.contains([':', '\0']) || tail.split('\\').any(|s| matches!(s, "" | "." | "..")) {
        return None;
    }
    Some(canonical)
}

fn below(child: &str, parent: &str) -> bool {
    child
        .strip_prefix(parent)
        .is_some_and(|tail| tail.starts_with('\\'))
}

#[derive(Default, Clone)]
pub struct Basket {
    picks: BTreeMap<String, Entry>,
    copies: BTreeMap<Vec<String>, Vec<Entry>>,
    // Outermost pick keys suspended because they (alone or with the other
    // picks) would delete every copy of a registered duplicate group.
    // The user's picks stay in `picks` (no silent deselection); the
    // suspended picks are excluded from `entries()`/`bytes()`/`len()` and
    // from last-copy/survivor math until the conflict resolves, so no
    // downstream cleanup snapshot can contain the last copy. See
    // `has_unresolved_conflict` — assembly must still block submission
    // while this is non-empty (basket-fix/receipt.md).
    conflicted: HashSet<String>,
    blocked: OnceCell<HashSet<String>>,
    // Materialize only when the preview is opened, not for each footer update.
    preview: OnceCell<Vec<Entry>>,
    count: usize,
    total: u128,
}

impl Basket {
    // Findings outlive their drawer. A directory containing every remaining
    // copy has the same effect as selecting the last file individually.
    pub fn remember_group<'a>(&mut self, group: impl Iterator<Item = &'a Entry>) -> bool {
        let mut paths = BTreeMap::new();
        for entry in group {
            if let Some(k) = key(&entry.path) {
                paths.insert(k, entry.clone());
            }
        }
        if paths.len() < 2 {
            return false;
        }
        // F1 fix: a group discovered after the copies were picked must NOT
        // silently delete the first copy's pick or any ancestor pick (the
        // old `retain` also dropped coverage of never-picked siblings
        // under that ancestor). Instead register the group and suspend
        // only the single outermost pick covering the lexicographically
        // first copy (see `refresh_conflicts`): that pick stays in
        // `picks`, leaves the preview/submission surface, and becomes
        // submittable again exactly as-is once the conflict resolves
        // (pick removed by the user, or `forget_group`/`invalidate`).
        let conflict = paths
            .keys()
            .all(|k| self.picks.contains_key(k) || self.has_parent(k));
        let (paths, entries) = paths.into_iter().unzip();
        self.copies.insert(paths, entries);
        self.blocked.take();
        self.refresh_conflicts();
        self.recount();
        conflict
    }

    /// True while a registered duplicate group has every copy picked
    /// (directly or via an ancestor pick). Assembly must block cleanup
    /// submission and notify the user; the basket already excludes the
    /// suspended pick from `entries()`, but that is defence in depth,
    /// not a substitute for the downstream guard (see basket-fix patch).
    pub fn has_unresolved_conflict(&self) -> bool {
        !self.conflicted.is_empty()
    }

    /// Suspended outermost picks (`picks` retained, excluded from the
    /// preview), in stable key order. For notification/badge UI.
    pub fn conflicted_picks(&self) -> Vec<Entry> {
        self.picks
            .iter()
            .filter(|(k, _)| self.conflicted.contains(*k))
            .map(|(_, e)| e.clone())
            .collect()
    }

    /// Registered groups whose every copy is currently picked/covered.
    pub fn unresolved_conflict_groups(&self) -> Vec<Vec<Entry>> {
        self.copies
            .iter()
            .filter(|(keys, _)| {
                keys.iter()
                    .all(|k| self.picks.contains_key(k) || self.has_parent(k))
            })
            .map(|(_, entries)| entries.clone())
            .collect()
    }

    /// Forget every registered group containing `path` and re-derive
    /// conflicts. Only for callers that know the group is stale (rescan /
    /// `invalidate` paths); suspended picks then re-enter the preview
    /// exactly as picked — nothing is added, removed or narrowed.
    pub fn forget_group(&mut self, path: &Path) -> bool {
        let Some(k) = key(path) else { return false };
        let before = self.copies.len();
        self.copies.retain(|group, _| !group.contains(&k));
        let changed = self.copies.len() != before;
        if changed {
            self.blocked.take();
            self.refresh_conflicts();
            self.recount();
        }
        changed
    }

    fn outermost_covering(&self, k: &str) -> Option<String> {
        self.picks
            .iter()
            .filter(|(p, e)| *p == k || (e.is_dir && below(k, p)))
            .map(|(p, _)| p.clone())
            .min_by_key(|p| p.len())
    }

    fn effectively_selected(&self, k: &str) -> bool {
        self.picks
            .iter()
            .any(|(p, e)| !self.conflicted.contains(p) && (*p == k || (e.is_dir && below(k, p))))
    }

    fn refresh_conflicts(&mut self) {
        if self.copies.is_empty() {
            if !self.conflicted.is_empty() {
                self.conflicted.clear();
                self.blocked.take();
            }
            return;
        }
        let mut next = HashSet::new();
        for group in self.copies.keys() {
            if group
                .iter()
                .all(|k| self.picks.contains_key(k) || self.has_parent(k))
                && let Some(outer) = self.outermost_covering(&group[0])
            {
                next.insert(outer);
            }
        }
        if next != self.conflicted {
            self.conflicted = next;
            self.blocked.take();
        }
    }

    fn recount(&mut self) {
        self.preview.take();
        self.count = 0;
        self.total = 0;
        for (k, e) in &self.picks {
            if !self.has_parent(k) && !self.conflicted.contains(k) {
                self.count += 1;
                self.total += u128::from(e.size);
            }
        }
    }

    fn after_mutation(&mut self) {
        if !self.copies.is_empty() {
            self.refresh_conflicts();
            self.recount();
        }
    }

    /// Any pick (including a covered one) strictly below `path`.
    pub fn has_picked_descendant(&self, path: &Path) -> bool {
        key(path).is_some_and(|k| self.has_picked_descendant_key(&k))
    }

    fn has_picked_descendant_key(&self, k: &str) -> bool {
        self.picks.keys().any(|p| below(p, k))
    }

    /// Batch-only add (F2 fix): the "pick all clean in list" action.
    /// Unlike manual `toggle`, this never removes an existing pick and
    /// refuses an ancestor of any already-picked descendant (and any
    /// covered row), so a batch click cannot silently expand a user's
    /// single pick to a whole parent directory (hiding the child pick
    /// in the preview and resurrecting it later) or add a hidden covered
    /// pick. Direct manual selection of a parent row still goes through
    /// `toggle` and is deliberately unchanged. Returns true only if the
    /// entry is now an effective (submittable) pick.
    pub fn add_for_batch(&mut self, e: &Entry, keep: &KeepList) -> bool {
        let Some(k) = key(&e.path) else {
            return false;
        };
        if self.picks.contains_key(&k) || self.has_parent(&k) || self.has_picked_descendant_key(&k)
        {
            return false;
        }
        self.toggle(e, keep);
        self.picks.contains_key(&k) && !self.conflicted.contains(&k)
    }

    pub fn last_copy(&self, path: &Path) -> bool {
        if self.copies.is_empty() {
            return false;
        }
        let blocked = self.blocked.get_or_init(|| {
            let mut out = HashSet::new();
            for group in self.copies.keys() {
                // Suspended (conflicted) picks delete nothing, so copies
                // covered only by them are still free/last copies.
                let mut free = group.iter().filter(|k| !self.effectively_selected(k));
                let Some(first) = free.next() else {
                    continue;
                };
                let mut common = first.as_str();
                for other in free {
                    while !common.is_empty() && !below(other, common) {
                        common = common.rsplit_once('\\').map_or("", |(parent, _)| parent);
                    }
                }
                while !common.is_empty() {
                    out.insert(common.to_owned());
                    common = common.rsplit_once('\\').map_or("", |(parent, _)| parent);
                }
            }
            out
        });
        key(path).is_some_and(|k| blocked.contains(&k))
    }

    pub fn survivors(&self) -> Vec<Vec<Entry>> {
        self.copies
            .iter()
            .filter_map(|(keys, entries)| {
                let left: Vec<_> = keys
                    .iter()
                    .zip(entries)
                    .filter(|(k, _)| !self.effectively_selected(k))
                    .map(|(_, e)| e.clone())
                    .collect();
                (left.len() != keys.len()).then_some(left)
            })
            .collect()
    }

    pub fn contains(&self, path: &Path) -> bool {
        !self.picks.is_empty() && key(path).is_some_and(|k| self.picks.contains_key(&k))
    }

    fn has_parent(&self, k: &str) -> bool {
        k.rmatch_indices('\\')
            .any(|(i, _)| self.picks.get(&k[..i]).is_some_and(|e| e.is_dir))
    }

    pub fn covered(&self, path: &Path) -> bool {
        !self.picks.is_empty() && key(path).is_some_and(|k| self.has_parent(&k))
    }

    /// Same row/protection/whitelist/completeness rules as `toggle`,
    /// without the last-copy check that depends on the current picks.
    fn selectable_key(e: &Entry, keep: &KeepList) -> Option<String> {
        let k = key(&e.path)?;
        // A stale row snapshot must not re-admit a database/virtual-disk
        // file that current path rules hard-protect (old selections from
        // before this rule existed reach here with a Review tier).
        let hard_file = !e.is_dir
            && e.path
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
                .is_some_and(|name| {
                    model::database_file_name(&name) || model::virtual_disk_file_name(&name)
                });
        if !e.complete
            || hard_file
            || e.advice == Advice::Protected
            || keep.covers(&e.path)
            || model::analyze(e).1 == Advice::Protected
            || k.len() <= 2
            || (k.starts_with(r"\\") && k[2..].split('\\').count() < 3)
        {
            return None;
        }
        Some(k)
    }

    pub fn toggle(&mut self, e: &Entry, keep: &KeepList) {
        let Some(k) = key(&e.path) else {
            return;
        };
        if self.picks.contains_key(&k) {
            self.remove_key(&k);
            return;
        }
        if Self::selectable_key(e, keep).is_none() || self.last_copy(&e.path) {
            return;
        }
        let covered = self.has_parent(&k);
        // Only an outermost directory can change the visibility of other picks.
        // With duplicate groups registered, suspended picks are excluded
        // from the counters, so incremental +/- can underflow; skip it
        // and let `after_mutation` recount from scratch instead.
        if !covered && self.copies.is_empty() {
            self.preview.take();
            if e.is_dir {
                let prefix = format!(r"{k}\");
                for (child, item) in self
                    .picks
                    .range(prefix.clone()..)
                    .take_while(|(s, _)| s.starts_with(&prefix))
                {
                    if !self.has_parent(child) {
                        self.count -= 1;
                        self.total -= u128::from(item.size);
                    }
                }
            }
            self.count += 1;
            self.total += u128::from(e.size);
        }
        self.blocked.take();
        self.picks.insert(k, e.clone());
        // A pick added after its group was registered can complete an
        // all-copies-selected conflict; suspend it from the preview
        // instead of letting it reach cleanup. No-op with no groups.
        self.after_mutation();
    }

    pub fn remove(&mut self, path: &Path) {
        if let Some(k) = key(path) {
            self.remove_key(&k);
        }
    }

    fn remove_key(&mut self, k: &str) {
        let Some(item) = self.picks.remove(k) else {
            return;
        };
        self.blocked.take();
        if self.has_parent(k) {
            self.after_mutation();
            return;
        }
        self.preview.take();
        if self.copies.is_empty() {
            self.count -= 1;
            self.total -= u128::from(item.size);
        }
        if item.is_dir && self.copies.is_empty() {
            let prefix = format!(r"{k}\");
            for (child, e) in self
                .picks
                .range(prefix.clone()..)
                .take_while(|(s, _)| s.starts_with(&prefix))
            {
                if !self.has_parent(child) {
                    self.count += 1;
                    self.total += u128::from(e.size);
                }
            }
        }
        self.after_mutation();
    }

    pub fn clear(&mut self) {
        self.retain(|_, _| false);
    }

    fn retain(&mut self, keep: impl Fn(&str, &Entry) -> bool) {
        let before = self.picks.len();
        self.picks.retain(|k, e| keep(k, e));
        if self.picks.len() == before {
            return;
        }
        self.blocked.take();
        self.preview.take();
        self.count = 0;
        self.total = 0;
        for (k, e) in &self.picks {
            if !self.has_parent(k) {
                self.count += 1;
                self.total += u128::from(e.size);
            }
        }
        // Groups may now be incomplete (unsuspend the rest exactly) or,
        // after `invalidate` drops groups, wholly gone.
        self.refresh_conflicts();
        self.recount();
    }

    pub fn invalidate(&mut self, path: &Path) {
        if path.as_os_str().is_empty() {
            self.retain(|k, _| !k.starts_with(r"<示例>\"));
        } else if let Some(scope) = key(path) {
            self.retain(|k, _| k != scope && !below(k, &scope) && !below(&scope, k));
            self.copies
                .retain(|group, _| !group.iter().all(|k| k == &scope || below(k, &scope)));
            self.blocked.take();
            self.refresh_conflicts();
            self.recount();
        }
    }

    pub fn protect(&mut self, keep: &KeepList) {
        self.retain(|_, e| !keep.covers(&e.path));
    }

    /// Copy the full manual selection as an independent snapshot for the
    /// file-browser preview. It keeps the exact same picks, known duplicate
    /// groups and suspended conflicts; the real basket is untouched.
    pub fn snapshot(&self) -> Self {
        self.clone()
    }

    /// Build an independent explicit-plan snapshot without merging the
    /// manual picks. Known duplicate groups recorded on `self` are carried
    /// over, and every entry goes through the same completeness, protected,
    /// hard-file, whitelist and path rules as `toggle`. Selecting all copies
    /// of a known group (directly or through an ancestor) suspends the
    /// outermost pick via `refresh_conflicts`, so submission cannot bypass
    /// the last-copy guard, and the caller's manual basket is unchanged.
    pub fn isolated_snapshot(&self, entries: &[Entry], keep: &KeepList) -> Self {
        let mut out = Basket {
            picks: BTreeMap::new(),
            copies: self.copies.clone(),
            conflicted: HashSet::new(),
            blocked: OnceCell::new(),
            preview: OnceCell::new(),
            count: 0,
            total: 0,
        };
        for entry in entries {
            let Some(k) = Self::selectable_key(entry, keep) else {
                continue;
            };
            if out.picks.contains_key(&k) {
                continue;
            }
            out.picks.insert(k, entry.clone());
        }
        out.refresh_conflicts();
        out.recount();
        out
    }

    pub fn entries(&self) -> &[Entry] {
        self.preview.get_or_init(|| {
            let mut targets: Vec<_> = self
                .picks
                .iter()
                .filter(|(k, _)| !self.has_parent(k) && !self.conflicted.contains(k.as_str()))
                .map(|(_, e)| e.clone())
                .collect();
            // Keep sensitive items first and preserve stable path order within a tier.
            targets.sort_by_key(|e| match e.advice {
                Advice::Review | Advice::Protected => 0,
                Advice::Suggested => 1,
                Advice::Clean => 2,
            });
            targets
        })
    }

    pub fn bytes(&self) -> u64 {
        self.total.min(u128::from(u64::MAX)) as u64
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    fn item(path: &str, size: u64, is_dir: bool) -> Entry {
        Entry {
            path: path.into(),
            size,
            is_dir,
            name: Path::new(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }

    #[test]
    fn nested_choices_survive_parent_removal_in_either_order() {
        let picks = [
            item(r"D:\Photos", 100, true),
            item(r"D:\Photos\Raw", 40, true),
            item(r"D:\Photos\Raw\a.jpg", 17, false),
        ];
        let keep = KeepList::default();
        for order in [[2, 1, 0], [0, 1, 2], [1, 0, 2], [2, 0, 1]] {
            let mut b = Basket::default();
            for i in order {
                b.toggle(&picks[i], &keep);
            }
            assert!(b.contains(&picks[2].path) && b.covered(&picks[2].path));
            assert!(!b.covered(Path::new(r"D:\Photos2\a.jpg")));
            for pick in &picks {
                assert_eq!((b.len(), b.bytes()), (1, pick.size));
                assert_eq!(b.entries()[0].path, pick.path);
                b.remove(&pick.path);
            }
            assert!(b.is_empty() && b.entries().is_empty());
        }
    }

    #[test]
    fn refresh_is_scoped_and_normalizes_drive_and_unc_aliases() {
        let mut b = Basket::default();
        let keep = KeepList::default();
        for path in [
            r"D:\media",
            r"D:\media\tv\a",
            r"D:\media-other",
            r"E:\media",
            r"\\server\share\app",
            r"<示例>\doc.pdf",
        ] {
            b.toggle(&item(path, 1, true), &keep);
        }
        assert!(b.contains(Path::new(r"\\?\UNC\SERVER\share\app")));
        assert!(b.covered(Path::new("d:/MEDIA/tv")));
        b.invalidate(Path::new(r"\\?\D:\MEDIA\TV\"));
        assert_eq!(b.bytes(), 4);
        b.invalidate(Path::new(r"D:\"));
        b.invalidate(Path::new(""));
        assert_eq!(b.bytes(), 2);
        assert!(b.contains(Path::new(r"E:\media")));
    }

    #[test]
    fn all_selection_sources_preserve_a_copy_even_if_check_runs_after_selection() {
        let a = item(r"D:\Photos\a.jpg", 8, false);
        let b = item(r"D:\Photos\raw\b.jpg", 8, false);
        let dir = item(r"D:\Photos", 16, true);
        let sub = item(r"D:\Photos\raw", 8, true);
        let keep = KeepList::default();
        let mut basket = Basket::default();
        basket.toggle(&a, &keep);
        basket.toggle(&dir, &keep);
        assert!(basket.remember_group([&a, &b].into_iter()));
        // F1 fix: picks are NOT deleted; the covering dir pick is
        // suspended from the preview until the user resolves it.
        assert!(basket.is_empty());
        assert!(basket.contains(&a.path) && basket.contains(&dir.path));
        assert!(basket.has_unresolved_conflict());
        assert_eq!(basket.conflicted_picks()[0].path, dir.path);
        // Explicit manual uncheck of the suspended parent is the user's
        // resolution; the individually picked child then resurrects
        // (b remains the free survivor, so this cannot delete both).
        basket.toggle(&dir, &keep);
        assert_eq!((basket.len(), basket.bytes()), (1, 8));
        assert!(!basket.has_unresolved_conflict());
        basket.toggle(&a, &keep);
        assert!(basket.is_empty());
        basket.toggle(&a, &keep);
        assert!(basket.last_copy(&sub.path));
        basket.toggle(&sub, &keep);
        basket.toggle(&b, &keep);
        assert_eq!(basket.len(), 1);
        assert_eq!(basket.survivors()[0][0].path, b.path);
        basket.clear();
        basket.toggle(&sub, &keep);
        assert!(basket.last_copy(&a.path));
        basket.invalidate(&dir.path);
        assert!(basket.is_empty() && !basket.last_copy(&dir.path));
    }

    fn entry_paths(b: &Basket) -> Vec<std::path::PathBuf> {
        b.entries().iter().map(|e| e.path.clone()).collect()
    }

    #[test]
    fn selection_isolation_main_sequence_unrelated_survives_group_and_undo() {
        let keep = KeepList::default();
        let u1 = item(r"D:\Videos\movie.mkv", 400, false);
        let i1 = item(r"D:\Downloads\setup.zip", 100, false);
        let i2 = item(r"D:\Downloads\old\setup.zip", 100, false);
        let p = item(r"D:\Downloads", 230, true);
        let mut b = Basket::default();
        b.toggle(&u1, &keep);
        assert_eq!((b.len(), b.bytes()), (1, 400));
        // AI publish equivalent at basket level: nothing calls toggle.
        assert_eq!((b.len(), b.bytes()), (1, 400));
        assert!(!b.remember_group([&i1, &i2].into_iter()));
        assert_eq!((b.len(), b.bytes()), (1, 400));
        assert!(!b.last_copy(&i2.path));
        b.toggle(&i1, &keep);
        assert_eq!((b.len(), b.bytes()), (2, 500));
        assert!(b.last_copy(&i2.path));
        assert!(b.last_copy(&p.path));
        b.toggle(&i2, &keep); // last-copy guard refuses
        assert_eq!((b.len(), b.bytes()), (2, 500));
        assert_eq!(b.survivors()[0][0].path, i2.path);
        assert!(!b.add_for_batch(&i2, &keep));
        b.toggle(&i1, &keep); // undo only this pick, never clear()
        assert_eq!((b.len(), b.bytes()), (1, 400));
        assert!(b.contains(&u1.path) && !b.last_copy(&i2.path));
        assert_eq!(entry_paths(&b), vec![u1.path.clone()]);
    }

    #[test]
    fn selection_isolation_cross_drive_same_name_only_first_key_suspended() {
        let keep = KeepList::default();
        let u1 = item(r"D:\Videos\movie.mkv", 400, false);
        let c1 = item(r"C:\DL\setup.zip", 100, false);
        let d1 = item(r"D:\DL\setup.zip", 100, false);
        let mut b = Basket::default();
        b.toggle(&c1, &keep);
        b.toggle(&d1, &keep);
        b.toggle(&u1, &keep);
        assert_eq!(b.bytes(), 600);
        assert!(b.remember_group([&c1, &d1].into_iter()));
        // Suspended, not deleted: c1 pick retained, d1/u1 submittable.
        assert!(b.contains(&c1.path));
        assert_eq!(b.conflicted_picks()[0].path, c1.path);
        assert!(b.contains(&d1.path) && b.contains(&u1.path));
        assert_eq!(b.bytes(), 500);
        assert_eq!(entry_paths(&b), vec![d1.path.clone(), u1.path.clone()]);
        assert_eq!(b.survivors()[0][0].path, c1.path);
        // Resolving by unpicking d1 frees the last copy, so c1 (retained)
        // becomes submittable again exactly as picked.
        b.toggle(&d1, &keep);
        assert!(!b.has_unresolved_conflict());
        assert_eq!(entry_paths(&b), vec![c1.path.clone(), u1.path.clone()]);
        assert_eq!(b.bytes(), 500);
    }

    #[test]
    fn selection_isolation_parent_conflict_f1_suspends_not_deletes() {
        let keep = KeepList::default();
        let u1 = item(r"D:\Videos\movie.mkv", 400, false);
        let i1 = item(r"D:\Downloads\setup.zip", 100, false);
        let i2 = item(r"D:\Downloads\old\setup.zip", 100, false);
        let driver = item(r"D:\Downloads\driver.zip", 30, false);
        let p = item(r"D:\Downloads", 230, true);
        let mut b = Basket::default();
        b.toggle(&u1, &keep);
        b.toggle(&p, &keep);
        assert_eq!((b.len(), b.bytes()), (2, 630));
        assert!(b.remember_group([&i1, &i2].into_iter()));
        // F1: ancestor pick retained but suspended; preview drops only
        // the suspended outermost pick. driver.zip was never picked, so
        // it is in neither set (no resurrection, no silent expansion).
        assert!(b.contains(&u1.path) && b.contains(&p.path));
        assert!(b.has_unresolved_conflict());
        assert_eq!(b.conflicted_picks()[0].path, p.path);
        assert_eq!(b.unresolved_conflict_groups().len(), 1);
        assert_eq!((b.len(), b.bytes()), (1, 400));
        assert_eq!(entry_paths(&b), vec![u1.path.clone()]);
        assert!(!entry_paths(&b).contains(&driver.path));
        assert!(b.survivors().is_empty()); // nothing effectively selected
        assert!(b.last_copy(&p.path)); // common ancestor of the free copies
        // Stale-group resolution restores the parent pick exactly.
        assert!(b.forget_group(&i1.path));
        assert!(!b.has_unresolved_conflict());
        assert_eq!((b.len(), b.bytes()), (2, 630));
        assert!(entry_paths(&b).contains(&p.path));
        // Manual uncheck of a suspended parent is also a valid resolution.
        let mut b = Basket::default();
        b.toggle(&u1, &keep);
        b.toggle(&p, &keep);
        assert!(b.remember_group([&i1, &i2].into_iter()));
        b.toggle(&p, &keep);
        assert!(!b.contains(&p.path) && !b.has_unresolved_conflict());
        assert_eq!(entry_paths(&b), vec![u1.path.clone()]);
    }

    #[test]
    fn selection_isolation_batch_ancestor_f2_refused_manual_parent_kept() {
        let keep = KeepList::default();
        let u1 = item(r"D:\Videos\movie.mkv", 400, false);
        let i1 = item(r"D:\Downloads\setup.zip", 100, false);
        let p = item(r"D:\Downloads", 230, true);
        let mut b = Basket::default();
        b.toggle(&u1, &keep);
        b.toggle(&i1, &keep);
        assert_eq!(b.bytes(), 500);
        assert!(b.has_picked_descendant(&p.path));
        // Batch must not expand the single child pick to the parent.
        assert!(!b.add_for_batch(&p, &keep));
        assert!(!b.contains(&p.path));
        assert_eq!((b.len(), b.bytes()), (2, 500));
        // Direct manual selection of the parent row is unchanged.
        b.toggle(&p, &keep);
        assert!(b.contains(&p.path));
        assert_eq!(b.bytes(), 630);
        assert!(b.covered(&i1.path));
        b.remove(&p.path); // manual semantics: child pick resurrects
        assert_eq!(b.bytes(), 500);
        // Batch with no picked descendant adds the parent normally, and
        // a second batch call never unchecks it or adds covered rows.
        let mut b = Basket::default();
        assert!(b.add_for_batch(&p, &keep));
        assert_eq!(b.bytes(), 230);
        assert!(!b.add_for_batch(&p, &keep));
        assert!(b.contains(&p.path));
        assert!(!b.add_for_batch(&i1, &keep));
        assert!(!b.contains(&i1.path)); // no hidden covered pick inserted
        b.remove(&p.path);
        assert!(b.is_empty()); // nothing resurrects from the batch adds
        // Within one batch, child-first also blocks the later parent
        // (conservative under-selection; manual parent remains possible).
        let mut b = Basket::default();
        assert!(b.add_for_batch(&i1, &keep));
        assert!(!b.add_for_batch(&p, &keep));
        assert_eq!(b.bytes(), 100);
    }

    #[test]
    fn reject_protected_partial_or_ambiguous_targets_without_io() {
        let mut b = Basket::default();
        let keep = KeepList::default();
        for p in [
            r"D:\",
            r"D:foo",
            r"foo",
            r"D:\foo\..\bar",
            r"D:\Windows\Cache",
            r"\\server\share",
        ] {
            b.toggle(&item(p, 99, true), &keep);
        }
        let mut entry = item(r"D:\Archive", 20, true);
        entry.complete = false;
        b.toggle(&entry, &keep);
        entry.complete = true;
        entry.advice = Advice::Protected;
        b.toggle(&entry, &keep);
        assert!(b.is_empty());
    }
}
