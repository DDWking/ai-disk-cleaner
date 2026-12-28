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
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

// Bound live metadata checks and UI rows, not index depth or sibling count.
// Covered rows only compete for spare slots after independent branches.
const MAX_ACTIONS: usize = 8192;
const MAX_CONTEXT: usize = 256;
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

fn row(path: PathBuf, total: Total, modified: Option<SystemTime>, index: Option<&Index>) -> Row {
    let mut entry = directory(path, total, modified);
    let mut facts = total.facts;
    // Generic internal folders (target/assets/music/...) only lose their
    // standalone Suggested tier when a project marker proves a host
    // project above them. The marker decision is folded into the stored
    // facts so page-level reclassification sees the same answer.
    if (insight::build_like(&entry.name) || insight::internal_like(&entry.name))
        && project_ancestor(index, &entry.path)
    {
        facts.mark_project_child();
    }
    (entry.kind, entry.advice, _) = insight::classify(&entry, &facts);
    (entry, facts)
}

/// Whether a strict ancestor is a project root. The in-memory index is
/// authoritative when it covers the whole ancestor chain up to its root;
/// only a subtree scan rooted below the project needs the bounded live
/// marker probe (names/suffixes only, never file contents).
fn project_ancestor(index: Option<&Index>, path: &Path) -> bool {
    let mut covered_to_volume = false;
    if let Some(index) = index {
        for ancestor in path.ancestors().skip(1) {
            match index.get(ancestor) {
                Some(total) if total.facts.project_marker() => return true,
                Some(_) => {
                    if ancestor.parent().is_none() {
                        covered_to_volume = true;
                    }
                }
                None => break,
            }
        }
    }
    if covered_to_volume {
        return false;
    }
    path.ancestors().skip(1).take(8).any(live_project_marker)
}

fn live_project_marker(dir: &Path) -> bool {
    const MARKERS: [&str; 9] = [
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "CMakeLists.txt",
        "project.godot",
    ];
    if MARKERS
        .iter()
        .any(|name| fs::symlink_metadata(dir.join(name)).is_ok())
        || fs::symlink_metadata(dir.join(".git")).is_ok()
    {
        return true;
    }
    let Ok(items) = fs::read_dir(dir) else {
        return false;
    };
    for item in items.take(64).flatten() {
        let name = item.file_name().to_string_lossy().to_ascii_lowercase();
        if name.ends_with(".sln")
            || name.ends_with(".csproj")
            || name.ends_with(".vcxproj")
            || name.ends_with(".uproject")
        {
            return true;
        }
    }
    false
}

// Keep sizable environments discoverable in search and the development facet
// even when the cleanup policy locks them. Never rank them as cleanup actions.
fn finding_priority(entry: &Entry, facts: &Facts, kind: Kind, advice: Advice) -> u8 {
    if entry.size >= 8 * 1024 * 1024 && crate::model::python_env_name(entry.name.as_ref()) {
        return 1;
    }
    insight::classified_priority(entry, facts, kind, advice)
}

pub(super) fn current_directory(path: &Path, depth: usize) -> Option<SystemTime> {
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

fn coverage(advice: Advice) -> u8 {
    match advice {
        Advice::Clean => 1,
        Advice::Suggested => 2,
        _ => 0,
    }
}

// Browsing a child reuses the same immutable index. Cache only the discovery
// rank: winners must still be checked live, classified again and filtered.
fn rank(index: &Index, id: usize, path: &Path, total: Total) -> u8 {
    if total.skipped != 0 {
        return 0;
    }
    let hints = index.finding_hints.get_or_init(|| {
        (0..=index.directories())
            .map(|_| Default::default())
            .collect()
    });
    let hint = hints.get(id);
    if let Some(value) = hint.map(|h| h.load(Ordering::Relaxed)).filter(|v| *v != 0) {
        return value - 1;
    }
    let (entry, facts) = row(
        path.to_owned(),
        total,
        timestamp(total.modified),
        Some(index),
    );
    let action = coverage(entry.advice);
    let value = if action == 0 && finding_priority(&entry, &facts, entry.kind, entry.advice) > 0 {
        3
    } else {
        action
    };
    // Age-based recommendations may change while a snapshot stays resident.
    if total.bytes < 500 * 1024 * 1024
        && let Some(hint) = hint
    {
        hint.store(value + 1, Ordering::Relaxed);
    }
    value
}

fn descend(path: &Path, total: Total) -> bool {
    total.bytes > 0
        && !total.facts.application(path)
        && !path.file_name().is_some_and(|name| {
            crate::model::python_env_name(name) || name.eq_ignore_ascii_case("node_modules")
        })
}

/// Direct projection for an already-indexed folder: one fact row per
/// direct folder from the shared index (or from the fresh measurement of
/// a direct folder the index did not cover), plus the deep findings from
/// the same scan snapshot that fall under `scope`. Unlike `collect`, this
/// never traverses the subtree below the direct folders and never probes
/// winners on disk — a row whose folder vanished since the scan simply
/// fails its own direct listing when entered, and preflight rechecks
/// every action regardless of these rows.
pub(super) fn projected(
    scope: &Path,
    folders: &[Folder],
    index: &Index,
    fresh: &Index,
    findings: &[Row],
    stop: &AtomicBool,
) -> (Vec<Row>, Vec<(PathBuf, crate::identity::Role)>) {
    let mut rows = Vec::with_capacity(folders.len());
    let mut roles = Vec::new();
    for (_, folder, modified) in folders {
        if stop.load(Ordering::Relaxed) {
            return (Vec::new(), Vec::new());
        }
        let Some((total, source)) = fresh
            .get(folder)
            .map(|t| (t, fresh))
            .or_else(|| index.get(folder).map(|t| (t, index)))
        else {
            continue;
        };
        let direct = row(folder.clone(), total, *modified, Some(source));
        if let Some(role) = crate::identity::detect(&direct.0, direct.1, source) {
            roles.push((direct.0.path.clone(), role));
        }
        rows.push(direct);
    }
    for (entry, facts) in findings {
        if stop.load(Ordering::Relaxed) {
            return (Vec::new(), Vec::new());
        }
        if entry.path != scope && entry.path.starts_with(scope) {
            rows.push((entry.clone(), *facts));
        }
    }
    (rows, roles)
}

pub(super) fn collect(
    folders: Vec<Folder>,
    fresh: &Index,
    cached: Option<&Index>,
    changed_parents: &[PathBuf],
    replaced: &[PathBuf],
    drive: bool,
    stop: &AtomicBool,
) -> (Vec<Row>, Vec<(PathBuf, crate::identity::Role)>) {
    #[cfg(windows)]
    let mut products = crate::identity::product::Resolver::new(stop);
    #[cfg(windows)]
    let mut probes = Vec::new();
    let mut roles = Vec::new();
    let mut rows = Vec::with_capacity(folders.len());
    let mut pending = Vec::new();
    let mut probes_for_files = super::suggestions::FileProbes::default();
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
        let direct = row(path, total, modified, Some(index));
        if descend(&direct.0.path, total) {
            pending.push((
                direct.0.path.clone(),
                1,
                index,
                index.id(&direct.0.path).unwrap(),
                total,
                coverage(direct.0.advice),
            ));
        }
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

    let mut actions = BTreeMap::new();
    let mut context = BTreeMap::new();
    while let Some((parent, depth, source, id, aggregate, covered)) = pending.pop() {
        if stop.load(Ordering::Relaxed) {
            return (vec![], vec![]);
        }
        let mut direct_bytes = aggregate.bytes;
        // An invalidated branch may have newly measured children alongside
        // clean siblings still owned by the old index. Only join at that seam.
        let old = cached.filter(|_| std::ptr::eq(source, fresh));
        let sources = [
            (source, Some(id)),
            (old.unwrap_or(source), old.and_then(|idx| idx.id(&parent))),
        ];
        for (index, parent_id) in sources {
            let Some(parent_id) = parent_id else { continue };
            for (child, name, total) in index.children_by_id(parent_id) {
                if stop.load(Ordering::Relaxed) {
                    return (vec![], vec![]);
                }
                if total.bytes == 0 {
                    continue;
                }
                let path = parent.join(name);
                if !std::ptr::eq(index, fresh)
                    && (affected_by_delta(&path, changed_parents, replaced)
                        || (old.is_some() && fresh.get(&path).is_some()))
                {
                    continue;
                }
                direct_bytes = direct_bytes.saturating_sub(total.bytes);
                if total.facts.application(&path) {
                    continue;
                }
                let priority = rank(index, child, &path, total);
                let action = if priority == 3 { 0 } else { priority };
                if descend(&path, total) {
                    pending.push((
                        path.clone(),
                        depth + 1,
                        index,
                        child,
                        total,
                        covered | action,
                    ));
                }
                if action != 0 {
                    actions.insert(
                        (covered & action == 0, total.bytes, path),
                        (total, depth + 1, index),
                    );
                    if actions.len() > MAX_ACTIONS {
                        actions.pop_first();
                    }
                } else if priority == 3 {
                    context.insert((false, total.bytes, path), (total, depth + 1, index));
                    if context.len() > MAX_CONTEXT {
                        context.pop_first();
                    }
                }
            }
        }
        if drive && covered == 0 {
            probes_for_files.consider(parent, depth, aggregate, direct_bytes);
        }
    }
    // Adjacent paths share a verified prefix. Forget it as soon as we leave
    // the branch; never carry live metadata across pages or scans.
    let mut winners: Vec<_> = actions.into_iter().chain(context).collect();
    winners.sort_unstable_by(|a, b| a.0.2.cmp(&b.0.2));
    let mut previous = PathBuf::new();
    for ((_, _, path), (total, depth, index)) in winners {
        if stop.load(Ordering::Relaxed) {
            return (Vec::new(), Vec::new());
        }
        let depth = path
            .ancestors()
            .take(depth)
            .take_while(|p| !previous.starts_with(p))
            .count();
        let Some(modified) = current_directory(&path, depth.max(1)) else {
            continue;
        };
        previous.clone_from(&path);
        let (entry, facts) = row(path, total, Some(modified), Some(index));
        if entry.advice == Advice::Suggested
            || finding_priority(&entry, &facts, entry.kind, entry.advice) > 0
        {
            if let Some(role) = crate::identity::detect(&entry, facts, index) {
                #[cfg(windows)]
                let role = products.refine(&entry, facts, index, role);
                roles.push((entry.path.clone(), role));
            }
            rows.push((entry, facts));
        }
    }
    if drive {
        rows.extend(probes_for_files.collect(stop));
    }
    (rows, roles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{Update, scan_indexed};
    use std::sync::Arc;

    #[test]
    #[ignore = "Opt-in metadata only: replay a compatible local C snapshot without file probes"]
    fn snapshot_aggregate_metrics() {
        use crate::page::{Filter, Page, TableRow};
        let root = Path::new("C:/");
        let Some((index, _)) = Index::load(root, true) else {
            panic!("No compatible snapshot");
        };
        let mut page = Page::new(root.into());
        let mut direct = vec![];
        let mut rows = vec![];
        let mut pending = vec![(root.to_owned(), 0)];
        while let Some((parent, id)) = pending.pop() {
            for (child, name, total) in index.children_by_id(id) {
                let path = parent.join(name);
                if id != 0 && total.facts.application(&path) {
                    continue;
                }
                if descend(&path, total) {
                    pending.push((path.clone(), child));
                }
                if id == 0 || rank(&index, child, &path, total) != 0 {
                    let pair = row(path, total, timestamp(total.modified), Some(&index));
                    if id == 0 {
                        direct.push(pair.0.clone());
                    }
                    rows.push(pair);
                }
            }
        }
        page.apply(Update::Listed(direct));
        page.apply(Update::Insights(rows));
        page.apply(Update::Done);
        page.filter = Filter::Advice(Advice::Suggested);
        page.rebuild();
        let collapsed = page.row_count();
        let mut small = 0;
        let mut tiny = 0;
        let mut bytes = 0;
        for n in (0..collapsed).rev() {
            match page.row_at(n).unwrap() {
                TableRow::Group(id) => {
                    bytes += page.result_group(id).unwrap().bytes;
                    assert!(page.toggle_group(n));
                }
                TableRow::Entry(i) => {
                    bytes += page.entries[i].size;
                    small += usize::from(page.entries[i].size < 1 << 20);
                    tiny += usize::from(page.entries[i].size == 72);
                }
                _ => unreachable!(),
            }
        }
        println!(
            "snapshot directories={} candidates={} collapsed={collapsed} expanded={} groups={} small={small} tiny={tiny} bytes={bytes}",
            index.directories(),
            page.visible.len(),
            page.row_count(),
            page.group_count()
        );
        assert_eq!(page.row_count(), page.visible.len() + page.group_count());
        assert_eq!(page.totals[&page.filter], bytes);
    }

    #[test]
    fn deep_wide_cache_matches_subpage_without_counting_nested_bytes_twice() {
        use crate::page::{Filter, Page};
        let root = std::env::temp_dir().join(format!("scan-wide-{}", std::process::id()));
        let base = root.join("workspace/a/b/c/d/e");
        let count = 270;
        fs::create_dir_all(&base).unwrap();
        for n in 0..count {
            let leaf = base.join(n.to_string()).join("GPUCache/Code Cache");
            fs::create_dir_all(&leaf).unwrap();
            fs::write(leaf.join("data"), b"123").unwrap();
        }
        let mut cache = None;
        for path in [&root, &base] {
            let mut page = Page::new(path.clone());
            let reused = cache.is_some();
            let mut visited = 0;
            scan_indexed(
                path,
                &AtomicBool::new(false),
                cache.take(),
                |msg| match msg {
                    Update::Indexed(value) => cache = Some(value),
                    Update::Progress(n, _) => visited = n,
                    _ => page.apply(msg),
                },
            );
            if reused {
                assert_eq!(visited, count as u64);
            }
            page.mark_ai_analyzed();
            page.filter = Filter::Advice(Advice::Clean);
            page.rebuild();
            // Flattened: both the drive page and the deep page list the
            // 270 outermost GPUCache objects directly (owned by their
            // nearest Clean ancestor, never double-counted); totals stay
            // exact at both levels and the leaves are found via search.
            assert_eq!(page.visible.len(), count);
            assert!(page.visible.iter().all(|&i| !page.browse_only(i)));
            if !reused {
                assert!(
                    page.visible
                        .iter()
                        .all(|&i| page.relative_parent(i).is_some())
                );
            }
            assert_eq!(page.totals[&page.filter], 3 * count as u64);
            assert_eq!(page.totals[&Filter::All], 3 * count as u64);
            page.query = "Code Cache".into();
            page.rebuild();
            assert_eq!(page.visible.len(), count);
        }
        for n in 0..count {
            let dir = base.join(n.to_string());
            let cache = dir.join("GPUCache");
            let leaf = cache.join("Code Cache");
            fs::remove_file(leaf.join("data")).unwrap();
            for path in [leaf, cache, dir] {
                fs::remove_dir(path).unwrap();
            }
        }
        for dir in base.ancestors().take(7) {
            fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn project_internal_build_dirs_are_marked_and_capped() {
        let root = std::env::temp_dir().join(format!("scan-project-child-{}", std::process::id()));
        let proj = root.join("proj");
        let target = proj.join("target");
        let debug = target.join("debug");
        let dist = proj.join("dist");
        let assets = proj.join("assets");
        for dir in [&debug, &dist, &assets] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(proj.join("Cargo.toml"), b"[package]").unwrap();
        fs::write(debug.join("app.exe"), b"x").unwrap();
        fs::write(debug.join("lib.dll"), b"x").unwrap();
        fs::write(dist.join("app.js"), b"x").unwrap();
        fs::write(assets.join("a.jpg"), b"x").unwrap();
        fs::write(assets.join("b.jpg"), b"x").unwrap();
        let collect_rows = |path: &Path, cached| {
            let mut rows = vec![];
            scan_indexed(path, &AtomicBool::new(false), cached, |msg| {
                if let Update::Insights(entries) = msg {
                    rows = entries;
                }
            });
            rows
        };
        let pick = |rows: &Vec<(Entry, Facts)>, wanted: &Path| {
            rows.iter()
                .find(|(entry, _)| entry.path == wanted)
                .map(|(entry, facts)| (entry.advice, facts.project_child()))
        };
        // From the parent scope the capped build dirs must not surface
        // as standalone findings at all.
        let root_rows = collect_rows(&root, None);
        let surfaced: Vec<_> = root_rows
            .iter()
            .map(|(entry, _)| entry.path.clone())
            .filter(|path| [target.clone(), dist.clone(), assets.clone()].contains(path))
            .collect();
        assert!(surfaced.is_empty(), "{surfaced:?}");
        // Opening the project itself lists them as direct rows, marked.
        let rows = collect_rows(&proj, None);
        let main = (
            pick(&rows, &target),
            pick(&rows, &dist),
            pick(&rows, &assets),
        );
        // Rooted below the project: index lookup misses, live probe finds it.
        let inner = collect_rows(&target, None);
        let nested = pick(&inner, &debug);
        fs::remove_dir_all(&root).ok();
        // Binary-filled target: Review (preflight alignment), project-marked.
        assert_eq!(main.0, Some((Advice::Review, true)));
        // Pure build output inside the project: capped from Suggested.
        assert_eq!(main.1, Some((Advice::Review, true)));
        // Media-dominant assets inside the project: capped the same way.
        assert_eq!(main.2, Some((Advice::Review, true)));
        // debug holds the binaries directly, so the older application-root
        // rule already locks it as Protected; the live probe still marks it.
        assert_eq!(nested, Some((Advice::Protected, true)));
    }

    #[test]
    fn indexed_file_probe_uses_direct_bytes_and_respects_incomplete_and_protected_branches() {
        let root = std::env::temp_dir().join(format!("scan-probe-{}", std::process::id()));
        let parent = root.join("workspace");
        let nested = parent.join("nested");
        let archive = nested.join("old.zip");
        let protected = parent.join(".git/GPUCache");
        let incomplete = parent.join("Code Cache");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&protected).unwrap();
        fs::create_dir_all(&incomplete).unwrap();
        let bytes = 256 * 1024 * 1024;
        let f = fs::File::create(&archive).unwrap();
        f.set_len(bytes).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        drop(f);
        let mut index = Index::new(&root);
        let top = index.insert(0, "workspace".into()).unwrap();
        let middle = index.insert(top, "nested".into()).unwrap();
        let git = index.insert(top, ".git".into()).unwrap();
        let cache = index.insert(git, "GPUCache".into()).unwrap();
        let skipped = index.insert(top, "Code Cache".into()).unwrap();
        let mut facts = Facts::default();
        facts.observe("old.zip".as_ref(), false, Some(SystemTime::UNIX_EPOCH));
        index.set(
            top,
            Total {
                bytes: bytes + 2,
                skipped: 1,
                ..Default::default()
            },
        );
        index.set(
            middle,
            Total {
                bytes,
                facts,
                ..Default::default()
            },
        );
        for id in [git, cache, skipped] {
            index.set(
                id,
                Total {
                    bytes: 1,
                    skipped: u64::from(id == skipped),
                    ..Default::default()
                },
            );
        }
        let (rows, _) = collect(
            vec![(0, parent.clone(), None)],
            &index,
            None,
            &[],
            &[],
            true,
            &AtomicBool::new(false),
        );
        fs::remove_file(&archive).unwrap();
        for dir in [
            nested,
            protected,
            parent.join(".git"),
            incomplete,
            parent,
            root,
        ] {
            fs::remove_dir(dir).unwrap();
        }
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].0.complete);
        assert_eq!(rows[1].0.path, archive);
        assert_eq!(rows[1].0.advice, Advice::Suggested);
    }

    #[test]
    fn custom_install_assets_stay_locked_on_drive_and_when_opened_directly() {
        use crate::{page::Page, scan::Update};
        let root = std::env::temp_dir().join(format!("portable-guard-{}", std::process::id()));
        let app = root.join("Viewer");
        let assets = app.join("art");
        let themes = assets.join("themes");
        fs::create_dir_all(&themes).unwrap();
        let files = [
            app.join("Viewer.exe"),
            app.join("engine.dll"),
            themes.join("a.png"),
            themes.join("b.png"),
        ];
        for file in &files {
            fs::write(file, b"x").unwrap();
        }
        let scan = |path: &Path, cached| {
            let mut page = Page::new(path.to_owned());
            let mut index = None;
            scan_indexed(path, &AtomicBool::new(false), cached, |msg| match msg {
                Update::Indexed(idx) => index = Some(idx),
                _ => page.apply(msg),
            });
            (page, index)
        };
        let (outer, index) = scan(&root, None);
        let (from_cache, _) = scan(&assets, index);
        let (direct, _) = scan(&assets, None);
        for file in files {
            fs::remove_file(file).unwrap();
        }
        for dir in [themes, assets, app, root] {
            fs::remove_dir(dir).unwrap();
        }
        for page in [outer, from_cache, direct] {
            assert_eq!(page.entries.len(), 1);
            assert_eq!(page.entries[0].advice, Advice::Protected);
            assert_eq!(page.suggested_inside(0), 0);
        }
    }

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
