use crate::insight::Facts;
use std::{
    collections::{BTreeMap, HashSet},
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) mod journal;
mod snapshot;
pub use snapshot::RefreshTarget;

pub(crate) const MAX_TOTALS: usize = 750_000;
const MAX_NAMES: usize = 36 * 1024 * 1024;

// Only directories survive a scan. Parent IDs avoid storing the same full
// path prefix thousands of times. Missing keys are always measured on demand.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub(crate) struct Total {
    pub bytes: u64,
    pub skipped: u64,
    pub facts: Facts,
    pub modified: u64,
}

// Use NTFS ticks throughout so a directory can round-trip through the
// snapshot without breaking the exact timestamp comparison at preflight.
const EPOCH_TICKS: u64 = 116_444_736_000_000_000;
pub(crate) fn ticks(time: Option<SystemTime>) -> u64 {
    time.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_nanos() / 100).ok())
        .and_then(|n| EPOCH_TICKS.checked_add(n))
        .unwrap_or_default()
}
pub(crate) fn timestamp(ticks: u64) -> Option<SystemTime> {
    let ticks = ticks.checked_sub(EPOCH_TICKS)?;
    UNIX_EPOCH.checked_add(Duration::new(
        ticks / 10_000_000,
        ((ticks % 10_000_000) * 100) as u32,
    ))
}

impl Total {
    pub fn add(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.skipped = self.skipped.saturating_add(other.skipped);
        self.facts.absorb_newest(&other.facts);
    }
}

#[derive(Debug)]
pub struct Index {
    root: PathBuf,
    // Keeping children adjacent permits scoped discovery without walking the
    // whole drive index whenever a subfolder is opened.
    children: BTreeMap<(usize, OsString), usize>,
    totals: Vec<Total>,
    // Per-index discovery hints only. Never persisted or used to authorize an action.
    pub(crate) finding_hints: std::sync::OnceLock<Vec<std::sync::atomic::AtomicU8>>,
    // A changed parent still indexes its unaffected children, but its own
    // aggregate must come from a new directory listing.
    dirty: HashSet<usize>,
    name_bytes: usize,
    snapshot: Option<snapshot::Stamp>,
    cursor: Option<journal::Cursor>,
    truncated: bool,
}

impl Index {
    pub(crate) fn new(root: &Path) -> Self {
        Self::empty(root, snapshot::Stamp::capture(root))
    }

    fn empty(root: &Path, snapshot: Option<snapshot::Stamp>) -> Self {
        Self {
            root: root.to_owned(),
            children: BTreeMap::new(),
            totals: vec![Total::default()],
            finding_hints: Default::default(),
            dirty: HashSet::new(),
            name_bytes: 0,
            snapshot,
            cursor: None,
            truncated: false,
        }
    }

    pub(crate) fn insert(&mut self, parent: usize, name: OsString) -> Option<usize> {
        if self.totals.len() >= MAX_TOTALS || self.name_bytes + name.len() > MAX_NAMES {
            self.truncated = true;
            return None;
        }
        let id = self.totals.len();
        self.name_bytes += name.len();
        self.children.insert((parent, name), id);
        self.totals.push(Total::default());
        Some(id)
    }

    pub(crate) fn set_cursor(&mut self, cursor: Option<journal::Cursor>) {
        self.cursor = cursor;
    }

    pub(crate) fn cursor(&self) -> Option<journal::Cursor> {
        self.cursor
    }

    pub(crate) fn is_complete(&self) -> bool {
        !self.truncated && self.directories() + 1 == self.totals.len()
    }

    pub(crate) fn set_modified(&mut self, id: usize, modified: u64) {
        self.totals[id].modified = modified;
    }

    pub(crate) fn set(&mut self, id: usize, mut total: Total) {
        if total.modified == 0 {
            total.modified = self.totals[id].modified;
        }
        self.totals[id] = total;
    }

    pub(crate) fn id(&self, path: &Path) -> Option<usize> {
        let mut id = 0;
        for name in path.strip_prefix(&self.root).ok()? {
            id = *self.children.get(&(id, name.to_owned()))?;
        }
        Some(id)
    }

    pub(crate) fn get(&self, path: &Path) -> Option<Total> {
        let id = self.id(path)?;
        (!self.dirty.contains(&id)).then(|| self.totals[id])
    }

    pub(crate) fn children_of(&self, path: &Path) -> impl Iterator<Item = (&OsStr, Total)> {
        self.id(path)
            .into_iter()
            .flat_map(|parent| self.children_by_id(parent))
            .map(|(_, name, total)| (name, total))
    }

    pub(crate) fn children_by_id(
        &self,
        parent: usize,
    ) -> impl Iterator<Item = (usize, &OsStr, Total)> {
        self.children
            .range((parent, OsString::new())..(parent + 1, OsString::new()))
            .filter(|(_, id)| !self.dirty.contains(*id))
            .map(|((_, name), &id)| (id, name.as_os_str(), self.totals[id]))
    }

    pub(crate) fn copy_subtree_from(
        &mut self,
        source: &Index,
        path: &Path,
        destination_parent: usize,
        cancel: &AtomicBool,
    ) -> Option<()> {
        let source_id = source.id(path)?;
        let name = path.file_name()?.to_owned();
        let destination_id = self.insert(destination_parent, name)?;
        self.set(destination_id, source.totals[source_id]);
        let mut stack = vec![(source_id, destination_id)];
        while let Some((old_parent, new_parent)) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            for ((_, name), &old_id) in source
                .children
                .range((old_parent, OsString::new())..(old_parent + 1, OsString::new()))
            {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let new_id = self.insert(new_parent, name.clone())?;
                self.set(new_id, source.totals[old_id]);
                stack.push((old_id, new_id));
            }
        }
        Some(())
    }

    fn mark_changed(&mut self, relative: &Path) {
        self.finding_hints.take();
        self.snapshot = None;
        self.cursor = None;
        let mut id = 0;
        let mut names = relative.iter().peekable();
        while let Some(name) = names.next() {
            self.dirty.insert(id);
            let key = (id, name.to_owned());
            if names.peek().is_none() {
                // A folder recreated at the same path must not inherit old totals.
                self.children.remove(&key);
                break;
            }
            let Some(&next) = self.children.get(&key) else {
                break;
            };
            id = next;
        }
    }

    pub fn directories(&self) -> usize {
        self.children.len()
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The binary crate cannot see `root()`/`get()`; these are the two
    /// facts projection needs: is this a whole-volume snapshot, and does
    /// it cleanly cover `path`?
    pub fn is_volume(&self) -> bool {
        self.root.parent().is_none()
    }

    pub fn covers(&self, path: &Path) -> bool {
        self.get(path).is_some()
    }

    pub(crate) fn snapshot_fresh(&self) -> bool {
        self.snapshot.is_some_and(|stamp| {
            snapshot::Stamp::capture(&self.root).is_some_and(|now| stamp.valid(now))
        })
    }
}

#[derive(Default)]
pub struct IndexCache(Vec<Arc<Index>>);

impl IndexCache {
    /// Replace only the exact resident snapshot that was current when the
    /// job started. Never resurrect a drive evicted by F5 or normal browsing.
    pub fn replace_if_current(&mut self, old: &std::sync::Weak<Index>, new: Arc<Index>) -> bool {
        let Some(slot) = self.0.iter_mut().find(|item| {
            std::sync::Weak::ptr_eq(&Arc::downgrade(item), old) && item.root == new.root
        }) else {
            return false;
        };
        *slot = new;
        true
    }
    pub fn find(&self, path: &Path) -> Option<Arc<Index>> {
        self.0
            .iter()
            .rev()
            .find(|index| index.id(path).is_some())
            .cloned()
    }

    pub fn find_whole(&self, root: &Path) -> Option<Arc<Index>> {
        self.0
            .iter()
            .find(|index| index.root == root && index.dirty.is_empty() && index.is_complete())
            .cloned()
    }

    pub fn invalidate(&mut self, path: &Path) {
        self.0.retain(|index| !overlaps(&index.root, path));
    }

    /// Keep clean branches in memory only. Never clone a large shared index
    /// on the UI thread when a worker is still reading it.
    pub fn changed(&mut self, path: &Path) {
        self.0.retain_mut(|slot| {
            if slot.root.starts_with(path) {
                return false;
            }
            let Ok(relative) = path.strip_prefix(&slot.root) else {
                return true;
            };
            let Some(index) = Arc::get_mut(slot) else {
                return false;
            };
            index.mark_changed(relative);
            true
        });
    }

    pub fn remember(&mut self, index: Arc<Index>) {
        self.0.retain(|old| !old.root.starts_with(&index.root));
        self.0.push(index);
        if self.0.len() > 2 {
            self.0.remove(0);
        }
    }
}

pub fn overlaps(left: &Path, right: &Path) -> bool {
    left.starts_with(right) || right.starts_with(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_drive_refresh_cannot_displace_a_newer_index_or_restore_an_eviction() {
        let root = Path::new("disk");
        let old = Arc::new(Index::new(root));
        let first = Arc::downgrade(&old);
        let mut cache = IndexCache::default();
        cache.remember(old);
        let fresh = Arc::new(Index::new(root));
        assert!(cache.replace_if_current(&first, fresh.clone()));
        assert!(!cache.replace_if_current(&first, Arc::new(Index::new(root))));
        assert!(Arc::ptr_eq(&fresh, &cache.find(root).unwrap()));
        cache.invalidate(&root.join("changed"));
        assert!(!cache.replace_if_current(&Arc::downgrade(&fresh), Arc::new(Index::new(root))));
        assert!(cache.find(root).is_none());
    }

    #[test]
    fn whole_drive_reuse_requires_a_clean_root_index() {
        let root = Path::new("disk");
        let child = root.join("apps");
        let mut cache = IndexCache::default();
        cache.remember(Arc::new(Index::new(&child)));
        assert!(cache.find_whole(root).is_none());
        let mut full = Index::new(root);
        full.insert(0, "apps".into()).unwrap();
        cache.remember(Arc::new(full));
        assert!(cache.find_whole(root).is_some());
        cache.changed(&child.join("updated"));
        assert!(cache.find(&child).is_some());
        assert!(cache.find_whole(root).is_none());
        let mut truncated = Index::new(root);
        truncated.truncated = true;
        cache.remember(Arc::new(truncated));
        assert!(cache.find_whole(root).is_none());
    }

    #[test]
    fn refreshing_a_child_evicts_ancestor_totals_but_not_other_roots() {
        let mut cache = IndexCache::default();
        for base in ["a", "b"] {
            let mut index = Index::new(Path::new(base));
            let id = index.insert(0, "photos".into()).unwrap();
            index.set(
                id,
                Total {
                    bytes: 11,
                    skipped: 0,
                    ..Total::default()
                },
            );
            cache.remember(Arc::new(index));
        }
        let child = Path::new("a/photos");
        assert_eq!(cache.find(child).unwrap().get(child).unwrap().bytes, 11);
        assert!(cache.find(Path::new("a/photos-old")).is_none());
        cache.invalidate(child);
        assert!(cache.find(Path::new("a")).is_none());
        assert!(cache.find(Path::new("b/photos")).is_some());
    }
}
