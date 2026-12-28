//! Select meaningful directory boundaries from the scan tree. Reading the
//! tree is local; only the bounded, filtered card below crosses the wire.
use super::{Advice, DIR_LIMIT, Entry, KeepList, Privacy, Value, eligible, json, sample, scan};
use crate::{
    ai::Scope,
    identity::Role,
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
pub(super) fn context(scope: &Scope, path: &Path) -> Option<&'static str> {
    // Structural virtual environments are identified from the indexed
    // pyvenv.cfg marker rather than a folder name.
    if let Some(index) = scope.index.as_deref() {
        for ancestor in path.ancestors().take_while(|p| p.starts_with(&scope.root)) {
            if index
                .get(ancestor)
                .is_some_and(|total| total.facts.python_env())
            {
                return Some("PythonEnv");
            }
        }
    }
    // Check the nearest ancestor first. Several package-manager caches and
    // IDE layouts share generic leaf names (Cache/plugins), so source context
    // is the disambiguating signal.
    for parent in path
        .parent()?
        .ancestors()
        .take_while(|p| p.starts_with(&scope.root))
        .take(5)
    {
        let Some(part) = parent.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = part.to_ascii_lowercase();
        let hit = match lower.as_str() {
            "steam" | "steamapps" | "steamlibrary" => Some("Steam"),
            "wegame" | "wegameapps" | "rail_apps" => Some("WeGame"),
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
            "yarn" | ".yarn" => Some("Yarn"),
            ".gradle" | "gradle" => Some("Gradle"),
            "pnpm" | ".pnpm-store" => Some("pnpm"),
            "android" => Some("Android"),
            "jetbrains" => Some("JetBrains"),
            "pycharm" => Some("PyCharm"),
            "datagrip" => Some("DataGrip"),
            "qclaw" | ".qclaw" => Some("QClaw"),
            "jianyingpro" => Some("Jianying"),
            "xwechat_files" => Some("WeChat"),
            "nvidia" | "amd" | "intel" => Some("GPU"),
            "codex" | ".codex" => Some("Codex"),
            "antigravity" | "antigravity-cli" | "antigravity-ide" => Some("Antigravity"),
            _ if lower.starts_with("pycharm") => Some("PyCharm"),
            _ if lower.starts_with("datagrip") => Some("DataGrip"),
            _ if lower.contains("jetbrains") => Some("JetBrains"),
            _ if lower.starts_with("idea") || lower.starts_with("intellij") => Some("JetBrains"),
            _ => None,
        };
        if hit.is_some() {
            return hit;
        }
    }
    None
}

// The fixed environment hint used by the previous release. It is only used
// to locate valid cache records written before the new context/owner hints,
// so an upgraded app can reuse valid answers without requesting them again.
fn legacy_context(scope: &Scope, path: &Path) -> Option<&'static str> {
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

/// Reconstruct the evidence card shape used by the previous release. Extra
/// context/owner hints and numeric-ID sanitization must not invalidate a
/// compatible cached decision; stale labels are rejected separately.
pub(in crate::ai) fn legacy_card(
    scope: &Scope,
    item: &Entry,
    privacy: &Privacy,
    card: &Value,
) -> Option<Value> {
    let indexed = scope
        .index
        .as_deref()
        .is_some_and(|index| index.get(&item.path).is_some());
    let mut legacy = card.clone();
    let object = legacy.as_object_mut()?;
    object.remove("owner");
    match indexed.then(|| legacy_context(scope, &item.path)).flatten() {
        Some(hint) => {
            object.insert("context".into(), hint.into());
        }
        None => {
            object.remove("context");
        }
    }
    match privacy.legacy_name(&item.path) {
        Some(name) => {
            object.insert("name".into(), name.into());
        }
        None => {
            object.remove("name");
        }
    }
    Some(legacy)
}

// A bounded owner label for numeric app identifiers (e.g. WeGame's
// "Game (2001715)") only under known game collection layouts. The same
// Privacy filter still validates every other name.
fn owner_hint(privacy: &Privacy, path: &Path) -> Option<String> {
    for ancestor in path.ancestors() {
        let Some(parent) = ancestor.parent() else {
            break;
        };
        let parent_name = parent.file_name()?.to_str()?.to_ascii_lowercase();
        if matches!(
            parent_name.as_str(),
            "common" | "rail_apps" | "epic games" | "riot games" | "xboxgames"
        ) {
            return privacy.name(ancestor);
        }
    }
    None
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
            | "venv"
            | "obj"
            | "redist"
            | "engine"
    ) || name.ends_with("_data")
}

pub(super) fn permitted(scope: &Scope, path: &Path) -> bool {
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

fn file_entry(path: PathBuf, meta: &fs::Metadata) -> Entry {
    let mut row = Entry {
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path,
        is_dir: false,
        size: meta.len(),
        complete: true,
        modified: meta.modified().ok(),
        kind: Kind::Other,
        advice: Advice::Review,
    };
    (row.kind, row.advice, _) = crate::model::analyze(&row);
    row
}

fn download_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("download")
        || lower.ends_with("下载")
        || matches!(
            lower.as_str(),
            "installers"
                | "packages"
                | "archives"
                | "安装包"
                | "压缩包"
                | "下载归档"
                | "下载与安装包"
                | "迅雷下载"
                | "下载目录"
                | "下载文件"
        )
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

const MAX_FILE_CANDIDATES: usize = 64;
const MAX_FILE_ENTRIES_PER_DIR: usize = 512;

struct Walk<'a> {
    scope: &'a Scope,
    keep: &'a KeepList,
    stop: &'a AtomicBool,
    index: &'a Index,
    found: Vec<Entry>,
    files: BTreeMap<(Reverse<u64>, PathBuf), Entry>,
}

impl Walk<'_> {
    fn collect_files(&mut self, parent: &Path) {
        if self.stop.load(Ordering::Relaxed) || self.files.len() >= MAX_FILE_CANDIDATES {
            return;
        }
        let Ok(read) = fs::read_dir(parent) else {
            return;
        };
        for (count, child) in read.flatten().enumerate() {
            if count >= MAX_FILE_ENTRIES_PER_DIR || self.stop.load(Ordering::Relaxed) {
                break;
            }
            let path = child.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || scan::is_link(&meta) || meta.len() < super::MIN_FILE_SIZE {
                continue;
            }
            if !permitted(self.scope, &path)
                || self.keep.covers(&path)
                || super::file_marker(&path).is_none()
            {
                continue;
            }
            let item = file_entry(path.clone(), &meta);
            if !eligible(&item, self.keep) {
                continue;
            }
            self.files.insert((Reverse(item.size), path), item);
            if self.files.len() > MAX_FILE_CANDIDATES {
                self.files.pop_last();
            }
        }
    }

    fn visit(&mut self, parent: &Path, depth: u8, inside_app: bool, extended: bool) {
        let index = self.index;
        if parent == self.scope.root.as_path()
            || download_like(parent.file_name().and_then(|s| s.to_str()).unwrap_or(""))
        {
            self.collect_files(parent);
        }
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
                && !matches!(name.as_str(), "venv" | ".venv")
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
            // Folders locked only by high-risk content markers may still be
            // labelled by purpose; the label cannot change their tier.
            let labelled = item.advice == Advice::Protected
                && total.facts.labelled_protection()
                && super::model::analyze(&item).1 != Advice::Protected;
            // Recognized product/dependency identities stay out of the AI
            // walk, but local regenerable cache identities (GPU/code/shader
            // caches) are ordinary Clean candidates and must still be
            // analyzed and guided like any other folder.
            let skip_identity =
                crate::identity::primary(&item, total.facts, index).is_some_and(|r| {
                    r.specific() && !matches!(r, Role::Gpu | Role::Code | Role::Shader)
                });
            if !app_part && (eligible(&item, self.keep) || labelled) && !skip_identity {
                self.found.push(item);
            }
        }
    }
}

pub(in crate::ai) fn candidates(scope: &Scope, keep: &KeepList, stop: &AtomicBool) -> Vec<Entry> {
    if stop.load(Ordering::Relaxed) || !scope.root.is_absolute() {
        return Vec::new();
    }
    let Some(index) = scope
        .index
        .as_deref()
        .filter(|index| scope.root == index.root())
    else {
        return Vec::new();
    };
    let mut walk = Walk {
        scope,
        keep,
        stop,
        index,
        found: Vec::new(),
        files: BTreeMap::new(),
    };
    walk.visit(&scope.root, 1, false, false);
    let mut found = walk.found;
    found.extend(walk.files.into_values());
    // Give small, unresolved folders at the drive root a bounded opportunity.
    let mut small = BTreeMap::new();
    for (name, total) in index.children_of(&scope.root) {
        if stop.load(Ordering::Relaxed) {
            return Vec::new();
        }
        if total.bytes == 0 || total.bytes >= MIN_SIZE || total.skipped != 0 {
            continue;
        }
        let path = scope.root.join(name);
        if !permitted(scope, &path) {
            continue;
        }
        let item = directory(path, total);
        if item.kind == Kind::Other
            && eligible(&item, keep)
            && crate::identity::primary(&item, total.facts, index).is_none()
        {
            small.insert((Reverse(item.size), item.path.clone()), item);
            if small.len() > 24 {
                small.pop_last();
            }
        }
    }
    found.extend(small.into_values());
    found.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    // Use the same local product probe budget on every run, regardless of
    // which pages have already been opened and labeled by the browser.
    #[cfg(windows)]
    {
        use crate::identity::{self, Role, product::Resolver};
        let mut products = Resolver::new(stop);
        found.retain(|item| {
            if !item.is_dir {
                return true;
            }
            let Some(total) = index.get(&item.path) else {
                return false;
            };
            match identity::detect(item, total.facts, index) {
                Some(role @ (Role::Application | Role::Programs)) => {
                    !products.refine(item, total.facts, index, role).specific()
                }
                _ => true,
            }
        });
    }
    found
}

// Additional IDs are reserved for unseen, independent children.
pub(in crate::ai) fn unexplored(
    scope: &Scope,
    item: &Entry,
    seen: &HashSet<&Path>,
    keep: &KeepList,
    stop: &AtomicBool,
) -> Vec<Entry> {
    if !item.is_dir {
        return Vec::new();
    }
    let Some(index) = scope.index.as_deref() else {
        return Vec::new();
    };
    let Ok(relative) = item.path.strip_prefix(&scope.root) else {
        return Vec::new();
    };
    if !(usize::from(NORMAL_DEPTH)..usize::from(COLLECTION_DEPTH))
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
            if directory(path.clone(), total).advice == Advice::Protected
                && !total.facts.labelled_protection()
            {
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
    indexed_sample_inner(scope, item, keep, privacy, stop, deep, false)
}

pub(in crate::ai) fn indexed_sample_display(
    scope: &Scope,
    item: &Entry,
    keep: &KeepList,
    privacy: &Privacy,
    stop: &AtomicBool,
    deep: bool,
) -> Option<Value> {
    indexed_sample_inner(scope, item, keep, privacy, stop, deep, true)
}

fn indexed_sample_inner(
    scope: &Scope,
    item: &Entry,
    keep: &KeepList,
    privacy: &Privacy,
    stop: &AtomicBool,
    deep: bool,
    allow_protected: bool,
) -> Option<Value> {
    if stop.load(Ordering::Relaxed)
        || !permitted(scope, &item.path)
        || !item.complete
        || item.path.file_name().is_none()
        || keep.covers(&item.path)
    {
        return None;
    }
    if !item.is_dir {
        return if deep {
            None
        } else {
            super::file_sample(scope, item, keep, privacy, stop, allow_protected)
        };
    }
    let labelled = !allow_protected
        && scope
            .index
            .as_deref()
            .and_then(|index| index.get(&item.path))
            .is_some_and(|total| total.facts.labelled_protection())
        && super::model::analyze(item).1 != Advice::Protected;
    if !allow_protected && !eligible(item, keep) && !labelled {
        return None;
    }
    let Some((index, total)) = scope
        .index
        .as_deref()
        .and_then(|i| Some((i, i.get(&item.path)?)))
    else {
        if deep {
            return None;
        }
        let mut card =
            super::sample_scoped(item, keep, privacy, stop, |child| permitted(scope, child))?;
        if !card.as_object()?.is_empty()
            && let Some(hint) = context(scope, &item.path)
        {
            card["context"] = hint.into();
        }
        if !card.as_object()?.is_empty()
            && let Some(owner) = owner_hint(privacy, &item.path)
        {
            card["owner"] = owner.into();
        }
        // On-demand ZIP evidence: only for this authorized candidate with
        // an explicit same-stem sibling ZIP (background AI path only).
        if !card.as_object()?.is_empty()
            && let Some(zip) = crate::archive_evidence::same_stem_zip_for_dir(&item.path)
            && !keep.covers(&zip)
        {
            crate::archive_evidence::attach_pair(&mut card, &zip, &item.path, stop);
        }
        return Some(card);
    };
    if total.skipped != 0
        || (!allow_protected
            && insight::classify(item, &total.facts).1 == Advice::Protected
            && !total.facts.labelled_protection())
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
    if !answer.as_object()?.is_empty()
        && let Some(owner) = owner_hint(privacy, &item.path)
    {
        answer["owner"] = owner.into();
    }
    // On-demand ZIP evidence: only for this authorized candidate with an
    // explicit same-stem sibling ZIP (background AI path only).
    if !answer.as_object()?.is_empty()
        && let Some(zip) = crate::archive_evidence::same_stem_zip_for_dir(&item.path)
        && !keep.covers(&zip)
    {
        crate::archive_evidence::attach_pair(&mut answer, &zip, &item.path, stop);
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
    fn small_unresolved_directories_are_selected_from_the_drive_root_index() {
        let root = std::env::temp_dir().join("small-fixture");
        let mut index = Index::new(&root);
        for n in 1..=30 {
            let name = format!("Unknown-{n}");
            put(&mut index, 0, &name, n * 1024, &[]);
        }
        let parent = put(&mut index, 0, "QClaw", MIN_SIZE - 1, &[]);
        put(&mut index, parent, "v1.2.3", MIN_SIZE - 1, &["QClaw.exe"]);
        put(&mut index, parent, "Nested", MIN_SIZE - 2, &[]);
        let scope = Scope {
            excluded: vec![root.join("Unknown-30")],
            root,
            index: Some(Arc::new(index)),
        };
        let result = candidates(&scope, &KeepList::default(), &AtomicBool::new(false));
        assert_eq!(result.len(), 24);
        assert_eq!(result[0].name, "Unknown-29");
        assert_eq!(result.last().unwrap().name, "Unknown-6");
    }

    #[test]
    fn drive_scope_includes_other_branches_and_respects_depth_app_boundaries_and_exclusions() {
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
        let group = put(&mut index, 0, "Downloads", MIN_SIZE * 2, &[]);
        put(&mut index, group, "nested-tiny", MIN_SIZE - 1, &[]);
        put(&mut index, 0, "manual", MIN_SIZE, &[]);
        put(&mut index, 0, "credentials", MIN_SIZE, &[]);
        let scope = Scope {
            excluded: vec![root.join("MANUAL")],
            root: root.clone(),
            index: Some(Arc::new(index)),
        };
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let items = candidates(&scope, &keep, &stop);
        assert_eq!(
            items
                .iter()
                .filter(|item| item.name.starts_with("Archive-"))
                .count(),
            130
        );
        for name in ["three", "Example", "Editor", "cache", "tiny"] {
            assert!(items.iter().any(|e| e.name == name), "{name}");
        }
        for name in [
            "four",
            "level-seven",
            "bin",
            "assets",
            "nested-tiny",
            "manual",
            "credentials",
        ] {
            assert!(!items.iter().any(|e| e.name == name), "{name}");
        }
        let mut partial = Index::new(&root.join("Apps"));
        put(&mut partial, 0, "SomeFolder", MIN_SIZE, &[]);
        let incomplete_scope = Scope {
            index: Some(Arc::new(partial)),
            root,
            excluded: vec![],
        };
        assert!(candidates(&incomplete_scope, &keep, &stop).is_empty());
        stop.store(true, Ordering::Relaxed);
        assert!(candidates(&scope, &keep, &stop).is_empty());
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

    #[test]
    fn file_candidates_are_independent_redacted_and_keep_scope_isolation() {
        let base = std::env::temp_dir().join(format!("file-candidate-{}", std::process::id()));
        let root = base.join("downloads");
        fs::create_dir_all(&root).unwrap();
        let sparse = |name: &str, size: u64| {
            let path = root.join(name);
            let file = fs::File::create(&path).unwrap();
            file.set_len(size).unwrap();
            path
        };
        let mib = 1024 * 1024;
        let installer = sparse("old-setup.msi", mib + 7);
        let archive = sparse("patch.zip", mib + 3);
        let secret = sparse("token_secret_1234567890.zip", mib + 5);
        let protected = sparse("runtime.exe", mib + 9);
        let tiny = sparse("tiny.zip", 512);
        let index = Index::new(&root);
        let scope = Scope {
            root: root.clone(),
            index: Some(Arc::new(index)),
            excluded: Vec::new(),
        };
        let keep = KeepList::default();
        let stop = AtomicBool::new(false);
        let items = candidates(&scope, &keep, &stop);
        let names: BTreeSet<_> = items.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains("old-setup.msi"), "{names:?}");
        assert!(names.contains("patch.zip"), "{names:?}");
        assert!(!names.contains("runtime.exe"), "protected exe leaked");
        assert!(!names.contains("tiny.zip"), "below floor leaked");
        assert!(items.iter().all(|e| !e.is_dir));
        let privacy = Privacy::new("");
        let card = |path: &Path| {
            let item = items.iter().find(|e| e.path == path).unwrap();
            indexed_sample(&scope, item, &keep, &privacy, &stop, false)
        };
        let root_text = root.to_string_lossy().into_owned();
        for path in [&installer, &archive] {
            let value = card(path).expect("file card");
            let text = value.to_string();
            assert_eq!(value["kind"], json!("file"));
            assert!(matches!(
                value["type"].as_str(),
                Some("installer" | "archive")
            ));
            assert!(value["name"].as_str().is_some());
            for forbidden in [
                root_text.as_str(),
                "1048579",
                "1048583",
                "secret",
                "runtime.exe",
                "sample.bin",
            ] {
                assert!(!text.contains(forbidden), "{forbidden} leaked in {text}");
            }
        }
        let sensitive = items.iter().find(|e| e.path == secret).expect("candidate");
        assert!(indexed_sample(&scope, sensitive, &keep, &privacy, &stop, false).is_none());
        // Deep file sampling is not a second request: it returns no card so
        // an independent file candidate is finalized after its first answer.
        let item = items.iter().find(|e| e.path == archive).unwrap();
        assert!(indexed_sample(&scope, item, &keep, &privacy, &stop, true).is_none());
        // The same file path outside the declared scope is rejected even if
        // the file still exists on disk.
        let other_root = base.join("other");
        fs::create_dir(&other_root).unwrap();
        let other = Scope {
            root: other_root,
            index: None,
            excluded: Vec::new(),
        };
        assert!(indexed_sample(&other, item, &keep, &privacy, &stop, false).is_none());
        for path in [protected, tiny, secret, archive, installer] {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir_all(&base);
    }
}
