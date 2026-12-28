//! Result groups are only a table presentation. `visible` always contains real
//! paths, so filtering, recognition, the basket and cleanup never see a header.
use super::{Advice, Filter, Page, Sort, Status};
use crate::{
    insight::Facts,
    model::{Entry, Kind},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TableRow {
    Entry(usize),
    Child(usize),
    Group(usize),
    /// Non-interactive visual break before the grouped block. It occupies a
    /// normal row slot so the uniform list keeps its row height and offsets,
    /// but it is never a candidate, selection or keyboard stop.
    MergeDivider,
}
impl TableRow {
    pub fn entry(self) -> Option<usize> {
        match self {
            Self::Entry(i) | Self::Child(i) => Some(i),
            Self::Group(_) | Self::MergeDivider => None,
        }
    }
    pub fn selectable(self) -> bool {
        !matches!(self, Self::MergeDivider)
    }
}

#[derive(PartialEq, Eq, Hash)]
enum Family<'a> {
    Source(&'a Path, Use),
    Scattered(Use),
    Copies(usize),
    Folder(String, &'a Path),
    Fragments(&'a Path, crate::model::Kind),
    CodexGit(&'a Path),
    History(&'a Path),
    Series(&'a Path, crate::model::Kind),
    /// Build-output folders of one host project. The owned root path is
    /// derived by stripping build segments (target/debug/build, dist, ...)
    /// from the member path; scan facts proved a project marker above it.
    ProjectBuild(PathBuf),
    /// Unambiguous cache leaf (npm-cache, Crashpad, GLCache, ...) folded
    /// across applications at the same advice tier. The key is only the
    /// lower-cased leaf name; members keep their own kind/purpose rows.
    SameName(String),
    /// Generic leaf (Cache/Logs/Download/Temp) folded only with evidence:
    /// (leaf, purpose key, parent key). Download requires the same direct
    /// parent name; other leaves require an identical explicit purpose.
    GenericName(String, String, Option<String>),
}

const MIB: u64 = 1 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Use {
    Yarn,
    Uv,
    Network,
    Cache,
    Logs,
    Packages,
    Components,
    Other(Kind),
}

impl Use {
    fn label(self) -> &'static str {
        match self {
            Self::Yarn => crate::tr!("Yarn 包缓存"),
            Self::Uv => crate::tr!("uv 包缓存"),
            Self::Network => crate::tr!("应用网络缓存"),
            Self::Cache => crate::tr!("应用缓存"),
            Self::Logs => crate::tr!("程序运行日志"),
            Self::Packages => crate::tr!("安装包与下载归档"),
            Self::Components => crate::tr!("应用与运行组件"),
            Self::Other(k) => k.label(),
        }
    }
}

// The real anchor is the key; a shortened location is only ever a caption.
fn source(e: &Entry) -> (&Path, Use) {
    let mut owner = e.path.parent().unwrap_or(&e.path);
    let mut usage = match e.kind {
        Kind::Cache => Use::Cache,
        Kind::Installers => Use::Packages,
        Kind::Apps | Kind::Dev if e.advice == Advice::Protected => Use::Components,
        k => Use::Other(k),
    };
    for p in e.path.ancestors() {
        let Some(parent) = p.parent() else { break };
        let name = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let prev = parent.file_name().unwrap_or_default();
        if (name == "cache" && prev.eq_ignore_ascii_case("yarn"))
            || (name == "yarn" && prev.eq_ignore_ascii_case(".cache"))
        {
            return (p, Use::Yarn);
        }
        if (name == "cache" && prev.eq_ignore_ascii_case("uv"))
            || (name == "uv" && prev.eq_ignore_ascii_case(".cache"))
        {
            return (p, Use::Uv);
        }
        if ["local", "locallow", "roaming"]
            .iter()
            .any(|s| prev.eq_ignore_ascii_case(s))
            && parent
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|s| s.eq_ignore_ascii_case("appdata"))
            || [
                "projects",
                "program files",
                "program files (x86)",
                "programdata",
                "extensions",
                "plugins",
            ]
            .iter()
            .any(|s| prev.eq_ignore_ascii_case(s))
        {
            owner = p;
        }
        match name.as_str() {
            "shared dictionary" | "network" | "cache_data" | "http cache" | "httpcache"
            | "service worker" | "cachestorage" => usage = Use::Network,
            "log" | "logs" | "crashpad" | "crashdumps" => usage = Use::Logs,
            "cache" | "caches" | "code cache" | "gpucache" | "dawncache" | "shadercache"
            | ".cache" | "cacheddata"
                if usage != Use::Network =>
            {
                usage = Use::Cache
            }
            _ => (),
        }
    }
    (owner, usage)
}

fn dedicated_leaf(lower: &str) -> bool {
    matches!(
        lower,
        "npm-cache"
            | "crashpad"
            | "glcache"
            | "dxcache"
            | "cache2"
            | "media cache files"
            | "webdata"
            | "shadercache"
            | "gpucache"
            | "code cache"
            | "vkcache"
            | "dawncache"
            | "grshadercache"
            | "d3dscache"
            | "shader cache"
            | "__pycache__"
    )
}

fn dedicated_label(leaf: &str) -> &'static str {
    match leaf {
        "npm-cache" => crate::tr!("npm 包下载缓存"),
        "crashpad" => crate::tr!("应用崩溃报告"),
        "gpucache" | "dawncache" => crate::tr!("GPU 图形渲染缓存"),
        "shadercache" | "dxcache" | "glcache" | "d3dscache" | "vkcache" | "grshadercache"
        | "shader cache" => crate::tr!("着色器编译缓存"),
        "code cache" => crate::tr!("应用代码缓存"),
        "media cache files" => crate::tr!("Adobe 媒体缓存"),
        "webdata" => crate::tr!("音乐应用缓存"),
        "__pycache__" => crate::tr!("Python 字节码缓存"),
        _ => crate::tr!("应用缓存"),
    }
}

fn unsuitable_parent(lower: &str) -> bool {
    matches!(
        lower,
        "temp"
            | "tmp"
            | "downloads"
            | "download"
            | "documents"
            | "desktop"
            | "appdata"
            | "local"
            | "locallow"
            | "roaming"
            | "users"
            | "programdata"
            | "program files"
            | "program files (x86)"
            | "windows"
            | "userdata"
            | "user data"
            | "data"
            | ".cache"
            | "cache"
            | "caches"
            | "logs"
            | "log"
    )
}

fn distinct_sources(entries: &[Entry], members: &[usize]) -> usize {
    let mut seen = HashSet::new();
    for &i in members {
        seen.insert(source(&entries[i]).0.to_string_lossy().to_ascii_lowercase());
    }
    seen.len()
}

fn download_anchor(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|name| {
            let lower = name.to_ascii_lowercase();
            lower.contains("download")
                || lower.ends_with("下载")
                || matches!(lower.as_str(), "迅雷下载" | "下载目录" | "下载文件")
        })
    })
}

fn project_root(path: &Path) -> PathBuf {
    let mut root = path.parent().unwrap_or(path);
    while root.parent().is_some()
        && root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(crate::insight::build_like)
    {
        root = root.parent().unwrap();
    }
    root.to_path_buf()
}

fn family<'a>(e: &'a Entry, facts: Option<&Facts>) -> Option<Family<'a>> {
    if !e.is_dir
        && e.advice == Advice::Suggested
        && crate::model::historical_installer(&e.path, e.modified, e.size)
        && let Some(anchor) = download_anchor(&e.path)
    {
        return Some(Family::History(anchor));
    }
    let (owner, usage) = source(e);
    if matches!(
        usage,
        Use::Yarn | Use::Uv | Use::Network | Use::Logs | Use::Components
    ) || Some(owner) != e.path.parent()
    {
        return Some(Family::Source(owner, usage));
    }
    // Build output of a proven host project folds under that project,
    // never as a bare `target`/`build` row and never across projects.
    if e.is_dir && crate::insight::build_like(&e.name) && facts.is_some_and(|f| f.project_child()) {
        return Some(Family::ProjectBuild(project_root(&e.path)));
    }
    if e.is_dir
        && let Some(key) = directory_family(e)
    {
        return Some(key);
    }
    // A numbered sequence under one parent (course chapters, episodes,
    // same-source project parts) is presentation evidence on its own and
    // must not be dropped by the ordinary large-file threshold below.
    // The bucket is validated later (count, distinct contiguous numbers).
    if series_number(&e.name).is_some()
        && let Some(parent) = e.path.parent()
    {
        return Some(Family::Series(parent, e.kind));
    }
    if e.size >= 500 * MIB
        || e.size >= 50 * MIB && matches!(usage, Use::Other(Kind::Docs | Kind::Media | Kind::Games))
    {
        return None;
    }
    Some(Family::Source(owner, usage))
}

/// Leading chapter/episode number: `01 - Intro`, `第02讲 …`, `EP12 …`,
/// `S01E02 …`. Bare years also parse; the same-parent contiguity check in
/// the bucket validation keeps those from grouping by themselves.
fn series_number(name: &str) -> Option<u32> {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] != b's' {
            continue;
        }
        let mut j = i + 1;
        let mut season = 0u32;
        let mut digits = 0;
        while j < bytes.len() && bytes[j].is_ascii_digit() && digits < 2 {
            season = season * 10 + u32::from(bytes[j] - b'0');
            digits += 1;
            j += 1;
        }
        if digits == 0 || j >= bytes.len() || bytes[j] != b'e' {
            continue;
        }
        j += 1;
        let mut episode = 0u32;
        let mut digits = 0;
        while j < bytes.len() && bytes[j].is_ascii_digit() && digits < 3 {
            episode = episode * 10 + u32::from(bytes[j] - b'0');
            digits += 1;
            j += 1;
        }
        if digits > 0 {
            return Some(season * 1000 + episode);
        }
    }
    for prefix in ["episode", "ep"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest = rest.trim_start_matches([' ', '-', '_', '.', '#']);
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() && digits.len() <= 4 {
                return digits.parse().ok();
            }
        }
    }
    if let Some(rest) = name.strip_prefix('第') {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let after = rest.get(digits.len()..).unwrap_or("");
        if !digits.is_empty()
            && digits.len() <= 4
            && after.starts_with(['章', '节', '讲', '课', '集', '回'])
        {
            return digits.parse().ok();
        }
    }
    let digits = name.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=4).contains(&digits) {
        let rest = &name[digits..];
        if rest.is_empty()
            || rest.starts_with([' ', '-', '_', '.', '、', ':', '：'])
            || rest
                .chars()
                .next()
                .is_some_and(|c| !c.is_ascii_alphanumeric())
        {
            return name[..digits].parse().ok();
        }
    }
    None
}

fn series_valid(entries: &[Entry], members: &[usize]) -> bool {
    if members.len() < 2 {
        return false;
    }
    let mut numbers: Vec<u32> = Vec::with_capacity(members.len());
    for &i in members {
        let Some(number) = series_number(&entries[i].name) else {
            return false;
        };
        numbers.push(number);
    }
    numbers.sort_unstable();
    numbers.dedup();
    if numbers.len() != members.len() {
        return false;
    }
    let span = numbers[numbers.len() - 1] - numbers[0] + 1;
    span >= 2 && u64::from(span) <= members.len() as u64 + 2
}

fn series_purpose(entries: &[Entry], members: &[usize]) -> String {
    let joined: String = members
        .iter()
        .map(|&i| entries[i].name.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    if ["课程", "教程", "章节", "培训", "讲"]
        .iter()
        .any(|word| joined.contains(word))
    {
        crate::tr!("课程章节").into()
    } else if ["episode", "season", "剧集", "系列"]
        .iter()
        .any(|word| joined.contains(word))
    {
        crate::tr!("系列视频").into()
    } else {
        match entries[members[0]].kind {
            crate::model::Kind::Media => crate::tr!("系列视频").into(),
            crate::model::Kind::Docs => crate::tr!("系列资料").into(),
            _ => crate::tr!("同源系列").into(),
        }
    }
}

fn fragment(name: &str) -> bool {
    !name.is_empty()
        && (name.bytes().all(|c| c.is_ascii_digit())
            || (name.len() <= 2 && name.bytes().all(|c| c.is_ascii_alphanumeric()))
            || (name.len() >= 8 && name.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')))
}

// Use actual paths for membership. A display label, including a redacted one,
// is never sufficiently precise to identify an application or a project.
fn directory_family(e: &crate::model::Entry) -> Option<Family<'_>> {
    let parent = e.path.parent()?;
    let name = e.name.to_lowercase();
    if fragment(&name) {
        return parent
            .file_name()
            .map(|_| Family::Fragments(parent, e.kind));
    }
    if e.advice == Advice::Clean
        && matches!(
            name.as_str(),
            "gpucache" | "__pycache__" | "code cache" | "shadercache" | "dawncache"
        )
    {
        return Some(Family::Folder(name, Path::new("")));
    }
    // Fold a repeated leaf only across sibling partitions of one source.
    let part = parent.file_name()?.to_str()?;
    let scope = parent.parent()?;
    let version = part.trim_start_matches(['v', 'V']);
    let partition = fragment(part) && (part.len() > 2 || part.bytes().any(|b| b.is_ascii_digit()));
    if scope.file_name().is_none()
        || !(partition
            || (version.contains('.')
                && version
                    .split('.')
                    .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))))
    {
        return None;
    }
    Some(Family::Folder(name, scope))
}

fn safe_label(name: &str) -> bool {
    !name.contains(['@', '/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && !name.to_ascii_lowercase().contains("wxid_")
        && !name
            .as_bytes()
            .windows(5)
            .any(|s| s.iter().all(u8::is_ascii_digit))
}

fn location(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for p in path.ancestors() {
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if p.parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "users" | "accounts" | "profiles" | "wechat files" | "xwechat_files"
                )
            })
        {
            break;
        }
        if fragment(name) || !safe_label(name) {
            continue;
        }
        parts.push(name);
        if parts.len() == 2
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "appdata" | "downloads" | "documents" | "desktop"
            )
        {
            break;
        }
    }
    parts.reverse();
    (!parts.is_empty()).then(|| parts.join(" › "))
}

fn codex_temp(dir: &Path) -> bool {
    dir.file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case(".tmp"))
        && dir
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|s| s.eq_ignore_ascii_case(".codex"))
}

fn git_temp_parent(entry: &crate::model::Entry) -> Option<&Path> {
    // Match the six-character temporary suffix only in Codex's own .tmp.
    // Leave ordinary names such as git-config or git-remote on their own.
    let suffix = entry.name.strip_prefix("git-")?;
    if suffix.len() != 6
        || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        || suffix.bytes().all(|b| b.is_ascii_lowercase())
    {
        return None;
    }
    entry.path.parent().filter(|p| codex_temp(p))
}

#[derive(Default)]
pub struct ResultGroup {
    pub copies: Option<CopyInfo>,
    pub codex_git: bool,
    pub title: String,
    pub context: Option<String>,
    pub purpose: Option<String>,
    pub members: Vec<usize>,
    pub bytes: u64,
    pub latest: Option<SystemTime>,
    pub expanded: bool,
}
impl ResultGroup {
    /// Hover/ARIA action text derived from the current expansion state. The
    /// view reads this every frame so a held pointer never sees stale text.
    pub fn toggle_action(&self) -> &'static str {
        if self.expanded {
            crate::tr!("收起")
        } else {
            crate::tr!("展开")
        }
    }
}

#[derive(Default)]
pub(super) struct Layout {
    groups: HashMap<usize, ResultGroup>,
    rows: Vec<TableRow>,
    copy_locations: HashMap<usize, String>,
    pub(super) open: HashSet<PathBuf>,
}

/// Information shared by verified copies. Directory groups do not have it.
pub struct CopyInfo {
    pub context: Option<String>,
}

impl Page {
    pub fn copy_location(&self, i: usize) -> Option<&str> {
        self.layout.copy_locations.get(&i).map(String::as_str)
    }
    /// Drop the common prefix only in the visible label. The real paths stay
    /// intact for the accessible name, hover, details, preview and selection.
    fn describe_copies(&mut self, members: &[usize]) -> CopyInfo {
        let first = &self.entries[members[0]];
        let mut common = first.path.parent().unwrap_or(&self.path);
        let mut same_name = true;
        for &i in members {
            let e = &self.entries[i];
            same_name &= e.name == first.name;
            while !e.path.starts_with(common) {
                let Some(parent) = common.parent() else { break };
                common = parent;
            }
        }
        let context = common
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        for &i in members {
            let e = &self.entries[i];
            let path = if same_name {
                e.path.parent().unwrap_or(&e.path)
            } else {
                &e.path
            };
            let suffix = path.strip_prefix(common).unwrap_or(path);
            let label = if suffix.as_os_str().is_empty() {
                crate::tr!("直接位于 {}", common.display())
            } else {
                suffix.to_string_lossy().into_owned()
            };
            self.layout.copy_locations.insert(i, label);
        }
        CopyInfo { context }
    }
    pub fn row_count(&self) -> usize {
        if self.layout.groups.is_empty() {
            self.visible.len()
        } else {
            self.layout.rows.len()
        }
    }
    pub fn row_at(&self, n: usize) -> Option<TableRow> {
        if self.layout.groups.is_empty() {
            self.visible.get(n).copied().map(TableRow::Entry)
        } else {
            self.layout.rows.get(n).copied()
        }
    }
    pub fn group_count(&self) -> usize {
        self.layout.groups.len()
    }
    /// Keyboard navigation over real rows, skipping the visual merge divider.
    pub fn next_row(&self, current: Option<usize>, delta: isize) -> Option<usize> {
        let len = self.row_count();
        if len == 0 {
            return None;
        }
        let step = if delta < 0 { -1 } else { 1 };
        let current = current.map(|i| i.min(len - 1));
        if current.is_some() && delta == 0 {
            return current.filter(|&i| self.row_at(i).is_some_and(TableRow::selectable));
        }
        let mut pos = match current {
            Some(i) => i as isize + step,
            None if delta < 0 => len as isize - 1,
            None => 0,
        };
        while pos >= 0 && pos < len as isize {
            if self.row_at(pos as usize).is_some_and(TableRow::selectable) {
                return Some(pos as usize);
            }
            pos += step;
        }
        current.filter(|&i| self.row_at(i).is_some_and(TableRow::selectable))
    }
    pub fn result_group(&self, id: usize) -> Option<&ResultGroup> {
        self.layout.groups.get(&id)
    }
    /// Only splice the affected rows; no re-sort, disk access or scan on click.
    pub fn toggle_group(&mut self, n: usize) -> bool {
        let Some(TableRow::Group(id)) = self.row_at(n) else {
            return false;
        };
        let Some(group) = self.layout.groups.get_mut(&id) else {
            return false;
        };
        let pos = n + 1;
        if group.expanded {
            self.layout.open.remove(&self.entries[id].path);
            self.layout.rows.drain(pos..pos + group.members.len());
        } else {
            self.layout.open.insert(self.entries[id].path.clone());
            self.layout
                .rows
                .splice(pos..pos, group.members.iter().copied().map(TableRow::Child));
        }
        group.expanded = !group.expanded;
        true
    }
    /// Resolve a real result to a table position, opening only its own group.
    /// A collapsed group also shifts the displayed position of unrelated rows.
    pub fn reveal_row(&mut self, visible_index: usize) -> Option<usize> {
        let &target = self.visible.get(visible_index)?;
        if self.layout.groups.is_empty() {
            return Some(visible_index);
        }
        for (pos, &row) in self.layout.rows.iter().enumerate() {
            if row.entry() == Some(target) {
                return Some(pos);
            }
            if let TableRow::Group(id) = row {
                let group = self.result_group(id)?;
                if !group.expanded
                    && let Some(offset) = group.members.iter().position(|&i| i == target)
                {
                    return self.toggle_group(pos).then_some(pos + 1 + offset);
                }
            }
        }
        None
    }
    pub fn folder_location(&self, i: usize) -> Option<String> {
        location(self.relative_parent(i)?)
    }
    fn common_purpose(&self, members: &[usize]) -> Option<String> {
        let text = self.purpose(members[0])?.0.trim();
        (!text.is_empty()
            && safe_label(text)
            && members
                .iter()
                .skip(1)
                .all(|&i| self.purpose(i).is_some_and(|p| p.0.trim() == text)))
        .then(|| text.to_owned())
    }
    /// Cross-application same-name folding for one advice tier (the bucket
    /// key still carries the advice). Dedicated cache leaves fold by leaf
    /// name alone. Generic leaves need evidence: Download additionally
    /// requires the same direct parent name, and Cache/Logs/Temp require
    /// an identical explicit purpose plus an application-like parent.
    /// Green-only leaves already folded by `directory_family` keep that
    /// older path; this family extends the same leaves to Suggested.
    fn same_name_family(&self, i: usize) -> Option<Family<'static>> {
        let e = &self.entries[i];
        if !e.is_dir || e.advice == Advice::Protected {
            return None;
        }
        let leaf = e.name.to_ascii_lowercase();
        if e.advice == Advice::Clean
            && matches!(
                leaf.as_str(),
                "gpucache" | "__pycache__" | "code cache" | "shadercache" | "dawncache"
            )
        {
            return None;
        }
        if dedicated_leaf(&leaf) {
            return Some(Family::SameName(leaf));
        }
        if !matches!(
            leaf.as_str(),
            "cache" | "caches" | "logs" | "log" | "temp" | "tmp" | "download" | "downloads"
        ) {
            return None;
        }
        let parent_name = e.path.parent()?.file_name()?.to_str()?;
        if !safe_label(parent_name) || unsuitable_parent(&parent_name.to_ascii_lowercase()) {
            return None;
        }
        if matches!(leaf.as_str(), "download" | "downloads") {
            return Some(Family::GenericName(
                leaf,
                format!("kind:{:?}", e.kind),
                Some(parent_name.to_ascii_lowercase()),
            ));
        }
        let purpose = self
            .purpose(i)
            .map(|(text, _)| text.trim().to_ascii_lowercase())
            .filter(|text| !text.is_empty())?;
        Some(Family::GenericName(leaf, purpose, None))
    }
    pub(super) fn arrange_rows(&mut self) {
        self.layout.rows.clear();
        self.layout.groups.clear();
        self.layout.copy_locations.clear();
        let show_copies = self.filter.active(Filter::Advice(Advice::Suggested))
            && (self
                .duplicates
                .as_ref()
                .is_some_and(|hits| !hits.is_empty())
                || !self.rollup.copies.is_empty());
        let show_directories = self.filter != Filter::All || codex_temp(&self.path);
        if self.status != Status::Ready
            || !self.query.trim().is_empty()
            || self.visible.is_empty()
            || (!show_copies && !show_directories)
        {
            return;
        }
        let mut buckets = HashMap::new();
        for &i in &self.visible {
            let e = &self.entries[i];
            if !e.complete || (e.advice == Advice::Protected && self.filter == Filter::All) {
                continue;
            }
            if !e.is_dir && self.is_duplicate(i) {
                // A matching filename or length never constitutes a duplicate.
                if show_copies && let Some(hit) = self.duplicate(i) {
                    buckets
                        .entry((Family::Copies(hit.group), Advice::Suggested))
                        .or_insert_with(Vec::new)
                        .push(i);
                }
                continue;
            }
            let family = if e.is_dir
                && let Some(parent) = git_temp_parent(e)
            {
                Family::CodexGit(parent)
            } else if self.filter != Filter::All {
                // Same-name folding runs before the per-source buckets so
                // a small member of a cross-app cluster is never claimed
                // by a scattered pool under an unrelated source first.
                // This only groups names for browsing; it says nothing
                // about the contents or cleaning eligibility.
                if let Some(family) = self.same_name_family(i) {
                    family
                } else {
                    let Some(family) = family(e, self.facts.get(&i)) else {
                        continue;
                    };
                    family
                }
            } else {
                continue;
            };
            // A group header has one advice indicator. Never combine different
            // actions; individual labels and paths remain available on expansion.
            buckets
                .entry((family, e.advice))
                .or_insert_with(Vec::new)
                .push(i);
        }
        // Preserve valuable sources, then pool small tails by purpose and risk.
        // No threshold removes a member. Search always exposes the original rows.
        let mut fallback = HashMap::new();
        buckets.retain(|(key, advice), members| {
            let usage = match key {
                Family::Source(_, usage) => *usage,
                Family::History(_) | Family::SameName(_) | Family::GenericName(..) => return true,
                Family::Fragments(..) | Family::Folder(..)
                    if members.len() == 1 && self.entries[members[0]].size < MIB =>
                {
                    source(&self.entries[members[0]]).1
                }
                _ => return true,
            };
            let total = members
                .iter()
                .fold(0u64, |n, &i| n.saturating_add(self.entries[i].size));
            if matches!(usage, Use::Yarn | Use::Uv) || (members.len() > 1 && total >= MIB) {
                return true;
            }
            if total < 50 * MIB {
                fallback
                    .entry((Family::Scattered(usage), *advice))
                    .or_insert_with(Vec::new)
                    .append(members);
                return false;
            }
            true
        });
        if !fallback.is_empty() {
            let mut order = vec![0; self.entries.len()];
            for (pos, &i) in self.visible.iter().enumerate() {
                order[i] = pos;
            }
            for members in fallback.values_mut() {
                members.sort_unstable_by_key(|&i| order[i]);
            }
            buckets.extend(fallback);
        }
        let mut grouped = HashSet::new();
        let mut groups = HashMap::new();
        // Release borrowed paths before building display metadata.
        let candidates: Vec<_> = buckets
            .into_iter()
            .filter_map(|((family, ..), members)| {
                let copies = matches!(family, Family::Copies(_));
                let total: u64 = members
                    .iter()
                    .fold(0u64, |n, &i| n.saturating_add(self.entries[i].size));
                // A lone build root still gets the project title instead of
                // a bare `target` row; expansion reveals the real folder.
                let single_build = matches!(family, Family::ProjectBuild(_)) && total >= 10 * MIB;
                // A facet can hide a verified copy. Never present a partial set.
                if (members.len() < 2
                    && !single_build
                    && !(matches!(
                        family,
                        Family::Scattered(_) | Family::Source(..) | Family::SameName(_)
                    ) && self.entries[members[0]].size < MIB))
                    || (copies && self.duplicate(members[0])?.copies != members.len())
                {
                    return None;
                }
                let series = matches!(family, Family::Series(..));
                if series && !series_valid(&self.entries, &members) {
                    return None;
                }
                // Same-name clusters need a real cluster behind the
                // header; a lone large cache stays a loose row. The
                // leaves the older Folder folding already handled keep
                // its threshold-free behaviour in both tiers.
                if let Family::SameName(leaf) = &family
                    && !matches!(
                        leaf.as_str(),
                        "gpucache" | "__pycache__" | "code cache" | "shadercache" | "dawncache"
                    )
                    && (members.len() < 2 || total < 10 * MIB)
                {
                    return None;
                }
                if matches!(family, Family::GenericName(..)) && members.len() < 2 {
                    return None;
                }
                let same_purpose = match &family {
                    Family::SameName(leaf) => Some(dedicated_label(leaf).to_owned()),
                    Family::GenericName(leaf, purpose_key, _) => {
                        if matches!(leaf.as_str(), "download" | "downloads") {
                            Some(crate::tr!("下载与安装包").to_owned())
                        } else {
                            Some(purpose_key.clone())
                        }
                    }
                    _ => None,
                };
                let same_context = match &family {
                    Family::SameName(_) => Some(crate::tr!(
                        "{} 个来源",
                        distinct_sources(&self.entries, &members)
                    )),
                    Family::GenericName(leaf, _, parent_key) => {
                        if matches!(leaf.as_str(), "download" | "downloads") {
                            let mut text = crate::tr!("{} 处", members.len());
                            if let Some(parent) = self.entries[members[0]]
                                .path
                                .parent()
                                .and_then(Path::file_name)
                                .and_then(|name| name.to_str())
                                .filter(|name| safe_label(name))
                            {
                                text.push_str(" · ");
                                text.push_str(parent);
                            } else if let Some(parent) = parent_key {
                                text.push_str(" · ");
                                text.push_str(parent);
                            }
                            if members.len() > 1
                                && members
                                    .iter()
                                    .all(|&m| self.entries[m].size == self.entries[members[0]].size)
                            {
                                text.push_str(" · ");
                                text.push_str(crate::tr!("大小相同，未验证内容"));
                            }
                            Some(text)
                        } else {
                            Some(crate::tr!(
                                "{} 个来源",
                                distinct_sources(&self.entries, &members)
                            ))
                        }
                    }
                    _ => None,
                };
                let context = match &family {
                    Family::Folder(_, scope) | Family::Fragments(scope, _) => location(scope),
                    Family::History(scope) => location(scope),
                    Family::Series(scope, _) => location(scope),
                    Family::ProjectBuild(scope) => location(scope),
                    Family::SameName(_) | Family::GenericName(..) => same_context.clone(),
                    _ => None,
                };
                let aggregate = match family {
                    Family::Source(scope, usage) => Some((
                        location(scope).unwrap_or_else(|| usage.label().into()),
                        usage,
                    )),
                    Family::Scattered(usage) => Some((crate::tr!("零散{}", usage.label()), usage)),
                    _ => None,
                };
                Some((
                    aggregate,
                    copies,
                    matches!(family, Family::CodexGit(_)),
                    matches!(family, Family::Fragments(..)),
                    matches!(family, Family::History(_)),
                    series,
                    matches!(family, Family::ProjectBuild(_)),
                    context,
                    same_purpose,
                    members,
                ))
            })
            .collect();
        for (
            aggregate,
            copies,
            git,
            fragments,
            history,
            series,
            project_build,
            context,
            same_purpose,
            mut members,
        ) in candidates
        {
            if series {
                // Chapters/episodes read in natural sequence order, not in
                // whatever column order the loose rows happen to use.
                members.sort_unstable_by_key(|&i| {
                    (
                        series_number(&self.entries[i].name).unwrap_or(u32::MAX),
                        self.entries[i].path.clone(),
                    )
                });
            }
            // The first path, unlike a scan index, is stable if the page has
            // to be reloaded from disk on the way back.
            let id = *members
                .iter()
                .min_by_key(|&&i| &self.entries[i].path)
                .unwrap();
            let mut group = ResultGroup {
                copies: copies.then(|| self.describe_copies(&members)),
                codex_git: git,
                purpose: if let Some((_, usage)) = &aggregate {
                    Some(usage.label().into())
                } else if let Some(purpose) = &same_purpose {
                    Some(purpose.clone())
                } else if history {
                    Some(crate::tr!("历史安装包").into())
                } else if series {
                    Some(
                        self.common_purpose(&members)
                            .unwrap_or_else(|| series_purpose(&self.entries, &members)),
                    )
                } else if project_build {
                    Some(
                        if members
                            .iter()
                            .any(|&i| self.facts.get(&i).is_some_and(|f| f.has_public_binaries()))
                        {
                            crate::tr!("工程构建产物（含程序组件）").into()
                        } else {
                            crate::tr!("工程构建产物，可重新构建").into()
                        },
                    )
                } else if git || copies {
                    None
                } else {
                    self.common_purpose(&members)
                },
                context,
                title: if let Some((title, _)) = aggregate {
                    title
                } else if series {
                    // The course/series name is the shared parent folder.
                    self.entries[members[0]]
                        .path
                        .parent()
                        .and_then(Path::file_name)
                        .and_then(|name| name.to_str())
                        .filter(|name| safe_label(name))
                        .map(str::to_owned)
                        .unwrap_or_else(|| crate::tr!("课程与系列").into())
                } else if history {
                    crate::tr!("历史安装包").into()
                } else if project_build {
                    let root = project_root(&self.entries[members[0]].path);
                    root.file_name()
                        .and_then(|name| name.to_str())
                        .filter(|name| safe_label(name))
                        .map_or_else(
                            || crate::tr!("工程构建产物").into(),
                            |name| crate::tr!("{} 的构建产物", name),
                        )
                } else if git {
                    crate::tr!("Codex Git 临时目录").into()
                } else if fragments {
                    if members
                        .iter()
                        .all(|&i| self.entries[i].name.bytes().all(|c| c.is_ascii_digit()))
                    {
                        crate::tr!("数字编号目录").into()
                    } else {
                        crate::tr!("短码与编号目录").into()
                    }
                } else {
                    self.entries[id].name.clone()
                },
                members,
                expanded: self.layout.open.contains(&self.entries[id].path),
                ..Default::default()
            };
            for &i in &group.members {
                let e = &self.entries[i];
                group.bytes = group.bytes.saturating_add(e.size);
                group.latest = group.latest.max(e.modified);
                grouped.insert(i);
            }
            groups.insert(id, group);
        }
        if groups.is_empty() {
            return;
        }
        // Only headers need a new sort. The real entries are already ordered
        // for the chosen column, both within each group and in the loose block.
        let mut headers: Vec<_> = groups.keys().copied().collect();
        headers.sort_unstable_by(|&i, &j| {
            let (a, b) = (&groups[&i], &groups[&j]);
            let cmp = match self.sort {
                Sort::Name => a.title.cmp(&b.title),
                Sort::Size => a.bytes.cmp(&b.bytes),
                Sort::Date => a.latest.cmp(&b.latest),
                Sort::Kind => self.entries[i].kind.cmp(&self.entries[j].kind),
            };
            (if self.ascending { cmp } else { cmp.reverse() })
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| self.entries[i].path.cmp(&self.entries[j].path))
        });
        let loose: Vec<_> = self
            .visible
            .iter()
            .copied()
            .filter(|i| !grouped.contains(i))
            .collect();
        if !loose.is_empty() {
            self.layout
                .rows
                .extend(loose.into_iter().map(TableRow::Entry));
            // Both regions are present: mark the intentional restart of the
            // sort before the grouped block.
            self.layout.rows.push(TableRow::MergeDivider);
        }
        for id in headers {
            let group = &groups[&id];
            self.layout.rows.push(TableRow::Group(id));
            if group.expanded {
                self.layout
                    .rows
                    .extend(group.members.iter().copied().map(TableRow::Child));
            }
        }
        self.layout.groups = groups;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        basket::Basket,
        keep::KeepList,
        model::{Entry, Kind},
        scan::Update,
    };
    use std::time::{Duration, UNIX_EPOCH};
    fn example() -> Page {
        let mut page = Page::new(PathBuf::from("Q:/"));
        let folder = |s: &str, size: u64| {
            let path = PathBuf::from(s);
            Entry {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                path,
                is_dir: true,
                complete: true,
                size,
                modified: Some(UNIX_EPOCH + Duration::from_secs(size)),
                kind: Kind::Cache,
                advice: Advice::Clean,
            }
        };
        page.apply(Update::Listed(vec![folder("Q:/Studio", 500)]));
        let rows: Vec<_> = [
            ("A/GPUCache", 20),
            ("B/GPUCache", 35),
            ("C/GPUCache", 5),
            ("D/Code Cache", 40),
        ]
        .into_iter()
        .map(|(s, n)| (folder(&format!("Q:/Studio/{s}"), n), Default::default()))
        .collect();
        let roles = rows
            .iter()
            .map(|(e, _)| {
                let role = if e.name == "GPUCache" {
                    crate::identity::Role::Gpu
                } else {
                    crate::identity::Role::Code
                };
                (e.path.clone(), role)
            })
            .collect();
        page.apply(Update::Identities(roles));
        page.apply(Update::Insights(rows));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page.filter = Filter::Advice(Advice::Clean);
        page.rebuild();
        page
    }
    #[test]
    fn singles_precede_groups_in_both_directions_and_children_follow_their_header() {
        use TableRow::{Child, Entry, Group, MergeDivider};
        let mut page = example();
        for (name, size) in [("Editor", 10240 * MIB), ("Player", 80 * MIB)] {
            let mut item = page.entries[1].clone();
            item.name = name.into();
            item.path = page.entries[0].path.join(name);
            item.size = size;
            page.entries.push(item);
        }
        // Same-layer candidates: the folded leaves and the loose singles
        // are direct rows of this page, as they are on the page that lists
        // them (Clean/Suggested no longer flatten deeper levels into it).
        page.direct = page.entries.len();
        page.ordered_by = None;
        page.rebuild();
        assert_eq!(
            page.layout.rows,
            [Entry(5), Entry(6), MergeDivider, Group(1), Group(4)]
        );
        assert_eq!(page.result_group(1).unwrap().toggle_action(), "展开");
        assert!(page.toggle_group(3));
        assert_eq!(page.result_group(1).unwrap().toggle_action(), "收起");
        assert_eq!(
            page.layout.rows,
            [
                Entry(5),
                Entry(6),
                MergeDivider,
                Group(1),
                Child(2),
                Child(1),
                Child(3),
                Group(4)
            ]
        );
        page.ascending = true;
        page.rebuild();
        assert_eq!(
            page.layout.rows,
            [
                Entry(6),
                Entry(5),
                MergeDivider,
                Group(4),
                Group(1),
                Child(3),
                Child(1),
                Child(2)
            ]
        );
        assert!(page.toggle_group(4));
        assert_eq!(page.result_group(1).unwrap().toggle_action(), "展开");
        assert_eq!(
            page.layout.rows,
            [Entry(6), Entry(5), MergeDivider, Group(4), Group(1)]
        );
    }
    #[test]
    fn merge_divider_appears_only_for_mixed_results_and_never_shifts_keyboard_entries() {
        use TableRow::{Child, Entry, Group, MergeDivider};
        let mut page = example();
        page.direct = page.entries.len();
        page.ascending = true;
        page.rebuild();
        // Only groups are visible here: no loose/group boundary is inserted.
        assert_eq!(page.layout.rows, [Group(4), Group(1)]);
        assert!(!page.layout.rows.contains(&MergeDivider));
        for (name, size) in [("Editor", 10240 * MIB), ("Player", 80 * MIB)] {
            let mut item = page.entries[1].clone();
            item.name = name.into();
            item.path = page.entries[0].path.join(name);
            item.size = size;
            page.entries.push(item);
        }
        page.direct = page.entries.len();
        page.ordered_by = None;
        page.rebuild();
        assert_eq!(
            page.layout.rows,
            [Entry(6), Entry(5), MergeDivider, Group(4), Group(1)]
        );
        // Keyboard navigation never lands on the divider and never moves an
        // entry index when crossing the boundary.
        assert_eq!(page.next_row(None, 1), Some(0));
        assert_eq!(page.next_row(Some(0), 1), Some(1));
        assert_eq!(page.next_row(Some(1), 1), Some(3));
        assert_eq!(page.next_row(Some(3), -1), Some(1));
        assert_eq!(page.next_row(Some(0), -1), Some(0));
        assert_eq!(page.next_row(Some(4), 1), Some(4));
        assert_eq!(page.row_at(2), Some(MergeDivider));
        assert_eq!(page.row_at(2).and_then(TableRow::entry), None);
        assert!(!page.toggle_group(2));
        assert!(page.toggle_group(4));
        assert_eq!(page.row_at(5), Some(Child(3)));
        assert_eq!(page.next_row(Some(4), 1), Some(5));
        // Search removes the grouped block and its boundary together.
        page.query = "GPUCache".into();
        page.rebuild();
        assert!(!page.layout.rows.contains(&MergeDivider));
        assert_eq!(page.row_count(), 3);
        page.query.clear();
        page.filter = Filter::All;
        page.ordered_by = None;
        page.rebuild();
        // A single region (loose entries only) has no extra divider either.
        assert_eq!(page.group_count(), 0);
        assert!(!page.layout.rows.contains(&MergeDivider));
        assert_eq!(page.row_count(), page.visible.len());
    }
    #[test]
    fn collapsed_group_preserves_real_candidates_and_selection_through_search_and_sort() {
        let mut page = example();
        page.direct = page.entries.len();
        page.rebuild();
        let keep = KeepList::default();
        let mut basket = Basket::default();
        assert_eq!(page.row_count(), 2);
        let Some(TableRow::Group(id)) = page.row_at(0) else {
            panic!("aggregate must sort ahead of 40")
        };
        assert_eq!(page.result_group(id).unwrap().bytes, 60);
        assert_eq!(page.totals[&page.filter], 100);
        assert_eq!(page.visible.len(), 4);
        assert!(page.toggle_group(0));
        assert!(basket.is_empty());
        assert_eq!(page.row_count(), 5);
        assert_eq!(page.row_at(1), Some(TableRow::Child(2)));
        basket.toggle(&page.entries[2], &keep);
        assert!(page.toggle_group(0));
        assert_eq!((basket.len(), basket.bytes()), (1, 35));
        page.query = "GPUCache".into();
        page.rebuild();
        assert_eq!((page.group_count(), page.row_count()), (0, 3));
        assert_eq!(page.row_at(0), Some(TableRow::Entry(2)));
        page.query.clear();
        page.rebuild();
        page.publish_test_caches();
        page.batch_clean(&mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (4, 100));
        assert!(page.toggle_group(0));
        page.ascending = true;
        page.rebuild();
        assert_eq!(page.row_at(0), Some(TableRow::Group(4)));
        assert_eq!(page.row_at(1), Some(TableRow::Group(id)));
        assert_eq!(page.row_at(2), Some(TableRow::Child(3)));
        page.sort = Sort::Date;
        page.ascending = false;
        page.rebuild();
        assert_eq!(page.row_at(0), Some(TableRow::Group(4)));
        assert_eq!(page.row_at(1), Some(TableRow::Group(id)));
        assert_eq!(page.row_at(2), Some(TableRow::Child(2)));
        assert_eq!(page.row_count(), 5);
    }
    #[test]
    fn tool_caches_fold_across_labels_and_case_with_scattered_cache_sorted_by_total() {
        let mut page = example();
        let rows = [
            ("one/__pycache__", 6),
            ("two/__PyCache__", 3),
            ("three/ShaderCache", 100),
        ]
        .into_iter()
        .map(|(relative, size)| {
            let path = PathBuf::from("Q:/Studio").join(relative);
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (
                Entry {
                    name,
                    path,
                    size,
                    modified: Some(UNIX_EPOCH + Duration::from_secs(size)),
                    ..page.entries[1].clone()
                },
                Default::default(),
            )
        })
        .collect();
        page.apply(Update::Insights(rows));
        page.apply(Update::Done);
        page.direct = page.entries.len();
        assert_eq!(page.entries[5].kind, Kind::Dev);
        page.entries[6].kind = Kind::Cache;
        page.identified(page.entries[6].path.clone(), "Python 模块缓存".into());
        page.finish_batch();
        assert_eq!(page.group_count(), 3);
        assert_eq!(page.result_group(4).unwrap().bytes, 140);
        assert_eq!(page.result_group(5).unwrap().bytes, 9);
        assert_eq!(page.totals[&page.filter], 209);
        assert_eq!(
            page.layout.rows,
            [TableRow::Group(4), TableRow::Group(1), TableRow::Group(5),]
        );
        page.ascending = true;
        page.rebuild();
        assert_eq!(
            page.layout.rows,
            [TableRow::Group(5), TableRow::Group(1), TableRow::Group(4)]
        );
        assert!(page.toggle_group(0));
        assert_eq!(page.row_at(1), Some(TableRow::Child(6)));
        assert_eq!(page.row_at(3), Some(TableRow::Group(1)));
        for sort in [Sort::Kind, Sort::Name, Sort::Date] {
            page.sort = sort;
            page.rebuild();
            assert!(matches!(page.row_at(0), Some(TableRow::Group(_))));
            assert!(
                page.layout
                    .rows
                    .iter()
                    .all(|row| !matches!(row, TableRow::Entry(_)))
            );
            assert_eq!(page.row_count(), 5);
        }
        page.query = "__pycache__".into();
        page.rebuild();
        assert_eq!((page.group_count(), page.row_count()), (0, 2));
    }

    #[test]
    fn suggested_shards_stay_under_their_source_and_reveal_real_names() {
        let mut page = example();
        for (i, part) in [
            "Editor/4f",
            "Editor/b",
            "Player/4f",
            "Player/c",
            "Editor/assets",
            "Player/assets",
            "Editor/30",
            "Player/12",
        ]
        .into_iter()
        .enumerate()
        {
            let path = page.entries[0].path.join(part);
            page.entries.push(Entry {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                path,
                advice: Advice::Suggested,
                kind: Kind::Other,
                size: 10,
                ..page.entries[1].clone()
            });
            if i == 6 {
                page.entries[11].advice = Advice::Protected;
            }
            if i == 7 {
                page.entries[12].complete = false;
            }
        }
        page.direct = page.entries.len();
        page.filter = Filter::Advice(Advice::Suggested);
        page.ordered_by = None;
        page.rebuild();
        assert_eq!(page.group_count(), 3);
        for (id, source) in [(5, "Editor"), (7, "Player")] {
            let group = page.result_group(id).unwrap();
            assert_eq!(group.bytes, 20);
            assert_eq!(group.members.len(), 2);
            assert!(group.context.as_ref().unwrap().ends_with(source));
            assert_eq!(group.title, crate::tr!("短码与编号目录"));
            assert!(group.copies.is_none());
            let pos = page.visible.iter().position(|&i| i == id).unwrap();
            let row = page.reveal_row(pos).unwrap();
            assert_eq!(page.row_at(row), Some(TableRow::Child(id)));
        }
        assert_eq!(page.result_group(9).unwrap().members.len(), 2);
        assert!(page.result_group(9).unwrap().members.contains(&10));
        assert_eq!(
            location(Path::new("Q:/Users/PrivateName/Editor")).as_deref(),
            Some("Editor")
        );
        assert_eq!(
            location(Path::new("Q:/Editor/wxid_example/123456789/messages")).as_deref(),
            Some("Editor › messages")
        );
    }

    #[test]
    fn ordinary_suggestions_fold_by_partition_without_claiming_duplicate_content() {
        let mut page = example();
        let rows = [
            ("01/refs", 8),
            ("02/REFS", 16),
            ("03/refs", 32),
            ("01/2010-2024考研英语解析", 55),
            ("02/2010-2024考研英语解析", 20),
        ]
        .into_iter()
        .map(|(relative, size)| {
            let path = page.entries[0].path.join(relative);
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (
                Entry {
                    name,
                    path,
                    size,
                    ..page.entries[1].clone()
                },
                Default::default(),
            )
        })
        .collect();
        page.apply(Update::Insights(rows));
        page.apply(Update::Done);
        page.direct = page.entries.len();
        for (i, kind) in [
            (5, Kind::Media),
            (6, Kind::Docs),
            (7, Kind::Other),
            (8, Kind::Docs),
            (9, Kind::Docs),
        ] {
            page.decided(
                page.entries[i].path.clone(),
                crate::ai::Decision {
                    purpose: if i >= 8 {
                        "考研英语真题".into()
                    } else {
                        format!("资料 {i}")
                    },
                    kind: Some(kind),
                    advice: Some(if i == 7 {
                        Advice::Review
                    } else {
                        Advice::Suggested
                    }),
                    reason: "包含已整理的课程资料".into(),
                    impact: "整理前先核对是否仍在使用".into(),
                    ..Default::default()
                },
            );
        }
        page.filter = Filter::Advice(Advice::Suggested);
        page.finish_batch();
        assert_eq!(page.layout.rows, [TableRow::Group(8), TableRow::Group(5)]);
        let refs = page.result_group(5).unwrap();
        assert_eq!(refs.purpose, None);
        assert_eq!(
            page.result_group(8).unwrap().purpose.as_deref(),
            Some("考研英语真题")
        );
        assert_eq!(refs.members, [6, 5]);
        assert_eq!(refs.bytes, 24);
        assert!(refs.copies.is_none());
        assert_eq!(page.totals[&page.filter], 99);
        assert!(page.toggle_group(1));
        assert_eq!(page.row_at(2), Some(TableRow::Child(6)));
        assert_eq!(page.purpose(6).unwrap().0, "资料 6");
        // A direct row has no relative parent label (deep rows keep
        // theirs; see the search assertions in the scope/rollup tests).
        assert_eq!(page.relative_parent(6), None);
        page.query = "refs".into();
        page.rebuild();
        assert_eq!((page.group_count(), page.row_count()), (0, 2));
    }

    #[test]
    fn same_name_folding_covers_green_and_orange_without_merging_unrelated() {
        let mib = 1024 * 1024u64;
        let folder = |path: &str, size: u64, advice: Advice, kind: Kind| {
            let path = PathBuf::from(path);
            Entry {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                path,
                is_dir: true,
                complete: true,
                size,
                modified: Some(UNIX_EPOCH),
                kind,
                advice,
            }
        };
        let rows = vec![
            folder(
                "Q:/Users/u/npm-cache",
                200 * mib,
                Advice::Clean,
                Kind::Cache,
            ),
            folder(
                "Q:/Users/u/.lody/npm-cache",
                150 * mib,
                Advice::Clean,
                Kind::Dev,
            ),
            folder("Q:/Code/Crashpad", 120 * mib, Advice::Clean, Kind::Cache),
            folder("Q:/DSH/Crashpad", 100 * mib, Advice::Clean, Kind::Cache),
            folder("Q:/dl/setup.exe", 5 * mib, Advice::Clean, Kind::Cache),
            folder(
                "Q:/Riot Client/Cache",
                200 * mib,
                Advice::Suggested,
                Kind::Cache,
            ),
            folder(
                "Q:/r2modman/Cache",
                190 * mib,
                Advice::Suggested,
                Kind::Cache,
            ),
            folder("Q:/ACLOS/Cache", 166 * mib, Advice::Suggested, Kind::Cache),
            folder(
                "Q:/ProgramData/Thunder/XLLiveUD/Download",
                224 * mib,
                Advice::Suggested,
                Kind::Installers,
            ),
            folder(
                "Q:/Temp/XLLiveUD/Download",
                224 * mib,
                Advice::Suggested,
                Kind::Installers,
            ),
        ];
        let mut page = Page::new(PathBuf::from("Q:/"));
        page.apply(Update::Listed(rows.clone()));
        page.apply(Update::Insights(
            rows.iter().map(|e| (e.clone(), Facts::default())).collect(),
        ));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page.identified(rows[5].path.clone(), "浏览器缓存数据".into());
        page.identified(rows[6].path.clone(), "浏览器缓存数据".into());
        page.identified(rows[7].path.clone(), "不明资源缓存".into());
        page.finish_batch();
        // Green: npm-cache and Crashpad fold across applications.
        page.filter = Filter::Advice(Advice::Clean);
        page.rebuild();
        let by_title = |page: &Page, name: &str| {
            (0..page.row_count()).find_map(|n| match page.row_at(n) {
                Some(TableRow::Group(id)) => {
                    let g = page.result_group(id).unwrap();
                    (g.title == name).then(|| {
                        (
                            g.members.clone(),
                            g.bytes,
                            g.context.clone(),
                            g.purpose.clone(),
                        )
                    })
                }
                _ => None,
            })
        };
        let (members, bytes, context, purpose) =
            by_title(&page, "npm-cache").expect("npm-cache group");
        assert_eq!(members.len(), 2);
        assert_eq!(bytes, 350 * mib);
        assert_eq!(context.as_deref(), Some("2 个来源"));
        assert_eq!(purpose.as_deref(), Some("npm 包下载缓存"));
        let (members, bytes, context, _) = by_title(&page, "Crashpad").expect("Crashpad group");
        assert_eq!(members.len(), 2);
        assert_eq!(bytes, 220 * mib);
        assert_eq!(context.as_deref(), Some("2 个来源"));
        // Orange: same-purpose Cache folds, different-purpose stays loose,
        // and same-parent Download folds with the unverified-size note.
        page.filter = Filter::Advice(Advice::Suggested);
        page.rebuild();
        let (members, _, _, purpose) = by_title(&page, "Cache").expect("generic Cache group");
        assert_eq!(members.len(), 2);
        assert_eq!(purpose.as_deref(), Some("浏览器缓存数据"));
        assert!(
            members
                .iter()
                .all(|&i| page.entries[i].path != rows[7].path)
        );
        let (members, bytes, context, _) = by_title(&page, "Download").expect("Download group");
        assert_eq!(members.len(), 2);
        assert_eq!(bytes, 448 * mib);
        let context = context.as_deref().unwrap_or("");
        assert!(context.contains("XLLiveUD"), "{context}");
        assert!(context.contains("大小相同，未验证内容"), "{context}");
        // Expanding a header selects nothing by itself.
        let basket = Basket::default();
        assert!(basket.is_empty());
        // Search falls back to real rows.
        page.query = "npm-cache".into();
        page.filter = Filter::Advice(Advice::Clean);
        page.rebuild();
        assert_eq!(page.group_count(), 0);
    }

    #[test]
    fn grouping_keeps_individual_labels_and_excludes_locked_or_incomplete_items() {
        let mut page = example();
        page.filter = Filter::Kind(Kind::Cache);
        page.entries[1].advice = Advice::Suggested;
        page.rebuild();
        assert_eq!(page.result_group(2).unwrap().members, [2, 3]);
        assert_eq!(page.result_group(1).unwrap().members, [1]);
        page.entries[1].advice = Advice::Protected;
        page.rebuild();
        assert_eq!(page.result_group(2).unwrap().members, [2, 3]);
        page.entries[2].complete = false;
        page.rebuild();
        assert!(page.layout.rows.contains(&TableRow::Entry(2)));
        assert!(
            page.layout
                .groups
                .values()
                .all(|group| group.members.iter().all(|&i| page.entries[i].complete))
        );
        page.entries[1].advice = Advice::Clean;
        page.entries[2].complete = true;
        page.rebuild();
        assert_eq!(page.group_count(), 2);
        page.imported.insert(
            page.entries[1].path.clone(),
            crate::legacy::Label {
                text: "不同的自定义用途".into(),
                source: crate::legacy::Source::User,
            },
        );
        page.rebuild();
        assert_eq!(page.result_group(1).unwrap().members, [2, 1, 3]);
        assert_eq!(page.purpose(1).unwrap().0, "不同的自定义用途");
        page.filter = Filter::All;
        page.rebuild();
        assert_eq!(page.row_count(), 1);
        assert_eq!(page.row_at(0), Some(TableRow::Entry(0)));
    }
    fn temp_page(root: &str) -> Page {
        let mut page = Page::new(PathBuf::from(root));
        let rows = [
            "git-0BQwTA",
            "git-27EFJQ",
            "git-2GcOoR",
            "git-config",
            "git-87AAaa",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Entry {
            path: page.path.join(name),
            name: name.into(),
            is_dir: i != 4,
            complete: true,
            size: [20, 30, 10, 35, 1][i],
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        })
        .collect();
        page.apply(Update::Listed(rows));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        // UI grouping tests use a synthetic Clean set; classification of
        // Codex temp repositories is covered by the rules tests.
        for entry in &mut page.entries {
            entry.advice = Advice::Clean;
        }
        page
    }
    fn build_facts(binaries: bool, project: bool) -> crate::insight::Facts {
        use std::ffi::OsStr;
        let mut facts = crate::insight::Facts::default();
        if binaries {
            let mut child = crate::insight::Facts::default();
            child.observe(OsStr::new("app.exe"), false, Some(UNIX_EPOCH));
            child.observe(OsStr::new("lib.dll"), false, Some(UNIX_EPOCH));
            facts.observe(OsStr::new("debug"), true, Some(UNIX_EPOCH));
            facts.absorb_newest(&child);
        } else {
            facts.observe(OsStr::new("app.js"), false, Some(UNIX_EPOCH));
        }
        if project {
            facts.mark_project_child();
        }
        facts
    }
    fn build_page(
        page_path: &str,
        listed: &[(&str, u64)],
        rows: &[(&str, u64, bool, bool)],
    ) -> Page {
        // rows: (path, size, descendant binaries, project child). The page
        // is the project folder itself, so build roots are direct rows.
        let folder = |s: &str, size: u64| {
            let path = PathBuf::from(s);
            Entry {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                path,
                is_dir: true,
                complete: true,
                size,
                modified: Some(UNIX_EPOCH),
                kind: Kind::Dev,
                advice: Advice::Review,
            }
        };
        let mut page = Page::new(PathBuf::from(page_path));
        page.apply(Update::Listed(
            listed.iter().map(|&(s, size)| folder(s, size)).collect(),
        ));
        page.apply(Update::Insights(
            rows.iter()
                .map(|&(s, size, binaries, project)| {
                    (folder(s, size), build_facts(binaries, project))
                })
                .collect(),
        ));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page
    }
    fn group_titles(page: &Page) -> Vec<String> {
        (0..page.row_count())
            .filter_map(|n| match page.row_at(n) {
                Some(TableRow::Group(id)) => Some(page.result_group(id).unwrap().title.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn project_build_outputs_fold_by_project_with_component_note() {
        let mib = 1024 * 1024u64;
        let mut page = build_page(
            "Q:/work/app",
            &[
                ("Q:/work/app/target", 300 * mib),
                ("Q:/work/app/dist", 50 * mib),
            ],
            &[
                ("Q:/work/app/target", 300 * mib, true, true),
                ("Q:/work/app/dist", 50 * mib, false, true),
            ],
        );
        page.filter = Filter::Advice(Advice::Review);
        page.rebuild();
        assert_eq!(page.group_count(), 1);
        let titles = group_titles(&page);
        assert_eq!(titles, ["app 的构建产物"]);
        let header =
            (0..page.row_count()).find(|&n| matches!(page.row_at(n), Some(TableRow::Group(_))));
        let group = page
            .result_group(match page.row_at(header.unwrap()).unwrap() {
                TableRow::Group(id) => id,
                _ => unreachable!(),
            })
            .unwrap();
        assert_eq!(group.bytes, 350 * mib);
        assert_eq!(group.members.len(), 2);
        // Descendant binaries are named in the purpose, not hidden.
        assert_eq!(group.purpose.as_deref(), Some("工程构建产物（含程序组件）"));
        assert!(page.toggle_group(header.unwrap()));
        // No loose rows: header + two children replace the two members.
        assert_eq!(page.row_count(), page.visible.len() + 1);
    }

    #[test]
    fn lone_project_builds_keep_project_titles_and_projects_never_merge() {
        let mib = 1024 * 1024u64;
        // Each project folder opened on its own: one folded build row per
        // project, titled by that project — projects never merge.
        let mut titles = Vec::new();
        for (project, size) in [("a", 300 * mib), ("b", 200 * mib)] {
            let target = format!("Q:/work/{project}/target");
            let mut page = build_page(
                &format!("Q:/work/{project}"),
                &[(&target, size)],
                &[(&target, size, false, true)],
            );
            page.filter = Filter::Advice(Advice::Review);
            page.rebuild();
            assert_eq!(page.group_count(), 1, "{project}");
            titles.extend(group_titles(&page));
        }
        titles.sort();
        assert_eq!(titles, ["a 的构建产物", "b 的构建产物"]);
    }

    #[test]
    fn orphan_target_without_project_marker_stays_a_loose_row() {
        let mib = 1024 * 1024u64;
        let mut page = build_page(
            "Q:/work/a",
            &[("Q:/work/a/target", 300 * mib)],
            &[("Q:/work/a/target", 300 * mib, false, false)],
        );
        page.filter = Filter::Advice(Advice::Suggested);
        page.rebuild();
        assert_eq!(page.group_count(), 0);
        assert_eq!(page.visible.len(), 1);
        assert_eq!(page.entries[page.visible[0]].name, "target");
    }

    #[test]
    fn codex_git_in_all_preserves_actual_rows_and_reveals_the_target_after_folding() {
        let mut page = temp_page("Q:/workspace/.codex/.tmp");
        assert_eq!(page.visible, [3, 1, 0, 2, 4]);
        assert_eq!(page.row_count(), 4);
        assert_eq!(page.row_at(2), Some(TableRow::MergeDivider));
        assert_eq!(page.row_at(3), Some(TableRow::Group(0)));
        assert_eq!(page.result_group(0).unwrap().bytes, 60);
        assert_eq!(page.totals[&Filter::All], 96);
        assert_eq!(page.reveal_row(0), Some(0));
        assert_eq!(page.reveal_row(4), Some(1));
        assert_eq!(page.row_count(), 4);
        assert_eq!(page.reveal_row(3), Some(6));
        assert_eq!(page.row_at(6), Some(TableRow::Child(2)));
        assert_eq!(page.reveal_row(1), Some(4));
        assert_eq!(page.row_at(4), Some(TableRow::Child(1)));
        assert_eq!(page.reveal_row(4), Some(1));
        page.query = "27EFJQ".into();
        page.rebuild();
        assert_eq!(page.row_count(), 1);
        assert_eq!(page.row_at(0), Some(TableRow::Entry(1)));
        page.query.clear();
        page.filter = Filter::Advice(Advice::Clean);
        page.rebuild();
        assert_eq!(page.group_count(), 2);
        page.entries[1].advice = Advice::Protected;
        page.filter = Filter::All;
        page.rebuild();
        assert_eq!(page.result_group(0).unwrap().members, [0, 2]);
        assert_eq!(page.row_count(), 7);
        assert!(page.layout.rows.contains(&TableRow::Entry(1)));
    }
    #[test]
    fn restore_view_after_revisit_or_eviction_uses_paths_not_old_indices() {
        let mut page = temp_page("Q:/workspace/.codex/.tmp");
        assert!(page.toggle_group(3));
        page.filter = Filter::Advice(Advice::Clean);
        page.sort = Sort::Name;
        page.ascending = true;
        page.rebuild();
        let original = page.view(-76.0);
        page.query = "27EFJQ".into();
        page.rebuild();
        let search = page.view(-12.0);
        let mut rows = page.entries.clone();
        rows.reverse();
        let mut restored = Page::new(page.path.clone());
        restored.apply(Update::Listed(rows));
        restored.apply(Update::Done);
        // Reopening a published scope restores its analysis gate before
        // the saved view (with its advice filter) is applied again.
        restored.mark_ai_analyzed();
        restored.restore_view(original);
        for entry in &mut restored.entries {
            entry.advice = Advice::Clean;
        }
        restored.rebuild();
        assert_eq!(restored.filter, Filter::Advice(Advice::Clean));
        assert_eq!(restored.sort, Sort::Name);
        assert!(restored.ascending);
        assert_eq!(restored.offset, -76.0);
        assert_eq!(restored.row_count(), 5);
        assert!(restored.layout.rows.contains(&TableRow::Child(4)));
        restored.restore_view(search);
        assert_eq!(restored.query, "27EFJQ");
        assert_eq!(restored.offset, -12.0);
        assert_eq!(restored.row_count(), 1);
        assert_eq!(restored.row_at(0), Some(TableRow::Entry(3)));
    }
    #[test]
    fn git_names_in_other_directories_remain_separate() {
        for root in [
            "Q:/workspace/.tmp",
            "Q:/.codex/worktrees",
            "Q:/.codex/.tmp/other",
        ] {
            let page = temp_page(root);
            assert_eq!(page.group_count(), 0);
            assert_eq!(page.row_count(), 5);
        }
    }
    #[test]
    fn only_verified_content_folds_and_variant_paths_survive_sort_and_search() {
        // The verified copies are direct rows of the page listing them
        // (the layer at which copies fold under the layered views); the
        // installed-game variant path stays absent and ineligible.
        let mut page = Page::new(PathBuf::from("Q:/Library"));
        let root = page.path.clone();
        let file = |dir: &str| Entry {
            path: root.join("Clips/Example").join(dir).join("recording.mp4"),
            name: "recording.mp4".into(),
            size: 9 * 1024 * 1024,
            complete: true,
            modified: None,
            is_dir: false,
            kind: Kind::Games,
            advice: Advice::Review,
        };
        let a = vec![file("Alpha/audio"), file("Beta/audio"), file("Gamma/audio")];
        let b = vec![file("Delta/audio"), file("Epsilon/audio")];
        let size = a[0].size;
        let mut listed = a.clone();
        listed.extend(b.iter().cloned());
        page.apply(Update::Listed(listed));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page.filter = Filter::Advice(Advice::Suggested);
        let mut installed = file("unused");
        installed.path = page.path.join("steamapps/common/Example/recording.mp4");
        page.apply_duplicates(
            &[vec![installed.clone(), a[0].clone()]],
            &KeepList::default(),
        );
        assert_eq!(page.group_count(), 0);
        assert_eq!(page.entries.len(), 5);
        let mut mixed = a.clone();
        mixed.push(installed.clone());
        page.apply_duplicates(&[mixed, b], &KeepList::default());
        assert!(!page.entries.iter().any(|e| e.path == installed.path));
        assert_eq!(page.group_count(), 2);
        let Some(TableRow::Group(id)) = page.row_at(0) else {
            panic!("largest group first")
        };
        let group = page.result_group(id).unwrap();
        assert_eq!(group.bytes, size * 3);
        let info = group.copies.as_ref().unwrap();
        assert_eq!(info.context.as_deref(), Some("Example"));
        assert_eq!(
            Path::new(page.copy_location(id).unwrap()),
            Path::new("Alpha/audio")
        );
        assert!(page.toggle_group(0));
        page.ascending = true;
        page.rebuild();
        assert!(page.result_group(id).unwrap().expanded);
        page.query = "Gamma".into();
        page.rebuild();
        assert_eq!(page.group_count(), 0);
        let Some(TableRow::Entry(index)) = page.row_at(0) else {
            panic!("individual match")
        };
        assert_eq!(page.entries[index].path, a[2].path);
        page.query.clear();
        page.filter = Filter::All;
        page.rebuild();
        assert_eq!(page.row_count(), 5);
        assert!(page.copy_location(id).is_none());
    }
    #[test]
    fn two_direct_renamed_copies_keep_both_names_and_real_paths() {
        let mut page = Page::new(PathBuf::from("Q:/Library"));
        let files: Vec<_> = ["photo.png", "saved.png"]
            .into_iter()
            .map(|name| Entry {
                path: page.path.join(name),
                name: name.into(),
                complete: true,
                modified: None,
                size: 10 * 1024 * 1024,
                is_dir: false,
                kind: Kind::Media,
                advice: Advice::Review,
            })
            .collect();
        page.apply(Update::Listed(files.clone()));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page.filter = Filter::Advice(Advice::Suggested);
        page.apply_duplicates(&[files], &KeepList::default());
        assert_eq!(page.row_count(), 1);
        assert_eq!(page.copy_location(0), Some("photo.png"));
        assert_eq!(page.copy_location(1), Some("saved.png"));
        assert_eq!(page.reveal_row(1), Some(2));
        assert_eq!(
            page.row_at(2).and_then(TableRow::entry),
            Some(page.visible[1])
        );
    }

    #[test]
    fn numbered_chapters_form_one_series_group_in_natural_order() {
        use TableRow::{Entry as Row, Group, MergeDivider};
        let mut page = example();
        page.entries[0].size = 100_000 * MIB;
        // Scrambled insertion order; chapters are far above the ordinary
        // media grouping threshold, which must not suppress the series.
        let chapters = [
            "SecurityPlus/03 - 课程总结 Summary",
            "SecurityPlus/01 - 课程介绍 Introduction",
            "SecurityPlus/02 - 课程核心 Core",
        ];
        let mut rows: Vec<_> = chapters
            .iter()
            .map(|relative| {
                let path = page.entries[0].path.join(relative);
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (
                    Entry {
                        name,
                        path,
                        size: 600 * MIB,
                        ..page.entries[1].clone()
                    },
                    Default::default(),
                )
            })
            .collect();
        // One loose large item, one sparse-numbered set and one single
        // numbered folder: none of those may join (or form) the series.
        for relative in [
            "Editor",
            "Sparse/01 - Alpha",
            "Sparse/07 - Beta",
            "Sparse/23 - Gamma",
            "Solo/99 - Only",
        ] {
            let path = page.entries[0].path.join(relative);
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            rows.push((
                Entry {
                    name,
                    path,
                    size: 600 * MIB,
                    ..page.entries[1].clone()
                },
                Default::default(),
            ));
        }
        let first_new = page.entries.len();
        page.apply(Update::Insights(rows));
        page.apply(Update::Done);
        for entry in &mut page.entries[first_new..] {
            entry.kind = Kind::Media;
            entry.advice = Advice::Suggested;
        }
        // The chapters are direct rows of the course folder page; this
        // listing stands in for that page so series folding is exercised
        // at the same layer where it now applies.
        page.direct = page.entries.len();
        // A Clean/Suggested Studio would mask-cover its descendants; the
        // course container itself is only being browsed here.
        page.entries[0].advice = Advice::Review;
        page.filter = Filter::Advice(Advice::Suggested);
        page.ordered_by = None;
        page.rebuild();
        assert_eq!(page.group_count(), 1);
        let Some(Group(id)) = page.layout.rows.last().copied() else {
            panic!("series group sorts after loose rows");
        };
        let group = page.result_group(id).unwrap();
        assert_eq!(group.title, "SecurityPlus");
        assert_eq!(group.purpose.as_deref(), Some("课程章节"));
        assert_eq!(group.bytes, 1800 * MIB);
        let numbers: Vec<u32> = group
            .members
            .iter()
            .map(|&i| series_number(&page.entries[i].name).unwrap())
            .collect();
        assert_eq!(numbers, [1, 2, 3]);
        // Loose rows come first, then the divider, then the one group.
        assert!(matches!(page.layout.rows[0], Row(_)));
        assert!(page.layout.rows.contains(&MergeDivider));
        assert_eq!(*page.layout.rows.last().unwrap(), Group(id));
        // The parent folder and unrelated numbered folders are not members
        // and are never batch-selected through the virtual group.
        assert!(!group.members.contains(&0));
        let mut basket = Basket::default();
        assert!(page.toggle_group(page.row_count() - 1));
        assert!(basket.is_empty());
        page.batch_clean(&mut basket, &KeepList::default());
        // Suggested chapters are never batch-selected, and expanding the
        // virtual group selected nothing by itself.
        assert!(basket.is_empty());
        // Search still exposes the original chapter rows.
        page.query = "Introduction".into();
        page.rebuild();
        assert_eq!(page.group_count(), 0);
        assert_eq!(page.row_count(), 1);
    }
}
