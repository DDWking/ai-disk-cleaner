//! Project the current index into a bounded set of actionable directories.
//! We inspect directory metadata only for the winners, never enumerate a
//! second time, and never trust a cached name as a live directory.
use super::{Entry, Index, Total, affected_by_delta, is_link};
use crate::{
    index::timestamp,
    insight::{self, Facts},
    model::{Advice, Kind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

const MAX_DEPTH: usize = 6;
const MAX_VISITS: usize = 65_536;
const MAX_PENDING: usize = 2048;
const MAX_RESULTS: usize = 256;
type Folder = (usize, PathBuf, Option<SystemTime>);
type Row = (Entry, Facts);

fn directory(path: PathBuf, total: Total, modified: Option<SystemTime>) -> Entry {
    Entry {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path,
        is_dir: true,
        size: total.bytes,
        complete: total.skipped == 0,
        modified,
        kind: Kind::Other,
        advice: Advice::Review,
    }
}

fn row(path: PathBuf, total: Total, modified: Option<SystemTime>) -> Row {
    let mut entry = directory(path, total, modified);
    (entry.kind, entry.advice, _) = insight::classify(&entry, &total.facts);
    (entry, total.facts)
}

fn current_directory(path: &Path, depth: usize) -> Option<SystemTime> {
    // A snapshot may predate a rename or a junction. Validate components in
    // order so no lookup descends through a link supplied by a stale index.
    let mut modified = None;
    for component in path
        .ancestors()
        .take(depth)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let meta = fs::symlink_metadata(component).ok()?;
        if is_link(&meta) || !meta.is_dir() {
            return None;
        }
        modified = meta.modified().ok();
    }
    modified
}

pub(super) fn collect(
    folders: Vec<Folder>,
    fresh: &Index,
    cached: Option<&Index>,
    changed_parents: &[PathBuf],
    replaced: &[PathBuf],
    stop: &AtomicBool,
) -> (Vec<Row>, Vec<(PathBuf, crate::identity::Role)>) {
    #[cfg(windows)]
    let mut products = crate::identity::product::Resolver::new(stop);
    #[cfg(windows)]
    let mut probes = Vec::new();
    let mut roles = Vec::new();
    let mut rows = Vec::with_capacity(folders.len());
    let mut pending = BTreeSet::new();
    for (_, path, modified) in folders {
        if stop.load(Ordering::Relaxed) {
            return (Vec::new(), Vec::new());
        }
        let Some((index, total)) = fresh.get(&path).map(|t| (fresh, t)).or_else(|| {
            (!affected_by_delta(&path, changed_parents, replaced))
                .then(|| Some((cached?, cached?.get(&path)?)))
                .flatten()
        }) else {
            continue;
        };
        if total.bytes > 0 {
            pending.insert((total.bytes, path.clone(), 1));
            if pending.len() > MAX_PENDING {
                pending.pop_first();
            }
        }
        let direct = row(path, total, modified);
        if let Some(role) = crate::identity::detect(&direct.0, direct.1, index) {
            roles.push((direct.0.path.clone(), role));
            #[cfg(windows)]
            if direct.0.complete
                && matches!(
                    roles.last().map(|r| &r.1),
                    Some(crate::identity::Role::Application | crate::identity::Role::Programs)
                )
            {
                // Single-program folders and simple wrappers tend to yield a
                // name with one probe. Don't spend the budget in disk order.
                let simple = match direct.1.direct_counts() {
                    (0, 1) => 2,
                    (1, 0) => 1,
                    _ => 0,
                };
                let rank = (std::cmp::Reverse(simple), std::cmp::Reverse(direct.0.size));
                probes.push((rank, rows.len(), roles.len() - 1, index));
            }
        }
        rows.push(direct);
    }
    #[cfg(windows)]
    {
        probes.sort_unstable_by_key(|p| (p.0, p.1));
        for (_, row, pos, index) in probes {
            if stop.load(Ordering::Relaxed) {
                return (Vec::new(), Vec::new());
            }
            let (entry, facts) = &rows[row];
            roles[pos].1 = products.refine(entry, *facts, index, roles[pos].1.clone());
        }
    }

    let mut visits = 0;
    let mut ranked = BTreeMap::new();
    'walk: while let Some((_, parent, depth)) = pending.pop_last() {
        let depth = depth + 1;
        // Freshly measured branches and the clean siblings reused from an
        // invalidated drive are disjoint. Dirty children are never enumerated.
        for (index, from_cache) in [(Some(fresh), false), (cached, true)]
            .into_iter()
            .filter_map(|(index, from_cache)| index.map(|index| (index, from_cache)))
        {
            for (name, total) in index.children_of(&parent) {
                if visits >= MAX_VISITS || stop.load(Ordering::Relaxed) {
                    break 'walk;
                }
                visits += 1;
                let path = parent.join(name);
                if from_cache && affected_by_delta(&path, changed_parents, replaced) {
                    continue;
                }
                if total.bytes == 0 {
                    continue;
                }
                if depth < MAX_DEPTH {
                    pending.insert((total.bytes, path.clone(), depth));
                    if pending.len() > MAX_PENDING {
                        pending.pop_first();
                    }
                }
                if total.skipped != 0 {
                    continue;
                }
                let entry = directory(path, total, timestamp(total.modified));
                let priority = insight::priority(&entry, &total.facts);
                if priority > 0 {
                    ranked.insert((priority, total.bytes, entry.path), (total, depth));
                    if ranked.len() > MAX_RESULTS {
                        ranked.pop_first();
                    }
                }
            }
        }
    }
    for ((_, _, path), (total, depth)) in ranked.into_iter().rev() {
        if stop.load(Ordering::Relaxed) {
            return (Vec::new(), Vec::new());
        }
        let Some(modified) = current_directory(&path, depth) else {
            continue;
        };
        let (entry, facts) = row(path, total, Some(modified));
        if insight::priority(&entry, &facts) > 0 {
            let index = if fresh.get(&entry.path).is_some() {
                fresh
            } else {
                cached.unwrap_or(fresh)
            };
            if let Some(role) = crate::identity::detect(&entry, facts, index) {
                #[cfg(windows)]
                let role = products.refine(&entry, facts, index, role);
                roles.push((entry.path.clone(), role));
            }
            rows.push((entry, facts));
        }
    }
    (rows, roles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{Update, scan_indexed};
    use std::sync::Arc;

    #[test]
    fn nested_cache_is_reported_once_and_reused_without_rewalking() {
        let root = std::env::temp_dir().join(format!("scan-insights-{}", std::process::id()));
        let parent = root.join("workspace");
        let project = parent.join("sample");
        let cache = project.join("__pycache__");
        fs::create_dir_all(&cache).unwrap();
        let manifest = project.join("Cargo.toml");
        let file = cache.join("a.pyc");
        fs::write(&manifest, b"123").unwrap();
        fs::write(&file, b"1234567").unwrap();

        let scan = |snapshot: Option<Arc<Index>>| {
            let mut rows = vec![];
            let mut index = None;
            let mut visited = 0;
            let mut done = false;
            scan_indexed(&root, &AtomicBool::new(false), snapshot, |msg| match msg {
                Update::Progress(n, _) => visited = n,
                Update::Insights(entries) => {
                    assert!(rows.is_empty() && !done);
                    rows = entries;
                }
                Update::Indexed(value) => index = Some(value),
                Update::Done => done = true,
                _ => (),
            });
            assert!(done);
            (rows, index, visited)
        };
        let (rows, index, count) = scan(None);
        assert_eq!(count, 5);
        let (reused, _, count) = scan(index.clone());
        assert_eq!(count, 1);
        let modified = fs::symlink_metadata(&cache).unwrap().modified().unwrap();
        for list in [rows, reused] {
            let found: Vec<_> = list
                .iter()
                .filter(|(entry, _)| entry.path == cache)
                .collect();
            assert_eq!(found.len(), 1);
            let entry = &found[0].0;
            assert_eq!(
                (entry.size, entry.complete, entry.modified),
                (7, true, Some(modified))
            );
            assert_eq!(list[0].0.path, parent);
            assert_eq!(list[0].0.size, 10);
            assert_ne!(list[0].1, Facts::default());
        }
        fs::remove_file(file).unwrap();
        fs::remove_dir(&cache).unwrap();
        let (stale, _, _) = scan(index);
        assert!(stale.iter().all(|(entry, _)| entry.path != cache));
        fs::remove_file(manifest).unwrap();
        fs::remove_dir(project).unwrap();
        fs::remove_dir(parent).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
