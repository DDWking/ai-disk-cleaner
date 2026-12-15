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
    } else if let Some(rest) = canonical.strip_prefix(r"<示例>\") {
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

#[derive(Default)]
pub struct Basket {
    picks: BTreeMap<String, Entry>,
    copies: BTreeMap<Vec<String>, Vec<Entry>>,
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
        let first = paths.keys().next().unwrap();
        let conflict = paths
            .keys()
            .all(|k| self.picks.contains_key(k) || self.has_parent(k));
        if conflict {
            self.retain(|k, _| k != first && !below(first, k));
        }
        let (paths, entries) = paths.into_iter().unzip();
        self.copies.insert(paths, entries);
        self.blocked.take();
        conflict
    }

    pub fn last_copy(&self, path: &Path) -> bool {
        if self.copies.is_empty() {
            return false;
        }
        let blocked = self.blocked.get_or_init(|| {
            let mut out = HashSet::new();
            for group in self.copies.keys() {
                let mut free = group
                    .iter()
                    .filter(|k| !self.picks.contains_key(*k) && !self.has_parent(k));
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
                    .filter(|(k, _)| !self.picks.contains_key(*k) && !self.has_parent(k))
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

    pub fn toggle(&mut self, e: &Entry, keep: &KeepList) {
        let Some(k) = key(&e.path) else {
            return;
        };
        if self.picks.contains_key(&k) {
            self.remove_key(&k);
            return;
        }
        if !e.complete
            || self.last_copy(&e.path)
            || e.advice == Advice::Protected
            || keep.covers(&e.path)
            || model::analyze(e).1 == Advice::Protected
            || k.len() <= 2
            || (k.starts_with(r"\\") && k[2..].split('\\').count() < 3)
        {
            return;
        }
        let covered = self.has_parent(&k);
        // Only an outermost directory can change the visibility of other picks.
        if !covered {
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
            return;
        }
        self.preview.take();
        self.count -= 1;
        self.total -= u128::from(item.size);
        if item.is_dir {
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
    }

    pub fn invalidate(&mut self, path: &Path) {
        if path.as_os_str().is_empty() {
            self.retain(|k, _| !k.starts_with(r"<示例>\"));
        } else if let Some(scope) = key(path) {
            self.retain(|k, _| k != scope && !below(k, &scope) && !below(&scope, k));
            self.copies
                .retain(|group, _| !group.iter().all(|k| k == &scope || below(k, &scope)));
            self.blocked.take();
        }
    }

    pub fn protect(&mut self, keep: &KeepList) {
        self.retain(|_, e| !keep.covers(&e.path));
    }

    pub fn entries(&self) -> &[Entry] {
        self.preview.get_or_init(|| {
            let mut targets: Vec<_> = self
                .picks
                .iter()
                .filter(|(k, _)| !self.has_parent(k))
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
            name: path.into(),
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
        assert!(basket.is_empty());
        basket.toggle(&dir, &keep);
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
