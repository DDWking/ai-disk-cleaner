//! Select meaningful directory boundaries from the scan tree. Reading the
//! tree is local; only the bounded, filtered card below crosses the wire.
use super::{Advice, DIR_LIMIT, Entry, KeepList, Privacy, Value, eligible, json, sample, scan};
use crate::{
    ai::Scope,
    index::{Index, Total, timestamp},
    insight::{self, Facts},
    model::Kind,
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MIN_SIZE: u64 = 10 * 1024 * 1024;
const NORMAL_DEPTH: u8 = 3;
const COLLECTION_DEPTH: u8 = 6;
const MAX_CARD_VISITS: usize = 5_000;

// Only fixed environment hints are sent, never the path or an arbitrary ancestor name.
fn context(scope: &Scope, path: &Path) -> Option<&'static str> {
    path.parent()?
        .ancestors()
        .take_while(|p| p.starts_with(&scope.root))
        .take(4)
        .filter_map(Path::file_name)
        .find_map(|part| match part.to_str()?.to_ascii_lowercase().as_str() {
            "steam" | "steamapps" | "steamlibrary" => Some("Steam"),
            "wegame" | "wegameapps" => Some("WeGame"),
            "epic games" => Some("Epic Games"),
            "riot games" => Some("Riot Games"),
            "xboxgames" => Some("Xbox"),
            "games" | "游戏" => Some("games"),
            "ollama" | ".ollama" => Some("Ollama"),
            "huggingface" => Some("Hugging Face"),
            "unity" | "unityhub" | "unityprojects" => Some("Unity"),
            "adobe" => Some("Adobe"),
            "visual studio" | "microsoft visual studio" => Some("Visual Studio"),
            "projects" | "项目" | "代码" => Some("projects"),
            "downloads" | "下载" => Some("downloads"),
            "program files" | "program files (x86)" | "applications" | "apps" | "软件" => {
                Some("applications")
            }
            _ => None,
        })
}

fn collection(name: &str) -> bool {
    matches!(
        name,
        "applications"
            | "apps"
            | "programs"
            | "tools"
            | "projects"
            | "downloads"
            | "games"
            | "软件"
            | "工具"
            | "项目"
            | "下载"
            | "游戏"
            | "steamlibrary"
            | "steamapps"
            | "common"
            | "epic games"
            | "wegameapps"
            | "xboxgames"
            | "appdata"
            | "local"
            | "locallow"
            | "roaming"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "users"
    )
}

fn private(name: &str) -> bool {
    matches!(
        name,
        "saves"
            | "save"
            | "saved"
            | "saved games"
            | "userdata"
            | "user data"
            | "profiles"
            | "backup"
            | "backups"
            | "db_storage"
            | "sessions"
            | "credentials"
            | "存档"
            | "备份"
            | ".ssh"
            | ".gnupg"
            | ".git"
            | "xwechat_files"
            | "telegram desktop"
    )
}

fn component(name: &str) -> bool {
    matches!(
        name,
        "bin"
            | "lib"
            | "libs"
            | "bin64"
            | "x64"
            | "x86"
            | "win64"
            | "win32"
            | "binaries"
            | "runtime"
            | "runtimes"
            | "plugins"
            | "plug-ins"
            | "resources"
            | "locales"
            | "package"
            | "packages"
            | "node_modules"
            | ".venv"
            | "obj"
            | "redist"
            | "engine"
    ) || name.ends_with("_data")
}

fn permitted(scope: &Scope, path: &Path) -> bool {
    path.strip_prefix(&scope.root).is_ok_and(|rest| {
        !rest.as_os_str().is_empty()
            && rest
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
    }) && !scope.excluded.iter().any(|excluded| {
        let mut parts = path.components();
        excluded.components().all(|c| {
            parts.next().is_some_and(|p| {
                p.as_os_str().eq_ignore_ascii_case(c.as_os_str())
                    || p.as_os_str().to_string_lossy().to_lowercase()
                        == c.as_os_str().to_string_lossy().to_lowercase()
            })
        })
    }) && !path
        .ancestors()
        .filter_map(Path::file_name)
        .any(|p| private(&p.to_string_lossy().to_ascii_lowercase()))
}

fn directory(path: PathBuf, total: Total) -> Entry {
    let mut row = Entry {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path,
        is_dir: true,
        size: total.bytes,
        complete: total.skipped == 0,
        modified: timestamp(total.modified),
        kind: Kind::Other,
        advice: Advice::Review,
    };
    (row.kind, row.advice, _) = insight::classify(&row, &total.facts);
    row
}

struct Walk<'a> {
    scope: &'a Scope,
    keep: &'a KeepList,
    stop: &'a AtomicBool,
    index: &'a Index,
    found: Vec<Entry>,
}

impl Walk<'_> {
    fn visit(&mut self, parent: &Path, depth: u8, inside_app: bool, extended: bool) {
        let index = self.index;
        for (name, total) in index.children_of(parent) {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            if total.bytes < MIN_SIZE {
                continue;
            }
            let path = parent.join(name);
            if !permitted(self.scope, &path) || self.keep.covering(&path).is_some() {
                continue;
            }
            let item = directory(path, total);
            let name = item.name.to_ascii_lowercase();
            let group = collection(&name);
            let internal = inside_app && component(&name);
            let identity = !internal && total.facts.identity();
            let standalone = item.advice == Advice::Clean
                || matches!(
                    name.as_str(),
                    "cache"
                        | "caches"
                        | "code cache"
                        | "gpucache"
                        | "logs"
                        | "log"
                        | "temp"
                        | "tmp"
                        | "缓存"
                );
            let boundary = group || standalone || identity;
            // Past three levels only explicit collections or independent
            // applications and caches can lead to another candidate.
            if depth > NORMAL_DEPTH && !extended && !boundary && !inside_app {
                continue;
            }
            let app_part = inside_app && !boundary;
            if depth < COLLECTION_DEPTH
                && !internal
                && (group || super::model::analyze(&item).1 != Advice::Protected)
            {
                // A parent may be protected by one child or incomplete due to
                // a skipped sibling. Other complete branches remain independent.
                self.visit(
                    &item.path,
                    depth + 1,
                    app_part || (identity && !group),
                    group,
                );
            }
            if !app_part
                && eligible(&item, self.keep)
                && !crate::identity::primary(&item, total.facts, index)
                    .is_some_and(|r| r.specific())
            {
                self.found.push(item);
            }
        }
    }
}

pub(in crate::ai) fn candidates(
    scope: &Scope,
    items: &[Entry],
    keep: &KeepList,
    stop: &AtomicBool,
) -> Vec<Entry> {
    if stop.load(Ordering::Relaxed) || !scope.root.is_absolute() {
        return Vec::new();
    }
    let index = scope
        .index
        .as_deref()
        .filter(|index| scope.root.starts_with(index.root()));
    let mut found = Vec::new();
    if !scope.filtered
        && let Some(index) = index
    {
        let mut walk = Walk {
            scope,
            keep,
            stop,
            index,
            found,
        };
        walk.visit(&scope.root, 1, false, false);
        found = walk.found;
    }
    // An explicit search/filter never broadens to an unrelated branch. When
    // there is no index, retain the existing direct-item sampling path.
    // Give small, unresolved folders on the current level a bounded opportunity.
    // Keep the normal threshold throughout the recursive drive walk.
    let mut small = Vec::new();
    for item in items {
        if stop.load(Ordering::Relaxed) {
            return Vec::new();
        }
        if !permitted(scope, &item.path) || !eligible(item, keep) {
            continue;
        }
        if let Some(index) = index
            && let Some(total) = index.get(&item.path)
        {
            if total.skipped != 0 || insight::classify(item, &total.facts).1 == Advice::Protected {
                continue;
            }
            if !scope.filtered
                && (total.bytes >= MIN_SIZE
                    || total.bytes == 0
                    || item.path.parent() != Some(scope.root.as_path()))
            {
                continue;
            }
            let role = crate::identity::primary(item, total.facts, index);
            if role.as_ref().is_some_and(|r| r.specific()) {
                continue;
            }
            if !scope.filtered {
                if role.is_none() && insight::classify(item, &total.facts).0 == Kind::Other {
                    small.push(item);
                }
                continue;
            }
        }
        found.push(item.clone());
    }
    if stop.load(Ordering::Relaxed) {
        return Vec::new();
    }
    small.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    found.extend(small.into_iter().take(24).cloned());
    found.sort_unstable_by(|a, b| a.path.cmp(&b.path).then_with(|| b.size.cmp(&a.size)));
    found.dedup_by(|a, b| a.path == b.path);
    found.sort_by_key(|item| Reverse(item.size));
    found
}

// Additional IDs are reserved for unseen, independent children. Do not
// broaden a filter or turn internal application directories into targets.
pub(in crate::ai) fn unexplored(
    scope: &Scope,
    item: &Entry,
    seen: &HashSet<&Path>,
    keep: &KeepList,
    stop: &AtomicBool,
) -> Vec<Entry> {
    let Some(index) = scope.index.as_deref() else {
        return Vec::new();
    };
    let Ok(relative) = item.path.strip_prefix(&scope.root) else {
        return Vec::new();
    };
    if scope.filtered
        || !(usize::from(NORMAL_DEPTH)..usize::from(COLLECTION_DEPTH))
            .contains(&relative.components().count())
        || !permitted(scope, &item.path)
        || !eligible(item, keep)
        || index.get(&item.path).is_none_or(|t| {
            t.skipped != 0 || (t.facts.identity() && !collection(&item.name.to_ascii_lowercase()))
        })
    {
        return Vec::new();
    }
    let mut best = BTreeMap::new();
    for (name, total) in index.children_of(&item.path).take(MAX_CARD_VISITS) {
        if stop.load(Ordering::Relaxed) {
            return Vec::new();
        }
        if total.bytes < MIN_SIZE
            || total.skipped != 0
            || component(&name.to_string_lossy().to_ascii_lowercase())
        {
            continue;
        }
        let path = item.path.join(name);
        if seen.contains(path.as_path()) || !permitted(scope, &path) {
            continue;
        }
        let entry = directory(path, total);
        if eligible(&entry, keep) {
            best.insert((Reverse(entry.size), entry.name.clone()), entry);
            if best.len() > 2 {
                best.pop_last();
            }
        }
    }
    best.into_values().collect()
}

// Never trust an old snapshot to establish that a path still names a real
// directory. Check from the root down without enumerating the files again.
fn live_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !scan::is_link(&meta))
}

fn summary(name: Option<String>, facts: Facts) -> Value {
    let mix: BTreeMap<_, _> = ["media", "docs", "installers"]
        .into_iter()
        .zip(facts.file_mix())
        .filter(|(_, count)| *count > 0)
        .collect();
    let mut card = json!({});
    if let Some(name) = name {
        card["name"] = name.into();
    }
    if !mix.is_empty() {
        card["mix"] = json!(mix);
    }
    let markers: Vec<_> = facts.markers().collect();
    if !markers.is_empty() {
        card["markers"] = json!(markers);
    }
    card
}

struct Card<'a> {
    scope: &'a Scope,
    index: &'a Index,
    keep: &'a KeepList,
    privacy: &'a Privacy,
    stop: &'a AtomicBool,
    remaining: usize,
}

fn tags(facts: Facts) -> impl Iterator<Item = &'static str> {
    facts.markers().chain(
        ["media", "docs", "installers"]
            .into_iter()
            .zip(facts.file_mix())
            .filter_map(|(tag, n)| (n > 0).then_some(tag)),
    )
}

impl Card<'_> {
    fn top(&mut self, parent: &Path, limit: usize) -> Vec<(String, PathBuf, Facts)> {
        let mut top = BTreeMap::new();
        for (name, total) in self.index.children_of(parent).take(self.remaining) {
            self.remaining -= 1;
            if self.stop.load(Ordering::Relaxed) {
                return Vec::new();
            }
            if total.skipped != 0 || total.bytes == 0 {
                continue;
            }
            let path = parent.join(name);
            if !permitted(self.scope, &path) || self.keep.covers(&path) {
                continue;
            }
            let Some(safe) = self.privacy.name(&path) else {
                continue;
            };
            if directory(path.clone(), total).advice == Advice::Protected {
                continue;
            }
            top.insert((Reverse(total.bytes), path), (safe, total.facts));
            if top.len() > limit {
                top.pop_last();
            }
        }
        top.into_iter()
            .filter_map(|((_, path), (name, facts))| live_dir(&path).then_some((name, path, facts)))
            .collect()
    }
}

pub(in crate::ai) fn indexed_sample(
    scope: &Scope,
    item: &Entry,
    keep: &KeepList,
    privacy: &Privacy,
    stop: &AtomicBool,
    deep: bool,
) -> Option<Value> {
    if stop.load(Ordering::Relaxed) || !permitted(scope, &item.path) || !eligible(item, keep) {
        return None;
    }
    let Some((index, total)) = scope
        .index
        .as_deref()
        .and_then(|i| Some((i, i.get(&item.path)?)))
    else {
        return if deep {
            None
        } else {
            super::sample_scoped(item, keep, privacy, stop, |child| permitted(scope, child))
        };
    };
    if total.skipped != 0
        || insight::classify(item, &total.facts).1 == Advice::Protected
        || !item
            .path
            .ancestors()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .all(live_dir)
    {
        return None;
    }
    let mut card = Card {
        scope,
        index,
        keep,
        privacy,
        stop,
        remaining: MAX_CARD_VISITS,
    };
    let mut answer = summary(privacy.name(&item.path), total.facts);
    let top = card.top(&item.path, DIR_LIMIT);
    if !top.is_empty() {
        answer["dirs"] = json!(top.iter().map(|(name, _, _)| name).collect::<Vec<_>>());
    }
    let mut below = BTreeSet::new();
    let mut branches = Vec::new();
    for (name, path, facts) in top {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        // Keep file counts scoped to their own level. The first pass needs
        // only a compact set of signals, not another list of names per level.
        let mut signals = BTreeSet::new();
        let children = card.top(&path, 3);
        for (_, child, child_facts) in &children {
            signals.extend(tags(*child_facts));
            if child_facts.markers().next().is_none() && child_facts.file_mix() == [0; 3] {
                for (_, _, inner) in card.top(child, 1) {
                    signals.extend(tags(inner));
                }
            }
        }
        below.extend(tags(facts));
        below.extend(signals.iter().copied());
        if deep {
            let mut branch = summary(Some(name), facts);
            if !signals.is_empty() {
                branch["below"] = json!(signals);
            }
            if !children.is_empty() {
                branch["dirs"] =
                    json!(children.iter().map(|(name, _, _)| name).collect::<Vec<_>>());
            }
            if branch.as_object()?.len() > 1 {
                branches.push(branch);
            }
        }
    }
    if !below.is_empty() {
        answer["below"] = json!(below);
    }
    if deep {
        if branches.is_empty() {
            // A leaf may have no indexed breakdown of extensions. Add only
            // approved types, never arbitrary file names or raw paths.
            let extra = sample(item, keep, privacy, stop)?;
            if extra["types"].as_object()?.is_empty() {
                return None;
            }
            answer["types"] = extra["types"].clone();
        } else {
            answer["branches"] = Value::Array(branches);
        }
    }
    if !answer.as_object()?.is_empty()
        && let Some(hint) = context(scope, &item.path)
    {
        answer["context"] = hint.into();
    }
    (!stop.load(Ordering::Relaxed) && !answer.as_object()?.is_empty()).then_some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn put(index: &mut Index, parent: usize, name: &str, bytes: u64, files: &[&str]) -> usize {
        let id = index.insert(parent, name.into()).unwrap();
        let mut total = Total {
            bytes,
            ..Total::default()
        };
        for file in files {
            total.facts.observe(file.as_ref(), false, None);
        }
        index.set(id, total);
        id
    }

    #[test]
    fn only_small_unresolved_directories_in_the_current_listing_can_supplement_a_drive_scan() {
        let root = std::env::temp_dir().join("small-fixture");
        let mut index = Index::new(&root);
        let mut rows = Vec::new();
        for n in 1..=30 {
            let name = format!("Unknown-{n}");
            put(&mut index, 0, &name, n * 1024, &[]);
            let path = root.join(name);
            rows.push(directory(path.clone(), index.get(&path).unwrap()));
        }
        let parent = put(&mut index, 0, "QClaw", MIN_SIZE - 1, &[]);
        put(&mut index, parent, "v1.2.3", MIN_SIZE - 1, &["QClaw.exe"]);
        put(&mut index, parent, "Nested", MIN_SIZE - 2, &[]);
        for path in [root.join("QClaw"), root.join("QClaw/Nested")] {
            rows.push(directory(path.clone(), index.get(&path).unwrap()));
        }
        let scope = Scope {
            excluded: vec![root.join("Unknown-30")],
            root,
            index: Some(Arc::new(index)),
            filtered: false,
        };
        let result = candidates(&scope, &rows, &KeepList::default(), &AtomicBool::new(false));
        assert_eq!(result.len(), 24);
        assert_eq!(result[0].name, "Unknown-29");
        assert_eq!(result.last().unwrap().name, "Unknown-6");
    }

    #[test]
    fn scope_respects_depth_app_boundaries_exclusions_and_explicit_filters() {
        let root = std::env::temp_dir().join("indexed-scope-fixture");
        let mut index = Index::new(&root);
        for n in 0..130 {
            put(&mut index, 0, &format!("Archive-{n}"), MIN_SIZE, &[]);
        }
        let mut parent = 0;
        for name in ["one", "two", "three", "four"] {
            parent = put(&mut index, parent, name, MIN_SIZE, &[]);
        }
        let mut parent = 0;
        for name in [
            "Apps",
            "Games",
            "SteamLibrary",
            "steamapps",
            "common",
            "Example",
        ] {
            parent = put(&mut index, parent, name, MIN_SIZE, &[]);
        }
        put(&mut index, parent, "level-seven", MIN_SIZE, &["demo.exe"]);
        let app = put(&mut index, 0, "Editor", MIN_SIZE * 3, &["demo.exe"]);
        put(&mut index, app, "bin", MIN_SIZE, &["plugin.exe"]);
        put(&mut index, app, "assets", MIN_SIZE, &[]);
        put(&mut index, app, "cache", MIN_SIZE, &[]);
        put(&mut index, 0, "tiny", MIN_SIZE - 1, &[]);
        put(&mut index, 0, "manual", MIN_SIZE, &[]);
        put(&mut index, 0, "credentials", MIN_SIZE, &[]);
        let mut scope = Scope {
            excluded: vec![root.join("MANUAL")],
            root,
            index: Some(Arc::new(index)),
            filtered: false,
        };
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let items = candidates(&scope, &[], &keep, &stop);
        assert_eq!(
            items
                .iter()
                .filter(|item| item.name.starts_with("Archive-"))
                .count(),
            130
        );
        for name in ["three", "Example", "Editor", "cache"] {
            assert!(items.iter().any(|e| e.name == name), "{name}");
        }
        for name in [
            "four",
            "level-seven",
            "bin",
            "assets",
            "tiny",
            "manual",
            "credentials",
        ] {
            assert!(!items.iter().any(|e| e.name == name), "{name}");
        }
        scope.filtered = true;
        let matched = candidates(&scope, &items[..1], &keep, &stop);
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].path, items[0].path);
        stop.store(true, Ordering::Relaxed);
        assert!(candidates(&scope, &items, &keep, &stop).is_empty());
    }

    #[test]
    fn deep_card_adds_indexed_evidence_without_exporting_file_names_or_hidden_branches() {
        let root = std::env::temp_dir().join(format!("indexed-card-{}", std::process::id()));
        let item = root.join("Studio");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&item).unwrap();
        let mut index = Index::new(&root);
        let main = put(&mut index, 0, "Studio", MIN_SIZE * 8, &["private.pdf"]);
        let names = ["Editor", "backup", "hidden", "token-secret", "Small"];
        for (n, name) in names.iter().enumerate() {
            fs::create_dir(item.join(name)).unwrap();
            put(
                &mut index,
                main,
                name,
                MIN_SIZE * (5 - n as u64),
                &["hidden.exe", "private.jpg"],
            );
        }
        let entry = directory(item.clone(), index.get(&item).unwrap());
        let scope = Scope {
            root: root.clone(),
            index: Some(Arc::new(index)),
            filtered: false,
            excluded: vec![item.join("hidden")],
        };
        let privacy = Privacy(Vec::new());
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let card = |deep| indexed_sample(&scope, &entry, &keep, &privacy, &stop, deep);
        let basic = card(false).unwrap();
        let extra = card(true).unwrap();
        for name in names {
            fs::remove_dir(item.join(name)).unwrap();
        }
        fs::remove_dir(&item).unwrap();
        fs::remove_dir(root).unwrap();
        assert_eq!(basic["dirs"], json!(["Editor", "Small"]));
        assert_eq!(basic["mix"], json!({"docs": 1}));
        assert_eq!(extra["branches"][0]["mix"], json!({"media": 1}));
        assert_eq!(extra["branches"][0]["markers"], json!(["app"]));
        for term in [
            "private",
            "hidden",
            "backup",
            "token",
            "indexed-card",
            "exe",
            "jpg",
            "pdf",
        ] {
            assert!(!format!("{basic}{extra}").contains(term), "{term}");
        }
        assert!(card(false).is_none());
    }
}
