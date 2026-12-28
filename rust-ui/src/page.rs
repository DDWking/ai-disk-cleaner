use crate::model::{Advice, Entry, Kind};
use crate::scan::{Stats, Update};
use crate::{
    ai::Decision,
    insight::{self, Facts},
    keep::KeepList,
    legacy::{Label, Labels, Source},
    model, tr,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
};
mod groups;
pub use groups::{CopyInfo, ResultGroup, TableRow};
mod rollup;
mod scope;
pub use rollup::SuggestionHistory;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Filter {
    #[default]
    All,
    Advice(Advice),
    Kind(Kind),
    Both(Advice, Kind),
}
impl Filter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("全部"),
            Self::Kind(k) => k.label(),
            Self::Advice(a) => a.label(),
            Self::Both(a, _) => a.label(),
        }
    }
    pub fn active(self, tab: Self) -> bool {
        match self {
            Self::Both(a, k) => tab == Self::Advice(a) || tab == Self::Kind(k),
            _ => self == tab,
        }
    }
    pub fn toggle(self, tab: Self) -> Self {
        match (self, tab) {
            (_, Self::All) => Self::All,
            (Self::Both(a, k), Self::Advice(next)) => {
                if next == a {
                    Self::Kind(k)
                } else {
                    Self::Both(next, k)
                }
            }
            (Self::Both(a, k), Self::Kind(next)) => {
                if next == k {
                    Self::Advice(a)
                } else {
                    Self::Both(a, next)
                }
            }
            (Self::Kind(k), Self::Advice(a)) | (Self::Advice(a), Self::Kind(k)) => Self::Both(a, k),
            _ if self == tab => Self::All,
            _ => tab,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    Name,
    Kind,
    Date,
    #[default]
    Size,
}
/// Where a row's displayed cleanup tier actually came from. Recorded by
/// `refresh_decisions` at merge time so the detail pane can tell a tier
/// the local rules produced (revealed when the analyzed gate opens) from
/// one the model really decided, one a hard local protection kept, and
/// one an unfinished analysis left at its local value. This classifies
/// the cleanup tier only; the purpose label alongside it has its own
/// source (see `purpose`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AdviceSource {
    /// No complete model decision touched the tier: the local rule tier
    /// (shown after analysis publishes, or for manual selection before).
    #[default]
    Local,
    /// A complete model decision agreed with the local tier.
    AiConfirmed,
    /// A complete model decision moved the tier (up or down).
    AiReclassified,
    /// The model chose Clean for a row with no local regenerable
    /// signature; the local cap holds the tier at Suggested.
    AiCapped,
    /// Hard local protection (local rules / keep list / library guard):
    /// the tier never takes model advice.
    Protected,
    /// The published run left this object unfinished (failed, invalid,
    /// not started, or purpose-only); the tier is still the local one.
    Pending,
    /// A manual (user) label keeps priority; AI never reclassifies it.
    Manual,
}

impl AdviceSource {
    pub fn label(self) -> &'static str {
        match self {
            AdviceSource::Local => tr!("本地规则"),
            AdviceSource::AiConfirmed => tr!("AI 与本地一致"),
            AdviceSource::AiReclassified => tr!("AI 改判"),
            AdviceSource::AiCapped => tr!("AI 改判 · 本地封顶"),
            AdviceSource::Protected => tr!("安全限制（本地保护）"),
            AdviceSource::Pending => tr!("未完成（本地规则）"),
            AdviceSource::Manual => tr!("手动标注"),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Loading,
    Unscanned,
    Measuring,
    Analyzing,
    Ready,
    Stopped,
    Error(String),
}

#[derive(Clone)]
struct Duplicate {
    group: usize,
    copies: usize,
    previous: Advice,
    reason: String,
}

/// One visit, independent of the page cache and its live scan results.
#[derive(Clone)]
pub struct View {
    pub path: PathBuf,
    filter: Filter,
    sort: Sort,
    ascending: bool,
    query: String,
    offset: f32,
    open: std::collections::HashSet<PathBuf>,
}

#[derive(Default)]
pub struct Page {
    purposes: HashMap<PathBuf, Decision>,
    /// Published decision for this page's own root folder, when the root
    /// itself was a candidate in the published run. It is evidence for
    /// in-place file details only; it is never a row decision and never
    /// grants a file a cleanup tier.
    root_evidence: Option<Decision>,
    /// True only after an explicit AI analysis run published complete
    /// results for a scope covering this page. Local advice views,
    /// totals and inside-hints are available regardless; this flag
    /// gates only AI-sourced surfaces: AI purpose labels, model
    /// basis/impact detail, and per-row source labels beyond the
    /// honest "local rule (not yet analyzed)" fallback.
    ai_analyzed: bool,
    /// Objects in the analyzed scope whose AI result is missing, invalid,
    /// failed or not started. They stay marked retryable and a local
    /// Clean tier is demoted to Review so failure never reads as cleanable.
    pending_ai: HashSet<PathBuf>,
    direct: usize,
    facts: HashMap<usize, Facts>,
    identities: HashMap<PathBuf, crate::identity::Role>,
    parents: HashMap<usize, usize>,
    directory_hints: HashMap<PathBuf, crate::scan::FolderHint>,
    inside: HashMap<usize, scope::Inside>,
    scope_only: HashSet<usize>,
    /// Per-row residual bytes attributed to its own advice tier: the
    /// row's contribution to that tier's total after descendants claim
    /// theirs. Whole directory size and this contribution differ when
    /// a folder contains subitems of another category.
    residuals: Vec<u64>,
    /// Scope-wide advice totals independent of the active filter/search,
    /// used by overview so a hidden Files kind facet or query can never
    /// make a nonzero cleanup category look empty.
    scope_advice: HashMap<Advice, u64>,
    rollup: rollup::Rollup,
    // Some(empty) means this page has already completed a check with no hits.
    duplicates: Option<HashMap<usize, Duplicate>>,
    indexed_len: usize,
    before_ai: HashMap<usize, (Kind, Advice)>,
    /// Tier source recorded by the latest `refresh_decisions` merge for
    /// the rows it touched; untouched rows derive theirs in
    /// `advice_source` (manual / protected / local).
    advice_sources: HashMap<usize, AdviceSource>,
    changed_decisions: bool,
    legacy: Labels,
    imported: HashMap<PathBuf, Label>,
    pub path: PathBuf,
    pub entries: Vec<Entry>,
    pub visible: Vec<usize>,
    layout: groups::Layout,
    order: Vec<usize>,
    ordered_by: Option<(Sort, bool)>,
    pub filter: Filter,
    pub totals: HashMap<Filter, u64>,
    pub sort: Sort,
    pub ascending: bool,
    pub query: String,
    pub status: Status,
    pub visited: u64,
    pub skipped: u64,
    /// Most Clean/Suggested/Review hints carried by any visible row
    /// (0..=3), recorded by `project`. The list row height follows it:
    /// three stacked hints need a taller uniform row, and `uniform_list`
    /// only tolerates one row height per render.
    max_hints: u8,
    pub stats: Stats,
    pub offset: f32,
    pub measured: BTreeSet<usize>,
    needs_rebuild: bool,
    hints: HashMap<usize, String>,
    notes: HashMap<usize, String>,
    previous: HashMap<PathBuf, u64>,
    growth: Vec<(usize, u64)>,
}
impl Page {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }
    pub fn sample(&self) -> bool {
        self.path.as_os_str().is_empty()
    }
    fn match_labels(&mut self, keep: &KeepList) {
        self.imported.clear();
        if self.sample() || self.legacy.is_empty() {
            return;
        }
        for entry in &self.entries {
            if let Some(label) = self.legacy.find(entry, keep) {
                if label.source != Source::User && self.purposes.contains_key(&entry.path) {
                    continue;
                }
                self.imported.insert(entry.path.clone(), label.clone());
            }
        }
    }
    /// Every row carrying collected subtree facts, in entry order. A
    /// whole-drive page hands these to the browser as the volume's shared
    /// findings, so a projected subfolder reuses the same scan's deep
    /// rows instead of collecting its subtree again.
    pub fn finding_rows(&self) -> Vec<(Entry, Facts)> {
        self.facts
            .iter()
            .filter(|(i, _)| **i < self.entries.len())
            .map(|(&i, facts)| (self.entries[i].clone(), *facts))
            .collect()
    }
    pub fn direct_counts(&self, i: usize) -> Option<(u16, u16)> {
        self.facts.get(&i).map(Facts::direct_counts)
    }
    pub fn python_env_owner(&self, i: usize) -> Option<&str> {
        let path = &self.entries.get(i)?.path;
        if self.identities.get(path)?.python_env() && self.manual_purpose(i).is_none() {
            return model::python_app(path);
        }
        None
    }
    pub fn purpose(&self, i: usize) -> Option<(&str, &'static str)> {
        if self.is_duplicate(i) {
            return Some((tr!("重复文件"), tr!("本地识别")));
        }
        if let Some(label) = self.shared_purpose(i) {
            return Some(label);
        }
        let entry = &self.entries[i];
        if !entry.is_dir
            && !self
                .imported
                .get(&entry.path)
                .is_some_and(|label| label.source == Source::User)
            && let Some(decision) = self.purposes.get(&entry.path).filter(|_| self.ai_analyzed)
        {
            return Some((decision.purpose.as_str(), tr!("AI 识别")));
        }
        if !entry.is_dir
            && entry
                .name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| model::download_marker(&ext.to_ascii_lowercase()))
        {
            return Some((tr!("未完成下载或续传标记"), tr!("本地识别")));
        }
        if !entry.is_dir && model::historical_installer(&entry.path, entry.modified, entry.size) {
            return Some((tr!("历史安装包"), tr!("本地识别")));
        }
        if !entry.is_dir
            && let Some((_, ext)) = entry.name.rsplit_once('.')
            && (ext.eq_ignore_ascii_case("bak") || ext.eq_ignore_ascii_case("old"))
        {
            return Some((tr!("备份或旧版本 · 建议保留"), tr!("本地识别")));
        }
        let path = &entry.path;
        let local = self.identities.get(path);
        if let Some(role) = local.filter(|r| r.specific())
            && self.manual_purpose(i).is_none()
        {
            return Some((role.label(), tr!("本地识别")));
        }
        if let Some(label) = self.imported.get(path) {
            return Some((&label.text, label.source.label()));
        }
        self.purposes
            .get(&self.entries[i].path)
            .filter(|_| self.ai_analyzed)
            .map(|d| (d.purpose.as_str(), tr!("AI 识别")))
            .or_else(|| local.map(|r| (r.label(), tr!("本地识别"))))
            .or_else(|| {
                (entry.is_dir && entry.size > 0 && model::python_env_name(entry.name.as_ref()))
                    .then(|| (tr!("可能是 Python 虚拟环境"), tr!("本地识别")))
            })
    }
    pub fn purpose_counts(&self) -> (usize, usize) {
        let ai = self
            .purposes
            .keys()
            .filter(|path| !self.imported.contains_key(*path))
            .count();
        (ai, self.imported.len())
    }
    pub fn manual_purpose(&self, i: usize) -> Option<&str> {
        self.imported
            .get(&self.entries.get(i)?.path)
            .filter(|label| label.source == Source::User)
            .map(|label| label.text.as_str())
    }
    pub fn replace_labels(&mut self, labels: Labels, keep: &KeepList) {
        self.legacy = labels;
        self.match_labels(keep);
        self.refresh_decisions();
        self.rebuild();
    }
    /// Local-only identities must not re-enter the recursive AI walk via the
    /// scan index even when they are absent from the current list of rows.
    pub fn manual_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.imported
            .iter()
            .filter_map(|(path, label)| (label.source == Source::User).then_some(path))
            .chain(self.identities.iter().filter_map(|(path, role)| {
                matches!(role, crate::identity::Role::Product(_)).then_some(path)
            }))
    }
    /// True once an explicit AI analysis covering this page published
    /// complete results. Cold starts and rescans start unanalyzed.
    pub fn ai_analyzed(&self) -> bool {
        self.ai_analyzed
    }
    pub fn ai_pending(&self, i: usize) -> bool {
        self.entries
            .get(i)
            .is_some_and(|e| self.pending_ai.contains(&e.path))
    }
    pub fn ai_pending_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| self.pending_ai.contains(&e.path))
            .count()
    }
    /// The real source of this row's displayed cleanup tier (see
    /// `AdviceSource`). Rows the merge never touched fall back to their
    /// plain local state: manual label, hard protection, or local rule.
    pub fn advice_source(&self, i: usize) -> AdviceSource {
        let Some(entry) = self.entries.get(i) else {
            return AdviceSource::Local;
        };
        if self
            .imported
            .get(&entry.path)
            .is_some_and(|label| label.source == Source::User)
        {
            return AdviceSource::Manual;
        }
        if let Some(source) = self.advice_sources.get(&i) {
            return *source;
        }
        if entry.advice == Advice::Protected {
            AdviceSource::Protected
        } else {
            AdviceSource::Local
        }
    }
    /// Display label for `advice_source`; before any analysis publishes,
    /// a local tier is honestly labelled as not-yet-analyzed rather than
    /// as a recommendation.
    pub fn advice_source_label(&self, i: usize) -> &'static str {
        let source = self.advice_source(i);
        if source == AdviceSource::Local && !self.ai_analyzed {
            return tr!("本地规则（尚未分析）");
        }
        source.label()
    }
    /// Open the advice views for this page's scope. Used when a published
    /// analysis covers the page but carries no row on it, and by tests
    /// that simulate an analyzed scope.
    pub fn mark_ai_analyzed(&mut self) {
        if !self.ai_analyzed {
            self.ai_analyzed = true;
            self.refresh_decisions();
            self.rebuild();
        }
    }
    /// Drop stored decisions for paths a newer published run left
    /// pending, so a stale complete result can never revive as fresh
    /// AI advice for an object that got no decision this time.
    pub fn forget_decisions(&mut self, paths: &std::collections::HashSet<PathBuf>) {
        let before = self.purposes.len();
        self.purposes.retain(|path, _| !paths.contains(path));
        if paths.contains(&self.path) {
            self.root_evidence = None;
        }
        if self.purposes.len() != before {
            self.changed_decisions = true;
        }
    }
    /// Record objects the latest published run did not complete
    /// (failed, invalid, not started, or purpose-only). They remain
    /// visible in All, marked retryable, never silently cleanable.
    pub fn set_ai_pending(&mut self, pending: HashSet<PathBuf>) {
        self.pending_ai = pending;
        self.refresh_decisions();
        self.rebuild();
    }
    /// Project decisions onto actual rows only. A cached page may contain
    /// nested findings while a later page shows the same paths directly.
    ///
    /// `publish` marks the page analyzed when at least one complete
    /// decision lands on its rows. Purpose-only (legacy) decisions are
    /// labels only and never open the advice views by themselves.
    pub fn apply_recognition(&mut self, decisions: &HashMap<PathBuf, Decision>, keep: &KeepList) {
        self.apply_recognition_scoped(decisions, keep, true);
    }
    pub fn apply_recognition_scoped(
        &mut self,
        decisions: &HashMap<PathBuf, Decision>,
        keep: &KeepList,
        publish: bool,
    ) {
        if self.status != Status::Ready || self.sample() {
            return;
        }
        if publish {
            let root_ok = decisions
                .get(&self.path)
                .is_some_and(|d| d.is_complete() && !d.purpose.trim().is_empty())
                && !keep.covers(&self.path)
                && !self
                    .imported
                    .get(&self.path)
                    .is_some_and(|label| label.source == Source::User)
                && !self.identities.get(&self.path).is_some_and(|r| {
                    r.python_env() || matches!(r, crate::identity::Role::Product(_))
                })
                && crate::model::library_guard(&self.path).is_none()
                && crate::model::classify(&self.path, true, None).1 != Advice::Protected;
            self.root_evidence = root_ok.then(|| decisions[&self.path].clone());
        }
        if decisions.is_empty() {
            return;
        }
        let mut any_complete = false;
        for entry in &self.entries {
            if !entry.complete {
                continue;
            }
            let Some(decision) = decisions.get(&entry.path) else {
                continue;
            };
            if decision.purpose.trim().is_empty() {
                continue;
            }
            if self
                .identities
                .get(&entry.path)
                .is_some_and(|r| r.python_env() || matches!(r, crate::identity::Role::Product(_)))
                || self.purposes.get(&entry.path) == Some(decision)
                || self
                    .imported
                    .get(&entry.path)
                    .is_some_and(|label| label.source == Source::User)
                || keep.covers(&entry.path)
            {
                continue;
            }
            self.imported.remove(&entry.path);
            self.purposes.insert(entry.path.clone(), decision.clone());
            self.changed_decisions = true;
            any_complete |= decision.is_complete();
        }
        if publish && any_complete {
            self.ai_analyzed = true;
        }
        self.finish_batch();
    }
    pub fn identified(&mut self, path: PathBuf, purpose: String) {
        self.decided(
            path,
            Decision {
                purpose,
                ..Default::default()
            },
        );
    }
    pub fn decided(&mut self, path: PathBuf, decision: Decision) {
        if self.identities.get(&path).is_some_and(|r| r.python_env())
            || self
                .imported
                .get(&path)
                .is_some_and(|label| label.source == Source::User)
        {
            return;
        }
        self.imported.remove(&path);
        self.ai_analyzed |= decision.is_complete();
        self.purposes.insert(path, decision);
        self.changed_decisions = true;
    }
    pub fn compare_with(&mut self, old: &Page) {
        if old.status == Status::Ready && old.path == self.path && !old.sample() {
            self.previous = old
                .entries
                .iter()
                .filter(|e| e.is_dir && e.complete)
                .map(|e| (e.path.clone(), e.size))
                .collect();
        }
    }
    pub fn growth(&self) -> &[(usize, u64)] {
        &self.growth
    }
    pub fn explanation(&self, i: usize) -> &str {
        let path = &self.entries[i].path;
        if self.identities.get(path).is_some_and(|r| r.python_env()) {
            return if model::python_app(path).is_some() {
                tr!(
                    "这里存放软件专用的 Python 解释器和第三方库。单独删除可能导致软件无法启动或部分功能失效。还在使用请保留，不再使用请通过应用管理卸载。"
                )
            } else {
                tr!(
                    "这里存放项目独立使用的 Python 解释器和第三方库。删除后项目可能无法运行，请先确认能按依赖清单重建环境。"
                )
            };
        }
        // Pre-analysis the detail shows the same local basis the tier
        // came from (structural hints, sibling notes, then the local
        // rule reason); the shelf label beside it says the tier is a
        // local rule not yet AI-verified, and the detail pane offers
        // the optional AI check separately. Hard-protection reasons
        // come from the same local reason text. AI basis/impact is
        // reached only through a published decision (`decision()`),
        // never through this local path.
        if self.mixed_folder(i) {
            return tr!(
                "内有需要保留的内容，不能整夹删除。请进入文件夹，单独核对可清理或建议整理的项目。"
            );
        }
        if self.browse_only(i) {
            return tr!("此文件夹仅部分子项符合当前筛选，不能整夹清理；请进入后逐项处理。");
        }
        self.duplicate(i)
            .map(|hit| hit.reason.as_str())
            .or_else(|| self.shared_reason(i))
            .or_else(|| self.hints.get(&i).map(String::as_str))
            .or_else(|| self.notes.get(&i).map(String::as_str))
            .unwrap_or_else(|| self.local(i).2)
    }
    fn sibling_hints(&mut self) {
        if self.sample() {
            return;
        }
        self.hints.clear();
        self.notes.clear();
        self.hints.extend(insight::version_hints(&self.entries));
        // Explain same-named Cache entries with their owning software and
        // concrete basis. This is display metadata only, never a new advice.
        for (i, e) in self.entries.iter().enumerate() {
            let name = e.name.to_ascii_lowercase();
            if !e.is_dir
                || !matches!(
                    name.as_str(),
                    "cache" | "caches" | "cache2" | "temp" | "tmp"
                )
                || matches!(e.advice, Advice::Protected)
                // Structural cache evidence already carries its own exact
                // reason; the generic name-only note would contradict a
                // Chromium Cache_Data layout or an Electron download cache.
                || self.facts.get(&i).is_some_and(|f| f.chromium_cache())
                || e.path.parent().and_then(|p| p.file_name()).is_some_and(|p| {
                    p.eq_ignore_ascii_case("electron")
                })
            {
                continue;
            }
            let mut owner = String::new();
            for ancestor in e.path.ancestors().skip(1) {
                if ancestor
                    .parent()
                    .and_then(std::path::Path::file_name)
                    .is_some_and(|s| s.eq_ignore_ascii_case("users"))
                {
                    continue;
                }
                let Some(part) = ancestor.file_name() else {
                    continue;
                };
                let lower = part.to_string_lossy().to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "appdata"
                        | "local"
                        | "locallow"
                        | "roaming"
                        | "users"
                        | "default"
                        | "profile"
                        | "user data"
                        | "cef"
                        | "cache"
                        | "caches"
                        | "temp"
                        | "tmp"
                ) || lower.starts_with("webapp")
                    || lower.starts_with("profile")
                    || lower.chars().all(|c| c.is_ascii_digit() || c == '.')
                {
                    continue;
                }
                let text = part.to_string_lossy();
                if text.chars().count() <= 32 {
                    owner = text.into_owned();
                    break;
                }
            }
            if !owner.is_empty() {
                self.notes.insert(
                    i,
                    tr!(
                        "位于「{}」内；同名 Cache 需要结合所属软件和内容确认。缓存与日志不能仅凭目录名当作可清理，请关闭程序后核对或在软件内清理。",
                        owner
                    ),
                );
            }
        }
        // Scope-independent: key by (parent, name) over direct and indexed
        // rows alike, so the same file earns the same hint on every page.
        let mut names: HashMap<(PathBuf, String), usize> = HashMap::new();
        for (i, e) in self.entries.iter().take(16_384).enumerate() {
            if e.size > 0
                && e.complete
                && e.advice != Advice::Protected
                && let Some(parent) = e.path.parent()
            {
                names.insert((parent.to_owned(), e.name.to_lowercase()), i);
            }
        }
        for ((parent, name), &i) in &names {
            let e = &self.entries[i];
            if !matches!(e.advice, Advice::Review | Advice::Suggested) {
                continue;
            }
            if e.is_dir {
                continue;
            }
            let Some((stem, ext)) = name.rsplit_once('.') else {
                continue;
            };
            if matches!(ext, "zip" | "7z" | "rar" | "tar")
                && names
                    .get(&(parent.clone(), stem.to_owned()))
                    .is_some_and(|&j| self.entries[j].is_dir)
            {
                self.hints.insert(
                    i,
                    tr!("同一位置有同名文件夹，请核对是否完整解压，保留唯一副本。").into(),
                );
            }
            if matches!(
                ext,
                "mp4" | "mkv" | "mov" | "avi" | "iso" | "zip" | "7z" | "rar" | "pdf"
            ) && let Some((base, suffix)) =
                stem.strip_suffix(')').and_then(|s| s.rsplit_once(" ("))
                && !base.is_empty()
                && suffix.parse::<u32>().is_ok_and(|n| n > 0)
                && let Some(&j) = names.get(&(parent.clone(), format!("{base}.{ext}")))
                && !self.entries[j].is_dir
                && self.entries[j].size == e.size
            {
                self.hints.insert(
                    i,
                    tr!(
                        "疑似「{}」的副本。仅名称和大小吻合，请先比较内容。",
                        self.entries[j].name
                    ),
                );
            }
        }
        // File name heuristics above have an independent budget. They must not
        // hide a growing directory merely because the drive has many files.
        self.growth.clear();
        // Hints are path-keyed evidence: apply them to indexed rows too, or
        // the same folder is Review on the drive page and Suggested on its
        // parent page. Project/source folders keep their project tier at
        // every scope (evidence-insufficient stays strict): a dependency
        // or growth hint never promotes a project folder.
        for (i, entry) in self.entries.iter().enumerate() {
            if !entry.is_dir || !entry.complete {
                continue;
            }
            let project = self
                .facts
                .get(&i)
                .is_some_and(|f| f.project() || f.has_sources());
            let review = matches!(entry.advice, Advice::Suggested | Advice::Review);
            if let Some(&old) = self.previous.get(&entry.path) {
                let diff = entry.size.saturating_sub(old);
                if diff >= 2 * 1024 * 1024 * 1024 {
                    self.growth.push((i, diff));
                    if review && !project {
                        let text = tr!(
                            "比上次扫描大了 {}，请检查最近新增的内容。",
                            model::bytes(diff)
                        );
                        self.hints
                            .entry(i)
                            .and_modify(|existing| {
                                existing.push(' ');
                                existing.push_str(&text);
                            })
                            .or_insert(text);
                    }
                }
            }
            if review
                && !project
                && let Some(hint) = self.directory_hints.get(&entry.path)
            {
                let text = hint.text();
                self.hints
                    .entry(i)
                    .and_modify(|existing| {
                        existing.push(' ');
                        existing.push_str(&text);
                    })
                    .or_insert(text);
            }
        }
        self.growth
            .sort_unstable_by_key(|&(i, diff)| (std::cmp::Reverse(diff), i));
        for &i in self.hints.keys() {
            if self
                .facts
                .get(&i)
                .is_some_and(|f| f.project() || f.has_sources())
            {
                continue;
            }
            let e = &mut self.entries[i];
            if e.complete && e.advice == Advice::Review {
                e.advice = Advice::Suggested;
            }
        }
    }
    /// Rebuilds cached localized text after a language switch. Safe to call repeatedly:
    /// hints are regenerated from the same evidence and entries already moved from
    /// Review to Suggested are not adjusted a second time.
    pub fn relocalize(&mut self) {
        if self.status != Status::Ready || self.sample() {
            return;
        }
        self.sibling_hints();
        if let Some(hits) = &mut self.duplicates {
            for hit in hits.values_mut() {
                hit.reason = tr!("第 {} 组 · 内容相同，共 {} 份", hit.group, hit.copies);
            }
        }
        self.refresh_decisions();
        self.rebuild();
    }
    pub fn view(&self, offset: f32) -> View {
        View {
            path: self.path.clone(),
            filter: self.filter,
            sort: self.sort,
            ascending: self.ascending,
            query: self.query.clone(),
            offset,
            open: self.layout.open.clone(),
        }
    }
    pub fn restore_view(&mut self, view: View) {
        debug_assert_eq!(self.path, view.path);
        self.offset = view.offset;
        // Most back navigations reuse an unchanged, already sorted page.
        if self.filter == view.filter
            && self.sort == view.sort
            && self.ascending == view.ascending
            && self.query == view.query
            && self.layout.open == view.open
        {
            return;
        }
        self.filter = view.filter;
        self.sort = view.sort;
        self.ascending = view.ascending;
        self.query = view.query;
        self.layout.open = view.open;
        self.rebuild();
    }
    pub fn for_history(self) -> Self {
        if matches!(self.status, Status::Ready | Status::Unscanned) {
            return self;
        }
        Self {
            path: self.path,
            filter: self.filter,
            sort: self.sort,
            ascending: self.ascending,
            query: self.query,
            offset: self.offset,
            ..Default::default()
        }
    }
    pub fn busy(&self) -> bool {
        matches!(
            self.status,
            Status::Loading | Status::Measuring | Status::Analyzing
        )
    }
    pub fn refresh_protection(&mut self, keep: &KeepList) {
        self.clear_shared();
        self.clear_duplicates();
        self.purposes.retain(|path, _| !keep.covers(path));
        if keep.covers(&self.path) {
            self.root_evidence = None;
        }
        if self.sample() {
            return;
        }
        self.before_ai.clear();
        for i in 0..self.entries.len() {
            let (kind, advice, _) = self.local(i);
            let e = &mut self.entries[i];
            e.kind = kind;
            e.advice = if keep.covers(&e.path) {
                Advice::Protected
            } else {
                advice
            };
        }
        self.protect_parents();
        if self.status == Status::Ready {
            self.match_labels(keep);
            self.sibling_hints();
            self.refresh_decisions();
        }
        self.ordered_by = None;
        self.rebuild();
    }
    fn classify(e: &mut Entry, keep: &KeepList, component: bool) {
        let (kind, advice, _) = if component {
            model::component()
        } else {
            model::analyze(e)
        };
        e.kind = kind;
        e.advice = if !keep.paths().is_empty() && keep.covers(&e.path) {
            Advice::Protected
        } else {
            advice
        };
    }
    pub fn apply(&mut self, msg: Update) {
        self.apply_with_keep(msg, &KeepList::default());
    }
    pub fn finish_batch(&mut self) {
        if self.changed_decisions {
            self.refresh_decisions();
            self.needs_rebuild = true;
        }
        if self.needs_rebuild {
            self.rebuild();
        }
    }
    pub fn apply_with_keep(&mut self, msg: Update, keep: &KeepList) {
        match msg {
            Update::Listed(rows) => {
                // Rebuild clears generated rows, keeping restored expansion paths.
                self.rollup = Default::default();
                self.purposes.clear();
                self.root_evidence = None;
                self.ai_analyzed = false;
                self.pending_ai.clear();
                self.imported.clear();
                self.legacy = Labels::default();
                self.growth.clear();
                self.hints.clear();
                self.notes.clear();
                self.facts.clear();
                self.directory_hints.clear();
                self.identities.clear();
                self.parents.clear();
                self.duplicates = None;
                self.inside.clear();
                self.changed_decisions = false;
                self.direct = rows.len();
                self.indexed_len = self.direct;
                self.before_ai.clear();
                self.entries = rows;
                if !self.sample() {
                    for e in &mut self.entries {
                        Self::classify(e, keep, self.stats.inside_application);
                    }
                }
                self.ordered_by = None;
                self.measured.clear();
                self.status = Status::Measuring;
                self.rebuild();
            }
            Update::Size(i, n, complete) => {
                if self.sort == Sort::Size {
                    self.ordered_by = None;
                }
                let e = &mut self.entries[i];
                let old_kind = e.kind;
                self.needs_rebuild = true;
                e.size = n;
                e.complete = complete;
                Self::classify(e, keep, self.stats.inside_application);
                if old_kind != e.kind && self.sort == Sort::Kind {
                    self.ordered_by = None;
                }
                self.measured.insert(i);
            }
            Update::Progress(n, skipped) => {
                self.visited = n;
                self.skipped = skipped;
            }
            // Determinate stage progress is a launch-window concern; the
            // page itself only tracks visited/skipped above.
            Update::Work(..) => (),
            Update::Stats(stats) => self.stats = *stats,
            Update::Indexed(_) => (),
            Update::CapacityReady => self.status = Status::Analyzing,
            Update::Identities(roles) => self.identities.extend(roles),
            Update::Insights(rows) => self.merge_insights(rows, keep),
            Update::Previous(sizes) => {
                for (path, bytes) in sizes {
                    // F5 knows the exact page just viewed. Prefer that to an
                    // older disk snapshot if both hold the same path.
                    self.previous.entry(path).or_insert(bytes);
                }
            }
            Update::Suggestions(hints) => self.directory_hints.extend(hints),
            Update::Legacy(labels) => self.legacy = labels,
            Update::Done => {
                self.status = Status::Ready;
                self.match_labels(keep);
                self.sibling_hints();
                self.refresh_decisions();
                self.rebuild();
            }
            Update::Error(message) => self.status = Status::Error(message),
        }
    }
    pub fn rebuild(&mut self) {
        self.needs_rebuild = false;
        if self.ordered_by != Some((self.sort, self.ascending)) {
            self.sort_indices();
        }
        self.project();
        self.arrange_rows();
    }
    fn sort_indices(&mut self) {
        self.ordered_by = Some((self.sort, self.ascending));
        self.order.clear();
        self.order.extend(0..self.entries.len());
        self.order.sort_unstable_by(|&i, &j| {
            let a = &self.entries[i];
            let b = &self.entries[j];
            let order = match self.sort {
                Sort::Name => a.name.cmp(&b.name),
                Sort::Kind => a.kind.cmp(&b.kind),
                Sort::Date => a.modified.cmp(&b.modified),
                Sort::Size => a.size.cmp(&b.size),
            };
            (if self.ascending {
                order
            } else {
                order.reverse()
            })
            .then_with(|| a.name.cmp(&b.name))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restoring_automatic_purpose_reuses_the_current_recognition_and_preserves_selection() {
        let path = PathBuf::from(r"Q:\Studio");
        let mut page = Page::new(PathBuf::from(r"Q:\"));
        page.apply(Update::Listed(vec![Entry {
            path: path.clone(),
            name: "Studio".into(),
            is_dir: true,
            complete: true,
            size: 1024,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }]));
        page.apply(Update::Done);
        // Simulated published scope: AI purposes are visible only here.
        page.mark_ai_analyzed();
        let keep = KeepList::default();
        let mut basket = crate::basket::Basket::default();
        basket.toggle(&page.entries[0], &keep);
        assert!(basket.contains(&path));
        let totals = page.totals.clone();
        page.apply(Update::Identities(vec![(
            path.clone(),
            crate::identity::Role::Media,
        )]));
        assert_eq!(
            page.purpose(0).unwrap().0,
            crate::identity::Role::Media.label()
        );
        page.identified(path.clone(), "绘图资料".into());
        page.imported.insert(
            path.clone(),
            Label {
                text: "手绘原稿".into(),
                source: Source::User,
            },
        );
        assert_eq!(page.purpose(0).unwrap().0, "手绘原稿");
        assert_eq!(page.manual_purpose(0), Some("手绘原稿"));
        assert_eq!(page.purpose_counts(), (0, 1));
        assert!(page.manual_paths().any(|p| p == &path));
        page.identified(path.clone(), "过期回复".into());
        page.replace_labels(Labels::default(), &keep);
        assert_eq!(page.manual_purpose(0), None);
        assert_eq!(page.purpose(0), Some(("绘图资料", crate::tr!("AI 识别"))));
        assert_eq!(page.purpose_counts(), (1, 0));
        assert_eq!(page.totals, totals);
        assert!(basket.contains(&path));
    }
    #[test]
    fn background_decisions_only_attach_to_eligible_rows_in_the_matching_directory() {
        let root = PathBuf::from(r"Q:\Collections");
        let make = |name: &str| Entry {
            path: root.join(name),
            name: name.into(),
            is_dir: true,
            complete: true,
            size: 512,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let entries = ["studio-one", "studio-two", "studio-three", "studio-four"].map(make);
        let mut page = Page::new(root.clone());
        let mut updates: HashMap<_, _> = entries
            .iter()
            .map(|entry| {
                (
                    entry.path.clone(),
                    Decision {
                        purpose: "绘图资料".into(),
                        kind: Some(Kind::Docs),
                        ..Decision::default()
                    },
                )
            })
            .collect();
        updates.insert(
            PathBuf::from(r"R:\Collections\studio-one"),
            Decision::default(),
        );
        updates.insert(root.join("studio-one").join("nested"), Decision::default());
        let keep = KeepList::default();
        page.apply(Update::Listed(entries.into()));
        page.apply_recognition(&updates, &keep);
        assert_eq!(page.purpose_counts(), (0, 0));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page.entries[1].complete = false;
        page.entries[2].advice = Advice::Protected;
        page.imported.insert(
            root.join("studio-four"),
            Label {
                text: "手动标签".into(),
                source: Source::User,
            },
        );
        page.query = "no-matching-folder".to_owned();
        page.filter = Filter::Kind(Kind::Docs);
        page.rebuild();
        assert!(page.visible.is_empty());
        page.apply_recognition(&updates, &keep);
        // Protected rows also keep valid AI purposes while their advice remains locked.
        assert_eq!(page.purpose_counts(), (2, 1));
        assert_eq!(page.entries[2].advice, Advice::Protected);
        assert_eq!(page.purpose(2).unwrap().0, "绘图资料");
        assert_eq!(page.entries[0].kind, Kind::Docs);
        assert_eq!(page.manual_purpose(3), Some("手动标签"));
        page.query.clear();
        page.rebuild();
        assert_eq!(page.visible, vec![0]);
    }
    #[test]
    fn growth_requires_complete_pairs_and_keeps_protection_and_f5_priority() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        let entries = [
            ("first", 3u64 << 30),
            ("incomplete", 5 << 30),
            ("protected", 6 << 30),
            ("small", (3 << 30) - 1),
            ("new", 8 << 30),
            ("refreshed", 4 << 30),
        ]
        .into_iter()
        .map(|(name, size)| Entry {
            path: root.join(name),
            name: name.into(),
            is_dir: true,
            size,
            complete: name != "incomplete",
            kind: Kind::Other,
            advice: Advice::Review,
            modified: None,
        })
        .collect();
        page.apply(Update::Listed(entries));
        page.entries[2].advice = Advice::Protected;
        page.previous.insert(root.join("refreshed"), 3 << 30);
        page.apply(Update::Previous(
            ["first", "incomplete", "protected", "small", "refreshed"]
                .into_iter()
                .map(|n| (root.join(n), 1 << 30))
                .collect(),
        ));
        page.apply(Update::Done);
        assert_eq!(page.growth(), &[(2, 5 << 30), (0, 2 << 30)]);
        assert_eq!(page.entries[2].advice, Advice::Protected);
        assert!(!page.hints.contains_key(&2));
        page.relocalize();
        assert_eq!(page.growth().len(), 2);
    }
    #[test]
    fn metadata_hints_require_evidence_and_never_preselect() {
        let root = PathBuf::from(r"D:\Inbox");
        let mut page = Page::new(root.clone());
        let entries = [
            ("Movie.mp4", 10, false),
            ("Movie (1).MP4", 10, false),
            ("Movie (2).mp4", 9, false),
            ("tools.zip", 11, false),
            ("tools", 5, true),
            ("workspace", 3 << 30, true),
        ]
        .into_iter()
        .map(|(name, size, is_dir)| Entry {
            path: root.join(name),
            name: name.into(),
            is_dir,
            size,
            complete: true,
            kind: Kind::Other,
            advice: Advice::Review,
            modified: None,
        })
        .collect();
        page.previous.insert(root.join("workspace"), 1 << 30);
        page.apply(Update::Listed(entries));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page.filter = Filter::Advice(Advice::Suggested);
        page.rebuild();
        assert!(page.explanation(1).contains("疑似"));
        assert!(!page.hints.contains_key(&2));
        assert!(page.explanation(3).contains("解压"));
        assert!(page.explanation(5).contains("2 GB"));
        assert!(page.visible.contains(&1) && !page.visible.contains(&0));
        let sum: u64 = page.visible.iter().map(|&i| page.entries[i].size).sum();
        assert_eq!(page.totals[&page.filter], sum);
        let hints = page.hints.clone();
        let totals = page.totals.clone();
        let visible = page.visible.clone();
        let advice: Vec<_> = page.entries.iter().map(|e| e.advice).collect();
        page.relocalize();
        page.relocalize();
        assert_eq!(page.hints, hints);
        assert_eq!(page.totals, totals);
        assert_eq!(page.visible, visible);
        assert_eq!(
            page.entries.iter().map(|e| e.advice).collect::<Vec<_>>(),
            advice
        );
    }
    #[test]
    fn incomplete_history_retains_the_view_but_never_reuses_partial_measurements() {
        let page = Page {
            path: PathBuf::from("test"),
            filter: Filter::Advice(Advice::Review),
            sort: Sort::Name,
            ascending: true,
            query: "photos".into(),
            offset: -380.,
            status: Status::Stopped,
            visited: 61,
            ..Default::default()
        };
        let history = page.for_history();
        assert_eq!(history.status, Status::Loading);
        assert_eq!(history.visited, 0);
        assert_eq!(history.filter, Filter::Advice(Advice::Review));
        assert_eq!(history.offset, -380.);
        assert_eq!(history.query, "photos");
        assert!(history.ascending);
    }
    #[test]
    fn protected_rows_keep_ai_purpose_but_never_lower_protection() {
        let path = PathBuf::from(r"Q:\Studio\Game");
        let mut page = Page::new(PathBuf::from(r"Q:\Studio"));
        let entry = Entry {
            path: path.clone(),
            name: "Game".into(),
            is_dir: true,
            complete: true,
            size: 1024,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Protected,
        };
        page.apply(Update::Listed(vec![entry.clone()]));
        page.apply(Update::Done);
        page.entries[0].advice = Advice::Protected;
        let decision = Decision {
            purpose: "游戏创意工坊内容".into(),
            kind: Some(Kind::Games),
            advice: Some(Advice::Clean),
            reason: "缓存".into(),
            risk: "无".into(),
            ..Default::default()
        };
        page.apply_recognition(&[(path.clone(), decision)].into(), &KeepList::default());
        assert_eq!(page.entries[0].advice, Advice::Protected);
        assert_eq!(
            page.purpose(0).unwrap(),
            ("游戏创意工坊内容", tr!("AI 识别"))
        );
        assert_eq!(page.decision(0).unwrap().purpose, "游戏创意工坊内容");
    }

    #[test]
    fn selection_follows_identity_across_sort_and_is_never_implicit() {
        let mut page = Page::default();
        page.apply(Update::Listed(crate::scan::sample()));
        page.apply(Update::Done);
        let mut basket = crate::basket::Basket::default();
        let keep = KeepList::default();
        assert!(basket.is_empty());
        let i = page
            .entries
            .iter()
            .position(|e| e.advice != Advice::Protected && e.complete)
            .unwrap();
        basket.toggle(&page.entries[i], &keep);
        page.sort = Sort::Name;
        page.ascending = true;
        page.rebuild();
        assert!(
            page.visible
                .windows(2)
                .all(|w| page.entries[w[0]].name <= page.entries[w[1]].name)
        );
        page.query = page.entries[i].name.clone();
        page.rebuild();
        assert!(page.visible.contains(&i));
        assert_eq!(basket.bytes(), page.entries[i].size);
        basket.toggle(&page.entries[i], &keep);
        page.entries[i].advice = Advice::Protected;
        basket.toggle(&page.entries[i], &keep);
        assert_eq!(basket.bytes(), 0);
        assert!(basket.is_empty());
    }
}
