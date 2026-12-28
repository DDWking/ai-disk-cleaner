//! Scan -> explicit AI consent -> complete publication -> guide/plan flow state.
//!
//! This module owns only orchestration data:
//! - persisted per-scope automatic-analysis consent (an API key is never consent),
//! - the explicit cleanup-plan identity snapshot (only a user click adds to it;
//!   the manual `Basket` remains independent and is never overwritten),
//! - compact view data for the map/topbar/bottom decision bar.
//!
//! No file deletion, no preflight bypass, and no UI rendering live here.

use super::*;
use crate::proactive::{Tour, path_key, under_root};
use dashao_huo::basket::Basket;
use dashao_huo::model::Entry;
use dashao_huo::tr;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
};

const CONSENT_FILE: &str = "rust-auto-analysis.json";

fn config_dir() -> Option<PathBuf> {
    match env::var("DASHAOHUO_CONFIG_DIR") {
        Ok(dir) if !dir.trim().is_empty() => Some(PathBuf::from(dir.trim())),
        Err(env::VarError::NotUnicode(_)) => None,
        _ => env::var_os("APPDATA")
            .filter(|s| !s.is_empty())
            .map(|path| PathBuf::from(path).join("DashaoHuo")),
    }
}

/// Explicit per-scope authorization for automatic analysis. Only an explicit
/// user choice saves a scope; a configured key alone never enters this store.
#[derive(Debug, Default)]
pub(crate) struct ConsentStore {
    loaded: bool,
    scopes: BTreeSet<String>,
}

impl ConsentStore {
    fn load_from(dir: &Path) -> Self {
        let mut store = Self {
            loaded: true,
            scopes: BTreeSet::new(),
        };
        let Ok(text) = fs::read_to_string(dir.join(CONSENT_FILE)) else {
            return store;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            return store;
        };
        if let Some(rows) = value
            .get("auto_analysis_scopes")
            .and_then(serde_json::Value::as_array)
        {
            for row in rows {
                if let Some(text) = row.as_str() {
                    let key = path_key(Path::new(text));
                    if !key.is_empty() {
                        store.scopes.insert(key);
                    }
                }
            }
        }
        store
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        if let Some(dir) = config_dir() {
            let loaded = Self::load_from(&dir);
            *self = loaded;
        } else {
            self.loaded = true;
        }
    }

    pub(crate) fn authorized(&mut self, scope: &Path) -> bool {
        self.ensure_loaded();
        self.scopes.contains(&path_key(scope))
    }

    fn save_to(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let rows: Vec<&String> = self.scopes.iter().collect();
        let value = serde_json::json!({
            "version": 1,
            "auto_analysis_scopes": rows,
        });
        fs::write(
            dir.join(CONSENT_FILE),
            serde_json::to_vec_pretty(&value)
                .map_err(|error| std::io::Error::other(error.to_string()))?,
        )
    }

    pub(crate) fn authorize(&mut self, scope: &Path, persist: bool) -> Result<(), String> {
        self.ensure_loaded();
        let key = path_key(scope);
        if key.is_empty() {
            return Err(tr!("分析范围无效，无法授权").to_owned());
        }
        self.scopes.insert(key);
        if persist {
            let dir = config_dir().ok_or_else(|| tr!("找不到配置目录").to_owned())?;
            self.save_to(&dir)
                .map_err(|_| tr!("无法保存自动分析授权，请检查配置目录").to_owned())?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn authorize_in(&mut self, scope: &Path, dir: &Path) -> std::io::Result<()> {
        self.loaded = true;
        self.scopes.insert(path_key(scope));
        self.save_to(dir)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanDecision {
    Ignore,
    LocalOnly,
    AskConsent,
    RunAuto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConsentChoice {
    OneTime,
    Always,
    LocalOnly,
}

/// Which independent selection a preview/footer/action currently owns.
/// `Manual` is the file-browser basket; `Plan` is the guide's explicit-plan
/// identity snapshot. They are never merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SelectionSource {
    #[default]
    Manual,
    Plan,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub(crate) struct Takeover {
    pub target: Option<PathBuf>,
    pub scope: Option<PathBuf>,
    pub can_restore: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct IncompleteInfo {
    pub scope: PathBuf,
    pub pending: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum FlowStage {
    #[default]
    Idle,
    Scanning,
    AwaitingConsent,
    Analyzing,
    Incomplete,
    Guiding,
    Plan,
    Compare,
    Preview,
    Cleanup,
    Takeover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum FlowAction {
    ConsentOnce,
    ConsentAlways,
    ConsentLocal,
    RetryMissing,
    OpenAi,
    PauseAnalysis,
    ResumeFlow,
    Include,
    Keep,
    Later,
    Next,
    OpenPlan,
    PreviewSelection,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub(crate) struct FlowBar {
    pub title: String,
    pub detail: String,
    pub actions: Vec<FlowAction>,
    pub status: String,
    pub target: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub(crate) struct FileJumpView {
    pub path: PathBuf,
    pub return_to: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub(crate) struct FlowView {
    /// Current guide/file/map target path.
    pub target: Option<PathBuf>,
    /// Exact local scope of the current scan/analysis (never a silently
    /// promoted drive root for a subfolder).
    pub scope: Option<PathBuf>,
    pub stage: FlowStage,
    /// Paths currently highlighted in the explicit cleanup plan.
    pub plan_highlights: Vec<PathBuf>,
    /// Manual takeover snapshot: current target, scope, and whether the
    /// paused walk can be restored.
    pub takeover: Option<Takeover>,
    /// File/compare drill-down target and the map target to return to.
    pub file_jump: Option<FileJumpView>,
    /// Narrow bottom decision-bar data for the map/assembly renderer.
    pub bar: Option<FlowBar>,
    /// One-line status copy.
    pub status: String,
}

#[derive(Debug, Clone)]
struct PendingScan {
    scope: PathBuf,
    key: String,
    token: u64,
}

#[derive(Debug, Clone)]
struct ReturnTarget {
    page: PathBuf,
    target: PathBuf,
}

#[derive(Debug, Default)]
pub(crate) struct FlowState {
    consent: ConsentStore,
    token: u64,
    pending_scan: Option<PendingScan>,
    pending_consent: Option<PathBuf>,
    active_analysis: Option<PathBuf>,
    focus_blocked: bool,
    takeover: Option<Takeover>,
    return_target: Option<ReturnTarget>,
    last_target: Option<PathBuf>,
    last_scope: Option<PathBuf>,
    last_incomplete: Option<IncompleteInfo>,
    incomplete_authorized: bool,
    authorized_scope: Option<PathBuf>,
    status: Option<String>,
}

impl FlowState {
    pub(crate) fn begin_scan(&mut self, scope: &Path) {
        self.token = self.token.wrapping_add(1);
        let token = self.token;
        self.pending_consent = None;
        self.pending_scan = Some(PendingScan {
            scope: scope.to_path_buf(),
            key: path_key(scope),
            token,
        });
        self.last_scope = Some(scope.to_path_buf());
        self.last_incomplete = None;
        self.incomplete_authorized = false;
        self.authorized_scope = None;
        self.focus_blocked = false;
        self.return_target = None;
        self.status = Some(tr!("正在扫描当前范围…").to_owned());
    }

    pub(crate) fn cancel_pending(&mut self) {
        self.token = self.token.wrapping_add(1);
        self.pending_scan = None;
        self.pending_consent = None;
        self.last_incomplete = None;
        self.incomplete_authorized = false;
        self.authorized_scope = None;
    }

    pub(crate) fn take_scan_ready(
        &mut self,
        scope: &Path,
        configured: bool,
        stored_authorized: bool,
    ) -> ScanDecision {
        let key = path_key(scope);
        let Some(pending) = self.pending_scan.as_ref() else {
            return ScanDecision::Ignore;
        };
        if pending.key != key || pending.token != self.token || pending.scope.as_path() != scope {
            self.pending_scan = None;
            return ScanDecision::Ignore;
        }
        self.pending_scan = None;
        if !configured {
            self.pending_consent = None;
            self.status = Some(tr!("未配置 AI，已保持本地浏览").to_owned());
            return ScanDecision::LocalOnly;
        }
        if stored_authorized {
            self.authorized_scope = Some(scope.to_path_buf());
            self.status = Some(tr!("正在开始 AI 分析…").to_owned());
            return ScanDecision::RunAuto;
        }
        self.pending_consent = Some(scope.to_path_buf());
        self.status = Some(tr!("扫描完成：请选择是否分析此范围").to_owned());
        ScanDecision::AskConsent
    }

    pub(crate) fn authorized(&mut self, scope: &Path) -> bool {
        self.consent.authorized(scope)
    }

    pub(crate) fn authorize(&mut self, scope: &Path, persist: bool) -> Result<(), String> {
        self.consent.authorize(scope, persist)?;
        self.authorized_scope = Some(scope.to_path_buf());
        Ok(())
    }

    pub(crate) fn pending_consent(&self) -> Option<&Path> {
        self.pending_consent.as_deref()
    }

    #[cfg(all(test, feature = "automation"))]
    pub(crate) fn waiting_scan(&self) -> bool {
        self.pending_scan.is_some()
    }

    pub(crate) fn dismiss_consent(&mut self) {
        self.pending_consent = None;
        self.status = None;
    }

    pub(crate) fn mark_authorized_run(&mut self, scope: &Path) {
        self.authorized_scope = Some(scope.to_path_buf());
    }

    pub(crate) fn analysis_started(&mut self, scope: PathBuf) {
        self.pending_scan = None;
        self.pending_consent = None;
        self.focus_blocked = false;
        if !self
            .authorized_scope
            .as_deref()
            .is_some_and(|authorized| path_key(authorized) == path_key(&scope))
        {
            self.authorized_scope = None;
        }
        self.active_analysis = Some(scope.clone());
        self.last_scope = Some(scope);
        self.last_incomplete = None;
        self.incomplete_authorized = false;
        self.takeover = None;
        self.status = Some(tr!("正在分析，完成后会主动聚焦首组").to_owned());
    }

    pub(crate) fn analysis_start_failed(&mut self) {
        self.active_analysis = None;
        self.status = Some(tr!("无法开始分析，请查看 AI 面板").to_owned());
    }

    pub(crate) fn on_takeover(&mut self, target_hint: Option<PathBuf>) {
        if self.pending_scan.is_some() || self.pending_consent.is_some() {
            self.token = self.token.wrapping_add(1);
            self.pending_scan = None;
            self.pending_consent = None;
        }
        if self.active_analysis.is_some() {
            self.focus_blocked = true;
        }
        // A manual takeover invalidates an old unfinished retry task: it
        // must not reappear on another page or after returning later.
        self.last_incomplete = None;
        self.incomplete_authorized = false;
        self.authorized_scope = None;
        let target = target_hint.or_else(|| self.last_target.clone());
        let scope = self.last_scope.clone();
        if target.is_some() || scope.is_some() {
            self.takeover = Some(Takeover {
                target,
                scope,
                can_restore: true,
            });
        }
        self.status = Some(tr!("已接管，可继续带看恢复").to_owned());
    }

    pub(crate) fn resume(&mut self) {
        self.takeover = None;
        self.focus_blocked = false;
        self.status = None;
    }

    pub(crate) fn publication_may_focus(&mut self, scope: &Path) -> bool {
        let same = self
            .active_analysis
            .as_deref()
            .is_none_or(|active| path_key(active) == path_key(scope));
        let allowed = !self.focus_blocked && same;
        if allowed {
            self.active_analysis = None;
        }
        allowed
    }

    pub(crate) fn publication_settled(&mut self, scope: &Path, focus: bool) {
        let same_active = self
            .active_analysis
            .as_deref()
            .is_none_or(|active| path_key(active) == path_key(scope));
        if !same_active {
            // Another scope's analysis is active: an old A callback must not
            // clear its active/focus/status state.
            return;
        }
        if self.active_analysis.is_none()
            && !focus
            && self
                .last_scope
                .as_deref()
                .is_some_and(|last| path_key(last) != path_key(scope))
        {
            // A stale callback after a newer scope already settled must not
            // overwrite that scope's status/scope either.
            return;
        }
        self.active_analysis = None;
        self.focus_blocked = false;
        self.last_incomplete = None;
        self.incomplete_authorized = false;
        self.authorized_scope = None;
        self.last_scope = Some(scope.to_path_buf());
        self.status = Some(
            if focus {
                tr!("分析完成，已聚焦首组")
            } else {
                tr!("分析完成，保持当前页面")
            }
            .to_owned(),
        );
    }

    pub(crate) fn analysis_paused(&mut self, scope: &Path) {
        if self
            .active_analysis
            .as_deref()
            .is_none_or(|active| path_key(active) == path_key(scope))
        {
            self.active_analysis = None;
        }
        self.status = Some(tr!("已暂停分析，未发布本次结果").to_owned());
    }

    pub(crate) fn analysis_discarded(&mut self, scope: &Path) {
        if self
            .active_analysis
            .as_deref()
            .is_none_or(|active| path_key(active) == path_key(scope))
        {
            self.active_analysis = None;
        }
        self.last_incomplete = None;
        self.incomplete_authorized = false;
        self.authorized_scope = None;
        self.status = Some(tr!("已取消分析，未发布本次结果").to_owned());
    }

    pub(crate) fn analysis_incomplete(&mut self, scope: &Path, pending: usize, failed: usize) {
        if let Some(active) = self.active_analysis.as_deref() {
            if path_key(active) != path_key(scope) {
                // A stale callback for an older scope must never revive or
                // replace the current unfinished task.
                return;
            }
            self.active_analysis = None;
        }
        if self.focus_blocked {
            // Manual takeover during the run keeps its stale completion
            // from offering a retry that would retarget the old scope.
            self.last_incomplete = None;
            self.incomplete_authorized = false;
            return;
        }
        let authorized = self
            .authorized_scope
            .as_deref()
            .is_some_and(|authorized| path_key(authorized) == path_key(scope));
        self.incomplete_authorized = authorized;
        self.last_scope = Some(scope.to_path_buf());
        self.last_incomplete = Some(IncompleteInfo {
            scope: scope.to_path_buf(),
            pending,
            failed,
        });
        self.status = Some(tr!("分析未完整完成，可仅重试缺失项").to_owned());
    }

    #[allow(dead_code)]
    pub(crate) fn last_incomplete(&self) -> Option<&IncompleteInfo> {
        self.last_incomplete.as_ref()
    }

    #[allow(dead_code)]
    pub(crate) fn last_incomplete_scope(&self) -> Option<PathBuf> {
        self.last_incomplete
            .as_ref()
            .map(|incomplete| incomplete.scope.clone())
    }

    /// Shared UI/execution guard for the incomplete-retry action.
    ///
    /// The unfinished task is retryable only while:
    /// - the user still is on the same drive page (or inside that exact
    ///   analyzed scope; a parent or sibling page must not inherit it),
    /// - no newer scan/consent/analysis/takeover superseded it, and
    /// - the exact scope was explicitly authorized for this run.
    ///
    /// The returned scope is always the original unfinished scope; callers
    /// must never broaden it to a parent, drive root or fallback checkpoint.
    pub(crate) fn retryable_incomplete_for(&self, page: &Path) -> Option<&IncompleteInfo> {
        if self.pending_scan.is_some()
            || self.pending_consent.is_some()
            || self.active_analysis.is_some()
            || self.focus_blocked
            || self.takeover.is_some()
            || !self.incomplete_authorized
            || page.as_os_str().is_empty()
        {
            return None;
        }
        let info = self.last_incomplete.as_ref()?;
        if info.scope.as_os_str().is_empty() {
            return None;
        }
        if !self
            .last_scope
            .as_deref()
            .is_some_and(|scope| path_key(scope) == path_key(&info.scope))
        {
            return None;
        }
        if !self
            .authorized_scope
            .as_deref()
            .is_some_and(|scope| path_key(scope) == path_key(&info.scope))
        {
            return None;
        }
        if !under_root(&info.scope, page) {
            return None;
        }
        Some(info)
    }

    pub(crate) fn takeover(&self) -> Option<&Takeover> {
        self.takeover.as_ref()
    }

    pub(crate) fn remember_target(&mut self, target: Option<PathBuf>) {
        if target.is_some() {
            self.last_target = target;
        }
    }

    pub(crate) fn last_target(&self) -> Option<&PathBuf> {
        self.last_target.as_ref()
    }

    pub(crate) fn remember_return(&mut self, page: PathBuf, target: PathBuf) {
        self.return_target = Some(ReturnTarget { page, target });
    }

    pub(crate) fn return_target(&self) -> Option<PathBuf> {
        self.return_target
            .as_ref()
            .map(|target| target.target.clone())
    }

    pub(crate) fn take_return(&mut self) -> Option<(PathBuf, PathBuf)> {
        self.return_target
            .take()
            .map(|target| (target.page, target.target))
    }

    pub(crate) fn status_text(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub(crate) fn last_scope(&self) -> Option<&Path> {
        self.last_scope.as_deref()
    }
}

/// One explicit cleanup-plan snapshot for a drive/scope. Only user actions
/// (guide "add to plan" / undo through the tour) sync into it. It is separate
/// from the manual `Basket`; preview/execute aggregate the two through a
/// temporary basket snapshot so protections, duplicate conflicts and parent /
/// child rules stay identical to the existing formal preflight path.
#[derive(Debug, Default, Clone)]
pub(crate) struct ExplicitPlan {
    scopes: BTreeMap<String, PlanScope>,
}

#[derive(Debug, Clone)]
struct PlanScope {
    picks: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct PlanChange {
    pub changed: bool,
    pub added: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
}

fn same_identity(a: &Entry, b: &Entry) -> bool {
    a.is_dir == b.is_dir && a.size == b.size && a.complete == b.complete && a.modified == b.modified
}

impl ExplicitPlan {
    pub(crate) fn sync_from_tour(&mut self, drive: &Path, tour: &Tour) -> PlanChange {
        let scope_key = path_key(drive);
        let mut desired = BTreeMap::new();
        for (_, entry) in tour.plan_items() {
            if under_root(drive, &entry.path) {
                desired.insert(path_key(&entry.path), (*entry).clone());
            }
        }
        let previous = self
            .scopes
            .get(&scope_key)
            .map(|scope| scope.picks.clone())
            .unwrap_or_default();
        let added: Vec<PathBuf> = desired
            .iter()
            .filter(|(key, _)| !previous.contains_key(*key))
            .map(|(_, entry)| entry.path.clone())
            .collect();
        let removed: Vec<PathBuf> = previous
            .iter()
            .filter(|(key, _)| !desired.contains_key(*key))
            .map(|(_, entry)| entry.path.clone())
            .collect();
        let changed = !added.is_empty() || !removed.is_empty();
        if desired.is_empty() {
            self.scopes.remove(&scope_key);
        } else {
            self.scopes.insert(scope_key, PlanScope { picks: desired });
        }
        PlanChange {
            changed,
            added,
            removed,
        }
    }

    pub(crate) fn entries_for(&self, drive: &Path) -> Vec<Entry> {
        self.scopes
            .get(&path_key(drive))
            .map(|scope| scope.picks.values().cloned().collect())
            .unwrap_or_default()
    }

    #[allow(dead_code)]
    pub(crate) fn bytes_for(&self, drive: &Path) -> u64 {
        self.entries_for(drive)
            .iter()
            .fold(0u64, |total, entry| total.saturating_add(entry.size))
    }

    pub(crate) fn highlight_paths(&self, drive: &Path) -> Vec<PathBuf> {
        self.entries_for(drive)
            .into_iter()
            .map(|entry| entry.path)
            .collect()
    }

    pub(crate) fn contains(&self, path: &Path) -> bool {
        let key = path_key(path);
        self.scopes
            .values()
            .any(|scope| scope.picks.contains_key(&key))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.scopes.values().all(|scope| scope.picks.is_empty())
    }

    pub(crate) fn remove_path(&mut self, path: &Path) -> bool {
        let key = path_key(path);
        let mut changed = false;
        for scope in self.scopes.values_mut() {
            changed |= scope.picks.remove(&key).is_some();
        }
        self.scopes.retain(|_, scope| !scope.picks.is_empty());
        changed
    }

    pub(crate) fn invalidate_scope(&mut self, drive: &Path) -> Vec<PathBuf> {
        self.scopes
            .remove(&path_key(drive))
            .map(|scope| scope.picks.into_values().map(|entry| entry.path).collect())
            .unwrap_or_default()
    }

    pub(crate) fn invalidate_under(&mut self, path: &Path) -> Vec<PathBuf> {
        let mut removed = Vec::new();
        for scope in self.scopes.values_mut() {
            let stale: Vec<String> = scope
                .picks
                .iter()
                .filter(|(_, entry)| under_root(path, &entry.path))
                .map(|(key, _)| key.clone())
                .collect();
            for key in stale {
                if let Some(entry) = scope.picks.remove(&key) {
                    removed.push(entry.path);
                }
            }
        }
        self.scopes.retain(|_, scope| !scope.picks.is_empty());
        removed
    }

    pub(crate) fn prune_kept(&mut self, kept: &[PathBuf]) -> Vec<PathBuf> {
        if kept.is_empty() {
            return Vec::new();
        }
        let mut removed = Vec::new();
        for scope in self.scopes.values_mut() {
            let conflicts: Vec<String> = scope
                .picks
                .iter()
                .filter(|(_, entry)| {
                    kept.iter()
                        .any(|path| under_root(path, &entry.path) || under_root(&entry.path, path))
                })
                .map(|(key, _)| key.clone())
                .collect();
            for key in conflicts {
                if let Some(entry) = scope.picks.remove(&key) {
                    removed.push(entry.path);
                }
            }
        }
        self.scopes.retain(|_, scope| !scope.picks.is_empty());
        removed
    }

    pub(crate) fn prune_changed(&mut self, rows: &[Entry]) -> Vec<PathBuf> {
        if rows.is_empty() || self.is_empty() {
            return Vec::new();
        }
        let current: BTreeMap<String, &Entry> = rows
            .iter()
            .map(|entry| (path_key(&entry.path), entry))
            .collect();
        let mut removed = Vec::new();
        for scope in self.scopes.values_mut() {
            let stale: Vec<String> = scope
                .picks
                .iter()
                .filter_map(|(key, entry)| match current.get(key) {
                    Some(row) if !same_identity(entry, row) => Some(key.clone()),
                    _ => None,
                })
                .collect();
            for key in stale {
                if let Some(entry) = scope.picks.remove(&key) {
                    removed.push(entry.path);
                }
            }
        }
        self.scopes.retain(|_, scope| !scope.picks.is_empty());
        removed
    }
}

/// Preview/selection joins keep the explicit guide plan and the manual
/// file-browser basket completely separate. Each preview source builds its
/// own snapshot; neither source is ever mutated by the other's preview.
impl Browser {
    /// Which source the visible file-browsing/guide surface owns right now.
    pub(crate) fn view_selection_source(&self) -> SelectionSource {
        if self.product_view == ProductView::Overview
            && self.current_tour().is_some_and(|tour| !tour.paused)
        {
            SelectionSource::Plan
        } else {
            SelectionSource::Manual
        }
    }

    /// Source displayed by the footer/drawer. An open Preview keeps the
    /// source it was opened with until it closes.
    pub(crate) fn active_selection_source(&self) -> SelectionSource {
        if self.panel_target && self.panel == Some(Panel::Preview) {
            self.preview_source
        } else {
            self.view_selection_source()
        }
    }

    pub(crate) fn flow_selection_basket_for(&self, source: SelectionSource) -> Basket {
        match source {
            SelectionSource::Manual => self.basket.snapshot(),
            SelectionSource::Plan => {
                let extras = self
                    .current_drive_root()
                    .map(|drive| self.explicit_plan.entries_for(&drive))
                    .unwrap_or_default();
                self.basket.isolated_snapshot(&extras, self.keep.as_ref())
            }
        }
    }

    pub(crate) fn flow_selection_basket(&self) -> Basket {
        self.flow_selection_basket_for(self.active_selection_source())
    }

    pub(crate) fn flow_plan_suspended_conflicts(&self) -> Vec<Entry> {
        let selection = self.flow_selection_basket_for(SelectionSource::Plan);
        if selection.has_unresolved_conflict() {
            selection.conflicted_picks()
        } else {
            Vec::new()
        }
    }

    #[allow(dead_code)]
    pub(crate) fn flow_selection_entries(&self) -> Vec<Entry> {
        self.flow_selection_basket().entries().to_vec()
    }

    pub(crate) fn flow_selection_len(&self) -> usize {
        self.flow_selection_basket().len()
    }

    pub(crate) fn flow_selection_bytes(&self) -> u64 {
        self.flow_selection_basket().bytes()
    }

    pub(crate) fn flow_has_selection(&self) -> bool {
        self.flow_selection_len() > 0
    }

    /// Open the Preview panel bound to exactly one source and current drive.
    /// The UI button paths use this so a source switch replaces/reset any
    /// old preview instead of letting it submit against another selection.
    pub(crate) fn open_selection_preview(
        &mut self,
        source: SelectionSource,
        cx: &mut Context<Self>,
    ) {
        if self.cleanup.executing() {
            return;
        }
        self.preview_source_hint = Some(source);
        self.show(Some(Panel::Preview), cx);
    }

    pub(crate) fn flow_open_active_preview(&mut self, cx: &mut Context<Self>) {
        let source = self.view_selection_source();
        self.open_selection_preview(source, cx);
    }

    pub(crate) fn flow_remove_selection_item(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.cleanup.executing() {
            return;
        }
        let mut changed = false;
        match self.active_selection_source() {
            SelectionSource::Manual => {
                if self.basket.contains(path) {
                    self.basket.remove(path);
                    changed = true;
                }
            }
            SelectionSource::Plan => {
                let removed = self.explicit_plan.remove_path(path);
                let mut withdrawn = false;
                let synced = if let Some(drive) = self.current_drive_root() {
                    if let Some(tour) = self.tours.get_mut(&drive) {
                        withdrawn = tour.withdraw_from_plan(path);
                    }
                    if let Some(tour) = self.tours.get(&drive) {
                        // Re-syncing the whole plan is required for folded
                        // descendants: removing parent P un-folds the
                        // independently included child C, which must stay
                        // in the plan without any fresh page snapshot.
                        self.explicit_plan.sync_from_tour(&drive, tour)
                    } else {
                        PlanChange::default()
                    }
                } else {
                    PlanChange::default()
                };
                changed |= removed || withdrawn || synced.changed;
            }
        }
        if changed {
            self.selection_changed(cx);
            cx.notify();
        }
    }

    pub(crate) fn flow_clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.executing() {
            return;
        }
        let mut changed = false;
        match self.active_selection_source() {
            SelectionSource::Manual => {
                if !self.basket.is_empty() {
                    self.basket.clear();
                    changed = true;
                }
            }
            SelectionSource::Plan => {
                if let Some(drive) = self.current_drive_root() {
                    let removed = self.explicit_plan.invalidate_scope(&drive);
                    changed |= !removed.is_empty();
                    if let Some(tour) = self.tours.get_mut(&drive) {
                        // Clear every explicit plan decision in the Tour,
                        // including descendants hidden under an included
                        // parent, so a later sync/edit cannot resurrect
                        // the old child. Keep guards stay intact.
                        changed |= tour.clear_plan();
                    }
                    if let Some(tour) = self.tours.get(&drive) {
                        let synced = self.explicit_plan.sync_from_tour(&drive, tour);
                        changed |= synced.changed;
                    }
                }
            }
        }
        if changed {
            self.selection_changed(cx);
            cx.notify();
        }
    }

    #[cfg(all(test, feature = "automation"))]
    pub(crate) fn set_compare_open_for_test(&mut self, path: Option<PathBuf>) {
        self.visual.compare_open = path;
    }

    #[allow(dead_code)]
    pub(crate) fn flow_sync_plan(&mut self, cx: &mut Context<Self>) {
        let Some(drive) = self.current_drive_root() else {
            return;
        };
        let Some(tour) = self.tours.get(&drive) else {
            return;
        };
        let change = self.explicit_plan.sync_from_tour(&drive, tour);
        if change.changed {
            self.selection_changed(cx);
        }
        cx.notify();
    }

    pub(crate) fn flow_prune_plan_against_current(&mut self) -> bool {
        if self.explicit_plan.is_empty() {
            return false;
        }
        let rows: Vec<Entry> = self
            .page
            .entries
            .iter()
            .cloned()
            .chain(
                self.cache
                    .iter()
                    .flat_map(|page| page.entries.iter().cloned()),
            )
            .collect();
        !self.explicit_plan.prune_changed(&rows).is_empty()
    }

    pub(crate) fn flow_remember_jump(&mut self, target: PathBuf) {
        let page = self.page.path.clone();
        self.flow.remember_return(page, target);
    }

    pub(crate) fn flow_after_scan_ready(&mut self, scope: PathBuf, cx: &mut Context<Self>) {
        if !self.auto_account_ready() {
            // Startup active-account parse/install is still in flight: keep the
            // pending scan token untouched and decide as soon as Render has
            // installed the parsed account (no request, panel or focus change).
            self.ai_preload_account(cx);
            self.deferred_scan_ready = Some(scope);
            cx.notify();
            return;
        }
        let configured = self.ai_configured_for_auto(cx);
        let authorized = self.flow.authorized(&scope);
        match self.flow.take_scan_ready(&scope, configured, authorized) {
            ScanDecision::Ignore => {}
            ScanDecision::LocalOnly => {
                self.pending_analyze_root = None;
                self.notify_briefly(tr!("未配置 AI，已保持本地浏览").to_owned(), cx);
                cx.notify();
            }
            ScanDecision::AskConsent => {
                self.pending_analyze_root = None;
                self.notify_briefly(tr!("扫描完成：请选择是否分析此范围").to_owned(), cx);
                cx.notify();
            }
            ScanDecision::RunAuto => {
                self.pending_analyze_root = None;
                self.start_flow_analysis(scope, cx);
            }
        }
    }

    pub(crate) fn start_flow_analysis(&mut self, scope: PathBuf, cx: &mut Context<Self>) {
        if self.ai.busy() {
            self.flow.analysis_start_failed();
            return;
        }
        self.ai.whole_drive_armed = Some(scope.clone());
        self.ai.whole_drive_confirm = None;
        self.flow.mark_authorized_run(&scope);
        self.flow.analysis_started(scope.clone());
        self.identify_run(
            dashao_huo::ai::RunMode::New,
            dashao_huo::ai::Reuse::Allowed,
            Some(scope),
            cx,
        );
        if self.ai.active.is_none() {
            self.flow.analysis_start_failed();
            self.open_ai(None, cx);
        }
        cx.notify();
    }

    pub(crate) fn flow_consent_choice(&mut self, choice: ConsentChoice, cx: &mut Context<Self>) {
        let Some(scope) = self.flow.pending_consent().map(Path::to_path_buf) else {
            return;
        };
        match choice {
            ConsentChoice::LocalOnly => {
                self.flow.dismiss_consent();
                self.notify_briefly(tr!("已选择仅本地浏览，本次不会发送 AI 请求").to_owned(), cx);
                cx.notify();
            }
            ConsentChoice::OneTime => {
                self.flow.dismiss_consent();
                self.start_flow_analysis(scope, cx);
            }
            ConsentChoice::Always => match self.flow.authorize(&scope, true) {
                Ok(()) => {
                    self.flow.dismiss_consent();
                    self.start_flow_analysis(scope, cx);
                }
                Err(error) => {
                    self.notify_briefly(tr!("无法保存自动分析授权：{}", error), cx);
                }
            },
        }
    }

    pub(crate) fn flow_retry_missing(&mut self, cx: &mut Context<Self>) {
        if self.ai.busy() {
            return;
        }
        // Re-validate at the execution entry (the UI does the same check):
        // the old retry button must be a no-op after navigation, takeover or
        // rescan, and must never borrow a scope from origin/checkpoint/drive
        // root or promote a narrower folder to its parent.
        let Some(scope) = self
            .flow
            .retryable_incomplete_for(&self.page.path)
            .map(|info| info.scope.clone())
        else {
            return;
        };
        self.flow.mark_authorized_run(&scope);
        self.identify_run(
            dashao_huo::ai::RunMode::RetryFailed,
            dashao_huo::ai::Reuse::Allowed,
            Some(scope),
            cx,
        );
    }

    #[allow(dead_code)]
    pub(crate) fn flow_resume(&mut self, cx: &mut Context<Self>) {
        if let Some(drive) = self.current_drive_root()
            && let Some(tour) = self.tours.get_mut(&drive)
        {
            tour.paused = false;
            tour.finished = false;
        }
        self.flow.resume();
        // Clear the manual takeover focus/compare state so resuming returns
        // to the real tour target instead of leaving inspect=B selected.
        self.visual.reset();
        self.visual.restart_motion();
        self.close_question();
        self.product_view = ProductView::Overview;
        self.show(None, cx);
        self.navigation = motion::Reveal::new(0., 9.);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proactive::{Choice, build_tour};
    use dashao_huo::ai::Decision;
    use dashao_huo::keep::KeepList;
    use dashao_huo::model::{Advice, Kind};
    use dashao_huo::page::Page;
    use dashao_huo::scan::Update;
    use std::collections::HashMap;
    use std::time::{Duration, SystemTime};

    fn complete(purpose: &str, advice: Advice) -> Decision {
        Decision {
            purpose: purpose.into(),
            advice: Some(advice),
            reason: "依据".into(),
            impact: "影响".into(),
            ..Default::default()
        }
    }

    fn file_entry(path: &Path, size: u64, modified: Option<SystemTime>) -> Entry {
        Entry {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            path: path.to_path_buf(),
            is_dir: false,
            size,
            complete: true,
            modified,
            kind: Kind::Other,
            advice: Advice::Suggested,
        }
    }

    fn downloads_tour() -> (PathBuf, Tour, Entry, Entry, KeepList) {
        let root = PathBuf::from(r"Q:\Downloads");
        let modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(100));
        let archive = file_entry(&root.join("patch.zip"), 11 * 1024 * 1024, modified);
        let installer = file_entry(&root.join("setup.msi"), 17 * 1024 * 1024, modified);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![archive.clone(), installer.clone()]));
        page.apply(Update::Done);
        let keep = KeepList::default();
        let decisions = HashMap::from([
            (
                archive.path.clone(),
                complete("下载与安装包", Advice::Suggested),
            ),
            (
                installer.path.clone(),
                complete("下载与安装包", Advice::Suggested),
            ),
        ]);
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending(std::collections::HashSet::new());
        page.mark_ai_analyzed();
        let tour = build_tour(root.clone(), 7, &[&page]).expect("tour");
        (root, tour, archive, installer, keep)
    }

    #[core::prelude::v1::test]
    fn explicit_plan_only_contains_user_added_objects_and_keeps_zip_keep() {
        let (_root, mut tour, archive, installer, keep) = downloads_tour();
        assert!(
            tour.groups.iter().any(|group| {
                group.items.iter().any(|entry| entry.path == archive.path)
                    && group.items.iter().any(|entry| entry.path == installer.path)
            }),
            "one same-purpose group"
        );
        let drive = PathBuf::from(r"Q:\");
        let mut plan = ExplicitPlan::default();
        let mut basket = Basket::default();
        let unrelated = file_entry(&PathBuf::from(r"Q:\Other\manual.tmp"), 7, None);
        basket.toggle(&unrelated, &keep);
        assert!(basket.contains(&unrelated.path));

        // No default plan from Clean/Suggested publication.
        assert!(tour.plan_items().is_empty());
        assert!(plan.sync_from_tour(&drive, &tour).removed.is_empty());
        assert!(plan.entries_for(&drive).is_empty());

        tour.choose_item(&archive.path, Choice::Keep);
        assert!(plan.sync_from_tour(&drive, &tour).removed.is_empty());
        tour.choose_item(&installer.path, Choice::Include);
        let change = plan.sync_from_tour(&drive, &tour);
        assert!(change.changed);
        assert_eq!(change.added, vec![installer.path.clone()]);
        assert!(change.removed.is_empty());
        assert_eq!(plan.highlight_paths(&drive), vec![installer.path.clone()]);
        assert_eq!(plan.bytes_for(&drive), installer.size);

        // The guide plan preview only contains the explicitly added
        // installer; the unrelated manual pick never leaks into it and the
        // manual basket stays untouched.
        assert!(basket.contains(&unrelated.path));
        assert!(!basket.contains(&installer.path));
        let plan_preview = basket.isolated_snapshot(&plan.entries_for(&drive), &keep);
        let plan_paths: Vec<PathBuf> = plan_preview
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        assert_eq!(plan_paths, vec![installer.path.clone()]);
        assert_eq!(
            (plan_preview.len(), plan_preview.bytes()),
            (1, installer.size)
        );
        assert!(!plan_preview.contains(&unrelated.path));
        assert!(!plan_preview.contains(&archive.path));
        let manual_preview = basket.snapshot();
        let manual_paths: Vec<PathBuf> = manual_preview
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        assert_eq!(manual_paths, vec![unrelated.path.clone()]);
        assert_eq!(
            (manual_preview.len(), manual_preview.bytes()),
            (1, unrelated.size)
        );
        assert!(!manual_preview.contains(&installer.path));

        // Undo removes only the explicit plan item; manual checkout stays.
        assert!(tour.undo());
        let undo = plan.sync_from_tour(&drive, &tour);
        assert_eq!(undo.removed, vec![installer.path.clone()]);
        assert!(plan.entries_for(&drive).is_empty());
        assert!(basket.contains(&unrelated.path));
        assert_eq!((basket.len(), basket.bytes()), (1, 7));
    }

    #[core::prelude::v1::test]
    fn explicit_plan_is_scoped_per_drive_and_expires_on_identity_change() {
        let (root, mut tour, archive, installer, keep) = downloads_tour();
        let _ = keep;
        let file_key = tour
            .groups
            .iter()
            .find(|group| group.items.iter().any(|entry| entry.path == installer.path))
            .expect("installer group")
            .key
            .clone();
        tour.choose(&file_key, Choice::Include);
        let drive_q = PathBuf::from(r"Q:\");
        let drive_r = PathBuf::from(r"R:\");
        let mut plan = ExplicitPlan::default();
        plan.sync_from_tour(&drive_q, &tour);
        assert_eq!(plan.entries_for(&drive_q).len(), 2);
        assert!(plan.entries_for(&drive_r).is_empty());

        // Switching drives never merges another drive's plan into preview.
        let other =
            Basket::default().isolated_snapshot(&plan.entries_for(&drive_r), &KeepList::default());
        assert!(other.is_empty());
        assert!(plan.contains(&archive.path));
        assert!(plan.contains(&installer.path));

        // A changed object identity expires its snapshot entry; unchanged stays.
        let changed = file_entry(&installer.path, installer.size + 1, installer.modified);
        let removed = plan.prune_changed(&[archive.clone(), changed]);
        assert_eq!(removed, vec![installer.path.clone()]);
        assert!(plan.contains(&archive.path));
        assert!(!plan.contains(&installer.path));

        // Explicit invalidation on a reloaded path removes that subtree only.
        let removed = plan.invalidate_under(&root);
        assert_eq!(removed, vec![archive.path]);
        assert!(plan.is_empty());
    }

    #[core::prelude::v1::test]
    fn isolated_plan_snapshot_keeps_known_duplicate_conflict_and_guards() {
        use crate::cleanup::suspended_conflict_picks;
        let keep = KeepList::default();
        let downloads = PathBuf::from(r"Q:\Downloads");
        let a = file_entry(&downloads.join("a.zip"), 100, None);
        let b = file_entry(&downloads.join("b.zip"), 100, None);
        let mut manual = Basket::default();
        manual.toggle(&b, &keep);
        // The duplicate group is known from the manual check, but the
        // explicit plan must still see it when building its own snapshot.
        assert!(!manual.remember_group([&a, &b].into_iter()));
        let plan = manual.isolated_snapshot(&[a.clone(), b.clone()], &keep);
        assert!(plan.has_unresolved_conflict());
        assert_eq!(plan.conflicted_picks()[0].path, a.path);
        assert!(!suspended_conflict_picks(&plan).is_empty());
        assert!(manual.contains(&b.path) && !manual.contains(&a.path));

        // A covering folder selected by the plan is suspended too instead
        // of bypassing the last-copy guard.
        let dir = Entry {
            name: "Downloads".into(),
            path: downloads.clone(),
            is_dir: true,
            size: 200,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Suggested,
        };
        let covering = manual.isolated_snapshot(std::slice::from_ref(&dir), &keep);
        assert!(covering.has_unresolved_conflict());
        assert_eq!(covering.conflicted_picks()[0].path, dir.path);
        assert!(covering.is_empty());

        // Protected and incomplete rows plus hard-protected database files
        // never enter the isolated snapshot.
        let mut protected = file_entry(&downloads.join("protected.dat"), 50, None);
        protected.advice = Advice::Protected;
        let mut incomplete = file_entry(&downloads.join("partial.bin"), 50, None);
        incomplete.complete = false;
        let database = file_entry(&downloads.join("cache.db"), 50, None);
        let filtered = manual.isolated_snapshot(
            &[protected.clone(), incomplete.clone(), database.clone()],
            &keep,
        );
        assert!(filtered.is_empty());
        assert!(!filtered.contains(&protected.path));
        assert!(!filtered.contains(&incomplete.path));
        assert!(!filtered.contains(&database.path));
    }

    #[core::prelude::v1::test]
    fn plan_preview_withdraw_removes_only_that_plan_item_and_undo_restores() {
        let (_root, mut tour, archive, installer, keep) = downloads_tour();
        let drive = PathBuf::from(r"Q:\");
        let mut plan = ExplicitPlan::default();
        let mut basket = Basket::default();
        let unrelated = file_entry(&drive.join("Other").join("manual.tmp"), 7, None);
        basket.toggle(&unrelated, &keep);

        tour.choose_item(&archive.path, Choice::Include);
        tour.choose_item(&installer.path, Choice::Include);
        plan.sync_from_tour(&drive, &tour);
        assert_eq!(plan.entries_for(&drive).len(), 2);

        // Withdrawing one preview row removes only that plan identity; the
        // manual basket and the other plan member stay intact.
        assert!(tour.withdraw_from_plan(&installer.path));
        let after = plan.sync_from_tour(&drive, &tour);
        assert_eq!(after.removed, vec![installer.path.clone()]);
        assert_eq!(plan.highlight_paths(&drive), vec![archive.path.clone()]);
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Exclude));
        assert!(basket.contains(&unrelated.path));
        assert!(!basket.contains(&installer.path));
        assert!(!basket.contains(&archive.path));

        // Undo restores the withdrawn plan member without re-checking it
        // in the manual basket.
        assert!(tour.undo());
        let undone = plan.sync_from_tour(&drive, &tour);
        assert!(undone.added.contains(&installer.path));
        assert_eq!(plan.entries_for(&drive).len(), 2);
        assert!(basket.contains(&unrelated.path));
        assert_eq!((basket.len(), basket.bytes()), (1, unrelated.size));
        let preview = basket.isolated_snapshot(&plan.entries_for(&drive), &keep);
        let paths: Vec<PathBuf> = preview
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        assert_eq!(paths.len(), 2);
        assert!(paths.contains(&archive.path));
        assert!(paths.contains(&installer.path));
        assert!(!paths.contains(&unrelated.path));
    }

    #[core::prelude::v1::test]
    fn plan_preview_rejects_undo_drive_and_source_switch_and_identity_expiry() {
        use crate::cleanup::{preview_binding_matches, selection_matches_preview_items};
        let (_root, mut tour, archive, installer, keep) = downloads_tour();
        let drive = PathBuf::from(r"Q:\");
        let other_drive = PathBuf::from(r"R:\");
        let mut plan = ExplicitPlan::default();
        let mut basket = Basket::default();
        let unrelated = file_entry(&drive.join("Other").join("manual.tmp"), 7, None);
        basket.toggle(&unrelated, &keep);
        tour.choose_item(&archive.path, Choice::Keep);
        tour.choose_item(&installer.path, Choice::Include);
        plan.sync_from_tour(&drive, &tour);
        let selection = basket.isolated_snapshot(&plan.entries_for(&drive), &keep);
        let stale_items = selection.entries().to_vec();
        assert_eq!(stale_items.len(), 1);
        assert_eq!(stale_items[0].path, installer.path);
        assert!(selection_matches_preview_items(&stale_items, &selection));

        // Source switch, drive switch and a different explicit snapshot
        // never validate against the old preview selection.
        assert!(preview_binding_matches(
            SelectionSource::Plan,
            Some(drive.as_path()),
            SelectionSource::Plan,
            Some(drive.clone()),
        ));
        assert!(preview_binding_matches(
            SelectionSource::Manual,
            Some(drive.as_path()),
            SelectionSource::Manual,
            Some(drive.clone()),
        ));
        assert!(!preview_binding_matches(
            SelectionSource::Manual,
            Some(drive.as_path()),
            SelectionSource::Plan,
            Some(drive.clone()),
        ));
        assert!(!preview_binding_matches(
            SelectionSource::Plan,
            Some(drive.as_path()),
            SelectionSource::Plan,
            Some(other_drive),
        ));
        let manual_selection = basket.snapshot();
        assert!(!selection_matches_preview_items(
            &stale_items,
            &manual_selection
        ));

        // Undo removes the explicit item and invalidates the old Ready list.
        assert!(tour.undo());
        let undo = plan.sync_from_tour(&drive, &tour);
        assert_eq!(undo.removed, vec![installer.path.clone()]);
        let after_undo = basket.isolated_snapshot(&plan.entries_for(&drive), &keep);
        assert!(!selection_matches_preview_items(&stale_items, &after_undo));
        assert!(basket.contains(&unrelated.path));

        // Re-add, then simulate object replacement: the identity snapshot
        // expires and the old preview items no longer match.
        tour.choose_item(&installer.path, Choice::Include);
        plan.sync_from_tour(&drive, &tour);
        assert_eq!(plan.entries_for(&drive).len(), 1);
        let changed = file_entry(&installer.path, installer.size + 1, installer.modified);
        let rows = [archive.clone(), changed];
        assert_eq!(plan.prune_changed(&rows), vec![installer.path.clone()]);
        assert!(plan.entries_for(&drive).is_empty());
        let expired = basket.isolated_snapshot(&plan.entries_for(&drive), &keep);
        assert!(!selection_matches_preview_items(&stale_items, &expired));
        assert_eq!((basket.len(), basket.bytes()), (1, unrelated.size));
    }

    #[core::prelude::v1::test]
    fn scan_flow_requires_explicit_authorization_and_allows_one_shot_choice() {
        let scope = PathBuf::from(r"Q:\Downloads");
        let mut flow = FlowState::default();
        flow.begin_scan(&scope);
        assert_eq!(
            flow.take_scan_ready(&scope, true, false),
            ScanDecision::AskConsent
        );
        assert_eq!(flow.pending_consent(), Some(scope.as_path()));
        // Old scan callback after a new scan starts is ignored.
        flow.begin_scan(&scope);
        flow.begin_scan(&scope);
        assert_eq!(
            flow.take_scan_ready(&scope, true, true),
            ScanDecision::RunAuto
        );
        assert_eq!(
            flow.take_scan_ready(&scope, true, true),
            ScanDecision::Ignore
        );

        // Configured but unauthorized is never auto-run; no AI stays local.
        let other = PathBuf::from(r"Q:\Other");
        flow.begin_scan(&other);
        assert_eq!(
            flow.take_scan_ready(&other, false, false),
            ScanDecision::LocalOnly
        );
        assert!(flow.pending_consent().is_none());

        // Manual takeover blocks the old callback from focusing the guide.
        flow.begin_scan(&scope);
        assert_eq!(
            flow.take_scan_ready(&scope, true, true),
            ScanDecision::RunAuto
        );
        flow.analysis_started(scope.clone());
        flow.on_takeover(Some(scope.join("setup.msi")));
        assert!(!flow.publication_may_focus(&scope));
        assert!(flow.takeover().is_some());
    }

    #[core::prelude::v1::test]
    fn consent_store_persists_only_explicit_scopes() {
        let base = env::temp_dir().join(format!(
            "dashao-flow-consent-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("temp config");
        let scope = PathBuf::from(r"Q:\Downloads");
        let mut store = ConsentStore::default();
        store.authorize_in(&scope, &base).expect("save consent");
        let mut loaded = ConsentStore::load_from(&base);
        assert!(loaded.authorized(&scope));
        assert!(!loaded.authorized(Path::new(r"Q:\")));
        let _ = fs::remove_dir_all(&base);
    }

    #[core::prelude::v1::test]
    fn incomplete_retry_requires_same_authorized_scope_not_sibling_parent_or_stale() {
        let drive = PathBuf::from(r"Q:\");
        let a = PathBuf::from(r"Q:\Downloads");
        let b = PathBuf::from(r"Q:\Other");
        let sub = a.join("Nested");
        let mut flow = FlowState::default();
        flow.begin_scan(&a);
        assert_eq!(flow.take_scan_ready(&a, true, true), ScanDecision::RunAuto);
        flow.analysis_started(a.clone());
        flow.analysis_incomplete(&a, 2, 1);
        assert!(flow.retryable_incomplete_for(&a).is_some());
        assert!(flow.retryable_incomplete_for(&sub).is_some());
        // A same-drive sibling or the drive root must not inherit the old
        // unfinished scope.
        assert!(flow.retryable_incomplete_for(&b).is_none());
        assert!(flow.retryable_incomplete_for(&drive).is_none());

        // A narrower analyzed folder must never be promoted to its parent.
        let mut narrow = FlowState::default();
        narrow.begin_scan(&sub);
        assert_eq!(
            narrow.take_scan_ready(&sub, true, true),
            ScanDecision::RunAuto
        );
        narrow.analysis_started(sub.clone());
        narrow.analysis_incomplete(&sub, 1, 0);
        assert!(narrow.retryable_incomplete_for(&sub).is_some());
        assert!(narrow.retryable_incomplete_for(&a).is_none());
        assert!(narrow.retryable_incomplete_for(&drive).is_none());

        // No explicit run authorization means no retry even at the same path.
        let mut unauthorized = FlowState::default();
        unauthorized.analysis_started(a.clone());
        unauthorized.analysis_incomplete(&a, 1, 1);
        assert!(unauthorized.last_incomplete().is_some());
        assert!(unauthorized.retryable_incomplete_for(&a).is_none());

        // Manual takeover invalidates the old task immediately.
        flow.on_takeover(Some(b.clone()));
        assert!(flow.last_incomplete().is_none());
        assert!(flow.retryable_incomplete_for(&a).is_none());

        // A rescan/re-authorization invalidates the old task as well.
        let mut rescanned = FlowState::default();
        rescanned.begin_scan(&a);
        assert_eq!(
            rescanned.take_scan_ready(&a, true, true),
            ScanDecision::RunAuto
        );
        rescanned.analysis_started(a.clone());
        rescanned.analysis_incomplete(&a, 1, 1);
        assert!(rescanned.retryable_incomplete_for(&a).is_some());
        rescanned.begin_scan(&b);
        assert!(rescanned.retryable_incomplete_for(&a).is_none());
        assert!(rescanned.retryable_incomplete_for(&b).is_none());
    }

    #[core::prelude::v1::test]
    fn incomplete_retry_stays_hidden_after_takeover_during_analysis() {
        let a = PathBuf::from(r"Q:\Downloads");
        let b = PathBuf::from(r"Q:\Other");
        let mut flow = FlowState::default();
        flow.begin_scan(&a);
        assert_eq!(flow.take_scan_ready(&a, true, true), ScanDecision::RunAuto);
        flow.analysis_started(a.clone());
        flow.on_takeover(Some(b));
        flow.analysis_incomplete(&a, 3, 2);
        assert!(flow.last_incomplete().is_none());
        assert!(flow.retryable_incomplete_for(&a).is_none());
    }

    #[core::prelude::v1::test]
    fn removing_folded_parent_keeps_child_and_clearing_plan_revokes_hidden_child() {
        let root = PathBuf::from(r"Q:\");
        let parent = Entry {
            name: "Downloads".into(),
            path: root.join("Downloads"),
            is_dir: true,
            size: 300,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Clean,
        };
        let child = file_entry(&parent.path.join("child.bin"), 100, None);
        let kept = Entry {
            name: "Other".into(),
            path: root.join("Other"),
            is_dir: true,
            size: 50,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Clean,
        };
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            parent.clone(),
            child.clone(),
            kept.clone(),
        ]));
        page.apply(Update::Done);
        let decisions = HashMap::from([
            (parent.path.clone(), complete("parent-cache", Advice::Clean)),
            (
                child.path.clone(),
                complete("child-file", Advice::Suggested),
            ),
            (kept.path.clone(), complete("other-cache", Advice::Clean)),
        ]);
        page.apply_recognition(&decisions, &KeepList::default());
        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        let key_for = |path: &Path| {
            tour.groups
                .iter()
                .find(|group| group.items.iter().any(|entry| entry.path == path))
                .expect("group")
                .key
                .clone()
        };
        let parent_key = key_for(&parent.path);
        let kept_key = key_for(&kept.path);

        // The user explicitly includes child C first, then parent P, and
        // keeps an unrelated object. P folds C in the visible plan.
        tour.choose_item(&child.path, Choice::Include);
        tour.choose(&parent_key, Choice::Include);
        tour.choose(&kept_key, Choice::Keep);
        let mut plan = ExplicitPlan::default();
        plan.sync_from_tour(&root, &tour);
        assert_eq!(plan.highlight_paths(&root), vec![parent.path.clone()]);
        assert_eq!(crate::cleanup::kept_paths(&tour), vec![kept.path.clone()]);

        // Removing P must immediately leave only the independently added C,
        // without selecting anything new or touching the Keep guard.
        let removed = plan.remove_path(&parent.path);
        let withdrawn = tour.withdraw_from_plan(&parent.path);
        let synced = plan.sync_from_tour(&root, &tour);
        assert!(removed && withdrawn && synced.changed);
        assert_eq!(plan.highlight_paths(&root), vec![child.path.clone()]);
        assert_eq!(tour.item_choice(&parent.path), Some(Choice::Exclude));
        assert_eq!(tour.item_choice(&child.path), Some(Choice::Include));
        assert_eq!(crate::cleanup::kept_paths(&tour), vec![kept.path.clone()]);

        // Put P back so both P and folded C are in the plan again, then
        // clear: every explicit include (including hidden C) must be gone
        // and a later sync/user operation must not revive old C.
        tour.choose(&parent_key, Choice::Include);
        plan.sync_from_tour(&root, &tour);
        assert_eq!(plan.highlight_paths(&root), vec![parent.path.clone()]);
        let removed_scope = plan.invalidate_scope(&root);
        assert_eq!(removed_scope, vec![parent.path.clone()]);
        assert!(tour.clear_plan());
        let synced = plan.sync_from_tour(&root, &tour);
        assert!(!synced.changed);
        assert!(plan.entries_for(&root).is_empty());
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.item_choice(&child.path), None);
        assert_eq!(tour.item_choice(&parent.path), None);
        assert_eq!(tour.choice(&parent_key), None);
        assert_eq!(tour.choice(&kept_key), Some(Choice::Keep));
        assert_eq!(crate::cleanup::kept_paths(&tour), vec![kept.path.clone()]);
        assert!(!tour.can_undo());
        assert!(!tour.undo());

        // Re-including P and removing it again must not bring back old C.
        tour.choose(&parent_key, Choice::Include);
        plan.sync_from_tour(&root, &tour);
        assert_eq!(plan.highlight_paths(&root), vec![parent.path.clone()]);
        assert_eq!(tour.item_choice(&child.path), None);
        assert!(tour.withdraw_from_plan(&parent.path));
        assert!(plan.remove_path(&parent.path));
        plan.sync_from_tour(&root, &tour);
        assert!(plan.entries_for(&root).is_empty());
        assert!(tour.plan_items().is_empty());
        assert_eq!(crate::cleanup::kept_paths(&tour), vec![kept.path.clone()]);
    }
}
