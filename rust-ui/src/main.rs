#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use dashao_huo::tr;
use dashao_huo::{basket::Basket, i18n, keep::KeepList, model, page, scan};
#[cfg(feature = "automation")]
mod automation;
mod cleanup;
mod diagnostics;
mod elevation;
mod flow;
mod growth;
mod inspect;
mod launch;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use inspect::DuplicateCheck;
#[cfg(all(test, feature = "automation"))]
#[path = "auto_open_tests.rs"]
mod auto_open_tests;
mod locations;
mod motion;
mod placement;
mod preferences;
mod proactive;
mod recognition;
mod recovery;
mod refresh;
mod reminders;
mod reveal;
mod theme;
mod ui;
gpui_kit::assets::icon_assets!(
    BrowserIcons,
    [
        LayoutDashboard,
        LocateFixed,
        Settings,
        Pencil,
        Copy,
        FolderOpen,
        Trash,
        Folder,
        Clock,
        Lock,
        File,
        Image,
        Code,
        Download,
        Gamepad2,
        Info,
        HardDrive,
        RefreshCw,
        X,
        Check,
        Sparkles,
        ChevronRight,
        ChevronDown,
        ArrowLeft
    ]
);
struct BrowserAssets;
impl AssetSource for BrowserAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(icon) = BrowserIcons.load(path)? {
            return Ok(Some(icon));
        }
        gpui_kit::assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(BrowserIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
use gpui_kit::component::input::{Input, InputEvent, InputState};
use model::{Advice, Kind, bytes, date};
use page::{Filter, Page, Sort, Status, TableRow};
use scan::Update;
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

/// Bounded best-effort prefetch of the most likely next folders.
///
/// Pure queue bookkeeping only: all I/O lives in `Browser::preload_next`.
/// At most one background scan runs at a time, pending paths are capped,
/// and cancelling a token is the only way a queued/running entry dies, so
/// a superseded job can never write into a page that replaced it.
#[derive(Default)]
struct Preloads {
    queue: VecDeque<PathBuf>,
    running: HashMap<PathBuf, Arc<AtomicBool>>,
}
const PRELOAD_MAX: usize = 6;
const SAVED_VIEWS_MAX: usize = 64;

/// Last view (filter/sort/query/scroll) of each visited page, kept after
/// the bounded page cache evicts the page itself. Forward navigation
/// (not just Back) restores it onto the rebuilt page; local advice views
/// are honored before analysis, and Recognition later restores AI
/// publication on top of the same filter.
#[derive(Default)]
struct SavedViews {
    views: VecDeque<page::View>,
}
impl SavedViews {
    fn remember(&mut self, view: page::View) {
        self.views.retain(|saved| saved.path != view.path);
        self.views.push_back(view);
        while self.views.len() > SAVED_VIEWS_MAX {
            self.views.pop_front();
        }
    }
    fn take(&mut self, path: &Path) -> Option<page::View> {
        let position = self.views.iter().position(|saved| saved.path == path)?;
        self.views.remove(position)
    }
    fn find(&self, path: &Path) -> Option<page::View> {
        self.views.iter().find(|saved| saved.path == path).cloned()
    }
}
impl Preloads {
    /// Replace pending work with a fresh candidate list (display order).
    fn offer(&mut self, candidates: Vec<PathBuf>) {
        self.queue.clear();
        for path in candidates {
            if self.running.contains_key(&path) || self.queue.contains(&path) {
                continue;
            }
            if self.queue.len() >= PRELOAD_MAX {
                break;
            }
            self.queue.push_back(path);
        }
    }
    /// Hover/focus signal: this folder jumps the queue.
    fn promote(&mut self, path: &Path) {
        if self.running.contains_key(path) {
            return;
        }
        self.queue.retain(|p| p.as_path() != path);
        self.queue.push_front(path.to_owned());
        while self.queue.len() > PRELOAD_MAX {
            self.queue.pop_back();
        }
    }
    fn front(&self) -> Option<PathBuf> {
        self.queue.front().cloned()
    }
    fn pop(&mut self, path: &Path) {
        if self.queue.front().is_some_and(|p| p.as_path() == path) {
            self.queue.pop_front();
        }
    }
    fn begin(&mut self, path: PathBuf) -> Arc<AtomicBool> {
        if let Some(token) = self.running.get(&path) {
            return token.clone();
        }
        let token = Arc::new(AtomicBool::new(false));
        self.running.insert(path, token.clone());
        token
    }
    /// The clicked folder keeps its in-flight scan; the pump now feeds the
    /// current page instead of a background cache page. Not a cancel.
    fn adopt(&mut self, path: &Path) -> Option<Arc<AtomicBool>> {
        self.queue.retain(|p| p.as_path() != path);
        self.running.remove(path)
    }
    fn cancel_all(&mut self) -> Vec<PathBuf> {
        self.queue.clear();
        let keys: Vec<PathBuf> = self.running.keys().cloned().collect();
        for path in &keys {
            if let Some(token) = self.running.remove(path) {
                token.store(true, Ordering::Release);
            }
        }
        keys
    }
    fn drop_overlapping(&mut self, path: &Path) -> Vec<PathBuf> {
        self.queue.retain(|p| !scan::overlaps(p, path));
        let keys: Vec<PathBuf> = self
            .running
            .keys()
            .filter(|p| scan::overlaps(p, path))
            .cloned()
            .collect();
        for p in &keys {
            if let Some(token) = self.running.remove(p) {
                token.store(true, Ordering::Release);
            }
        }
        keys
    }
    fn busy(&self) -> bool {
        !self.running.is_empty()
    }
}

/// Stable top-level product modes. Navigation never depends on whether AI
/// analysis has run; `page.ai_analyzed` only describes AI results.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProductView {
    #[default]
    Overview,
    Growth,
    Cleanup,
    Files,
    Recovery,
}
impl ProductView {
    #[allow(dead_code)]
    pub(crate) const ALL: [Self; 3] = [Self::Overview, Self::Files, Self::Recovery];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Overview => tr!("空间概览"),
            Self::Growth => tr!("最近增长"),
            Self::Cleanup => tr!("智能清理"),
            Self::Files => tr!("文件浏览"),
            Self::Recovery => tr!("回收记录"),
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Panel {
    Preferences,
    About,
    Ai,
    Item(usize),
    Preview,
    Scan,
    Keep,
}

struct Browser {
    purpose_edit: Option<ui::PurposeEdit>,
    saving_purpose: bool,
    refresh: refresh::Refresh,
    prefs: preferences::Preferences,
    jump: Option<reveal::Jump>,
    locations: locations::Locations,
    group_tip: Option<(usize, f32, f32)>,
    sidebar_scroll: ScrollHandle,
    notice: Option<String>,
    notice_id: usize,
    ai: recognition::Recognition,
    launch_report: Vec<(String, String)>,
    scans: launch::Scans,
    cleanup: cleanup::Cleanup,
    basket: Basket,
    duplicate_check: DuplicateCheck,
    suggestions: page::SuggestionHistory,
    preview_page: usize,
    page: Page,
    drives: Vec<PathBuf>,
    cache: VecDeque<Page>,
    preloads: Preloads,
    history: VecDeque<page::View>,
    saved_views: SavedViews,
    indexes: scan::IndexCache,
    /// Bounded deep findings per volume root, collected by that volume's
    /// own browse and shared by every projected subfolder page. Cleared
    /// whenever the resident index for the volume is replaced/invalidated
    /// so rows from one scan generation never pair with another's index.
    findings: HashMap<PathBuf, scan::FindingRows>,
    stop: Arc<AtomicBool>,
    scroll: UniformListScrollHandle,
    search: Entity<InputState>,
    focus: FocusHandle,
    focus_handles: RefCell<HashMap<String, FocusHandle>>,
    cursor: Option<usize>,
    pending_focus: Option<&'static str>,
    panel: Option<Panel>,
    panel_target: bool,
    navigation: motion::Reveal,
    detail: motion::Reveal,
    drill: ui::detail::Drill,
    page_id: usize,
    panel_width: f32,
    placeholder_lang: i18n::Lang,
    resizing: Option<(f32, f32)>,
    keep: Arc<KeepList>,
    keep_busy: bool,
    keep_error: Option<String>,
    keep_loaded: bool,
    keep_confirm_clear: bool,
    product_view: ProductView,
    growth: crate::growth::GrowthState,
    recovery: crate::recovery::RecoveryState,
    pending_product_path: Option<PathBuf>,
    /// Flow orchestration state: explicit scan-scope consent, pending
    /// scan/analysis follow-up, takeover snapshot and compact status copy.
    flow: flow::FlowState,
    /// Independent explicit cleanup-plan identity snapshot. Only a user's
    /// "add to cleanup plan" action (or its undo) updates it; the manual
    /// Basket stays separate and is never overwritten here.
    explicit_plan: flow::ExplicitPlan,
    /// Selection source captured when Preview was opened (manual basket or
    /// explicit guide plan). The two are never merged into one preview.
    preview_source: flow::SelectionSource,
    /// Drive captured with `preview_source`; a drive switch invalidates it.
    preview_drive: Option<PathBuf>,
    /// Explicit source requested by `open_selection_preview` for the next
    /// show(Some(Panel::Preview)); direct `show(Preview)` uses the context.
    preview_source_hint: Option<flow::SelectionSource>,
    /// Proactive post-analysis tours, isolated per drive root. Keyed by
    /// drive so switching disks never shows another disk's walk; a
    /// generation bump (manual navigation / cancel / drive switch)
    /// pauses the tour instead of letting stale work jump back in.
    tours: HashMap<PathBuf, proactive::Tour>,
    tour_generation: u64,
    /// "扫描并分析" remembered across the drive reload: when the
    /// reloaded drive page becomes Ready, the ordinary AI run starts
    /// (whole-drive confirmation still applies inside identify_run).
    pending_analyze_root: Option<PathBuf>,
    /// True when `pending_analyze_root` was explicitly triggered by the user clicking
    /// 「开始 AI 分析」 so whole-drive AI starts immediately without asking scope/consent.
    pending_direct_analyze: bool,
    /// Scan-ready scope waiting for the async startup account parse/install.
    deferred_scan_ready: Option<PathBuf>,
    /// Direct whole-drive analysis waiting for the async startup account parse/install.
    deferred_direct_analyze: Option<PathBuf>,
    /// Title-bar / per-item Ask AI state (drawer panel, no chat dock).
    ask_input: Entity<gpui_kit::component::input::InputState>,
    ask_context: Option<PathBuf>,
    ask_answer: Option<String>,
    ask_busy: bool,
    ask_open: bool,
    ask_revision: u64,
    /// Programmatic search resets (overview/sidebar cleanup jump) are
    /// applied in Render where the input's Window is available.
    pending_search_clear: bool,
    row_tall: bool,
    close_when_idle: bool,
    visual: ui::VisualState,
    _subscription: Subscription,
}

fn disks() -> (Vec<PathBuf>, Vec<PathBuf>) {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    // SAFETY: the type probe receives a NUL-terminated drive root.
    let mask = unsafe { GetLogicalDrives() };
    let mut fixed = Vec::new();
    let all = (0..26)
        .filter(|n| mask & (1 << n) != 0)
        .filter_map(|n| {
            let path = format!("{}:\\", (b'A' + n) as char);
            let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
            match unsafe { GetDriveTypeW(wide.as_ptr()) } {
                3 => {
                    fixed.push(PathBuf::from(&path));
                    Some(PathBuf::from(path))
                }
                2 => Some(PathBuf::from(path)),
                _ => None,
            }
        })
        .collect();
    (all, fixed)
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.ai.stop();
        self.cleanup.stop();
        self.duplicate_check.reset();
        self.stop.store(true, Ordering::Relaxed);
        for token in self.preloads.running.values() {
            token.store(true, Ordering::Release);
        }
    }
}
impl Browser {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        panel_width: f32,
        mut targets: launch::Targets,
        scan_initial: bool,
    ) -> Self {
        placement::save_on_close(window, cx);
        if !scan_initial {
            targets.pending.clear();
            targets.automatic = false;
        }
        let automatic = targets.automatic;
        let mut browser = Self::with_targets(window, cx, panel_width, targets);
        #[cfg(feature = "automation")]
        if automation::visual_fixture(&mut browser, cx) {
            return browser;
        }
        browser.update_keep(None, cx);
        browser.ai_preload_account(cx);
        if scan_initial {
            browser.load(false, cx);
        } else {
            browser.page.status = Status::Unscanned;
        }
        browser.load_preferences(automatic, cx);
        browser
    }
    /// Browser opened by the scan-first launch window: the first ready
    /// drive page (plus its resident index and shared findings) is
    /// already scanned, so no foreground load runs here. Remaining
    /// unscanned roots keep their background startup queue; a cancelled
    /// launch with no page lands on an honest stopped/error page whose
    /// rescan path is the ordinary load below.
    fn with_prepared(
        window: &mut Window,
        cx: &mut Context<Self>,
        panel_width: f32,
        prepared: launch::Prepared,
    ) -> Self {
        placement::save_on_close(window, cx);
        let automatic = prepared.automatic;
        let mut browser = Self::with_targets(
            window,
            cx,
            panel_width,
            launch::Targets {
                drives: prepared.drives,
                first: prepared.first.clone(),
                pending: VecDeque::new(),
                automatic,
            },
        );
        browser.keep = prepared.keep;
        browser.keep_loaded = prepared.keep_error.is_none();
        browser.keep_error = prepared.keep_error;
        browser.launch_report = prepared.report;
        browser.indexes = prepared.indexes;
        browser.findings = prepared.findings;
        browser.cache = prepared.pages;
        if let Some(page) = browser.cache.pop_front() {
            browser.page = page;
        } else {
            browser.page.status = if prepared.cancelled {
                Status::Stopped
            } else {
                Status::Error(tr!("没有成功读取的磁盘，请重新扫描").into())
            };
        }
        if !prepared.pending.is_empty() {
            browser.scans.startup = automatic && !prepared.user_stopped;
            browser.scans.pending = prepared.pending;
        }
        if browser.keep_loaded {
            let ready: Vec<_> = std::iter::once(&browser.page)
                .chain(&browser.cache)
                .filter(|p| p.status == Status::Ready)
                .map(|p| p.path.clone())
                .collect();
            for path in ready {
                browser.load_drive_usage(path, cx);
            }
            browser.refresh_ai_checkpoint(cx);
            let current = browser.page.path.clone();
            browser.restore_ai_cache(current, cx);
        }
        browser.ai_preload_account(cx);
        browser.load_preferences(automatic, cx);
        browser.schedule_preloads(cx);
        browser
    }
    pub(crate) fn begin_splash_intro(&mut self, cx: &mut Context<Self>) {
        self.visual.restart_motion();
        cx.notify();
    }
    // Construct the actual UI without starting any I/O. The developer harness
    // uses the same inputs, subscriptions, navigation and rendering code.
    fn with_targets(
        window: &mut Window,
        cx: &mut Context<Self>,
        panel_width: f32,
        targets: launch::Targets,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("搜索当前目录")));
        let subscription = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().to_string();
                if query != this.page.query {
                    this.page.query = query;
                    this.relist(cx);
                }
            }
        });
        let focus = cx.focus_handle().tab_stop(true);
        let ask_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("问 AI：这份内容能清理吗？")));
        cx.subscribe(&ask_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && this.ask_open {
                this.ask_ai(cx);
            }
        })
        .detach();
        window.focus(&focus, cx);
        Self {
            purpose_edit: None,
            saving_purpose: false,
            refresh: Default::default(),
            prefs: Default::default(),
            jump: None,
            locations: Default::default(),
            group_tip: None,
            sidebar_scroll: ScrollHandle::new(),
            notice: None,
            notice_id: 0,
            ai: Default::default(),
            launch_report: Vec::new(),
            scans: launch::Scans {
                pending: targets.pending,
                running: HashMap::new(),
                startup: targets.automatic,
            },
            cleanup: Default::default(),
            basket: Basket::default(),
            duplicate_check: DuplicateCheck::default(),
            suggestions: Default::default(),
            preview_page: 0,
            page: Page::new(targets.first),
            drives: targets.drives,
            cache: VecDeque::new(),
            preloads: Default::default(),
            history: VecDeque::new(),
            saved_views: Default::default(),
            indexes: Default::default(),
            findings: HashMap::new(),
            stop: Default::default(),
            scroll: UniformListScrollHandle::new(),
            search,
            focus,
            focus_handles: RefCell::new(HashMap::new()),
            cursor: None,
            pending_focus: None,
            panel: None,
            panel_target: false,
            navigation: motion::Reveal::new(0., 7.),
            detail: Default::default(),
            drill: Default::default(),
            page_id: 0,
            panel_width,
            placeholder_lang: i18n::lang(),
            resizing: None,
            keep: Default::default(),
            keep_busy: false,
            keep_error: None,
            keep_loaded: false,
            keep_confirm_clear: false,
            product_view: ProductView::Overview,
            growth: Default::default(),
            recovery: Default::default(),
            pending_product_path: None,
            flow: flow::FlowState::default(),
            explicit_plan: flow::ExplicitPlan::default(),
            preview_source: flow::SelectionSource::default(),
            preview_drive: None,
            preview_source_hint: None,
            tours: HashMap::new(),
            tour_generation: 0,
            pending_analyze_root: None,
            pending_direct_analyze: false,
            deferred_scan_ready: None,
            deferred_direct_analyze: None,
            ask_input,
            ask_context: None,
            ask_answer: None,
            ask_busy: false,
            ask_open: false,
            ask_revision: 0,
            pending_search_clear: false,
            row_tall: false,
            close_when_idle: false,
            visual: Default::default(),
            _subscription: subscription,
        }
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.flow.cancel_pending();
        self.pending_analyze_root = None;
        self.pending_direct_analyze = false;
        self.deferred_scan_ready = None;
        self.deferred_direct_analyze = None;
        self.stop.store(true, Ordering::Relaxed);
        self.scans.cancel(&self.page.path);
        if self.page.busy() {
            self.page.status = Status::Stopped;
            if self.drives.contains(&self.page.path) {
                self.record_scan(&self.page.path.clone(), tr!("已停止").to_owned());
            }
        }
        cx.notify();
    }
    fn update_keep(&mut self, change: Option<(PathBuf, bool)>, cx: &mut Context<Self>) {
        if self.cleanup.executing() || self.keep_busy || (!self.keep_loaded && change.is_some()) {
            return;
        }
        let editing = change.is_some();
        self.keep_confirm_clear = false;
        self.cleanup.reset();
        self.ai.stop();
        self.jump = None;
        self.duplicate_check.reset();
        self.keep_busy = true;
        self.keep_error = None;
        let previous = self.keep.clone();
        let job = cx.background_executor().spawn(async move {
            match change {
                Some((path, add)) => previous.changed(&path, add),
                None => KeepList::load(),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.keep_busy = false;
                match result {
                    Ok(keep) => {
                        this.publish_keep(keep);
                        if !editing {
                            let ready: Vec<_> = std::iter::once(&this.page)
                                .chain(&this.cache)
                                .filter(|p| p.status == Status::Ready)
                                .map(|p| p.path.clone())
                                .collect();
                            for path in ready {
                                this.load_drive_usage(path, cx);
                            }
                            this.refresh_ai_checkpoint(cx);
                            let current = this.page.path.clone();
                            this.restore_ai_cache(current, cx);
                        }
                    }
                    Err(message) if editing => {
                        // A conflict, a busy temp file or a failed write leaves
                        // the published list untouched. Keep the loaded snapshot,
                        // the checked items and the ability to edit; report the
                        // failure and let the user retry or reload the list.
                        this.keep_error = Some(message.clone());
                        this.notify_briefly(message, cx);
                    }
                    Err(message) => {
                        // Reloading failed (unreadable or malformed list): the
                        // on-disk protection can no longer be verified, so drop
                        // the selection and block edits until a reload succeeds.
                        this.basket.clear();
                        this.duplicate_check.reset();
                        this.keep_loaded = false;
                        this.keep_error = Some(message);
                    }
                }
                this.sync_duplicates(cx);
                this.schedule_preloads(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn publish_keep(&mut self, keep: KeepList) {
        let changed = !self.keep.paths().is_empty() || !keep.paths().is_empty();
        self.keep_loaded = true;
        self.keep = Arc::new(keep);
        if changed {
            self.suggestions = Default::default();
            self.ai.protect(&self.keep);
            self.visual.reset();
            self.tours.clear();
            self.close_question();
            self.basket.protect(&self.keep);
            let protected = self.keep.paths().to_vec();
            let removed_plan = self.explicit_plan.prune_kept(&protected);
            if !removed_plan.is_empty() {
                self.cleanup.reset();
            }
            self.duplicate_check.reset();
            self.page.refresh_protection(&self.keep);
            for p in &mut self.cache {
                p.refresh_protection(&self.keep);
            }
            // In-flight preloads may hold pre-change classifications;
            // completed cache pages above were reclassified in place.
            self.cancel_background_preloads();
        }
    }
    fn clear_keep(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.executing() || self.keep_busy {
            return;
        }
        self.keep_confirm_clear = false;
        if self.panel == Some(Panel::Keep) {
            self.pending_focus = Some("clear-keep");
        }
        self.cleanup.reset();
        self.ai.stop();
        self.jump = None;
        self.duplicate_check.reset();
        self.keep_busy = true;
        self.keep_error = None;
        let job = cx.background_executor().spawn(async { KeepList::clear() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.keep_busy = false;
                match result {
                    Ok(keep) => {
                        this.keep_error = None;
                        this.publish_keep(keep);
                    }
                    Err(message) => {
                        this.keep_error = Some(message.clone());
                        this.notify_briefly(message, cx);
                    }
                }
                this.sync_duplicates(cx);
                this.schedule_preloads(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    /// A clean, complete resident volume index plus the findings from
    /// that same scan may present `path` by direct projection. Anything
    /// else (incomplete/truncated index, uncovered or changed branch,
    /// findings from another generation) returns None and the caller
    /// falls back to the ordinary browse below.
    fn projection_for(&self, path: &Path) -> Option<(Arc<scan::Index>, scan::FindingRows)> {
        let root = path.ancestors().last()?;
        if root == path || path.as_os_str().is_empty() {
            return None;
        }
        let index = self.indexes.find_whole(root)?;
        if !index.covers(path) {
            return None;
        }
        let rows = self.findings.get(root)?;
        Some((index, rows.clone()))
    }
    fn load(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.load_path(self.page.path.clone(), refresh, cx);
    }
    fn load_path(&mut self, dir: PathBuf, refresh: bool, cx: &mut Context<Self>) {
        let disk = self.drives.contains(&dir);
        // Scan-first fast path: a folder already covered by this volume's
        // scan snapshot is projected from the shared index (direct
        // listing only) instead of re-walking its subtree on click.
        // An explicit refresh always takes the ordinary browse below.
        if !disk
            && !refresh
            && let Some((index, rows)) = self.projection_for(&dir)
        {
            self.stop.store(true, Ordering::Relaxed);
            let stop = Arc::new(AtomicBool::new(false));
            self.stop = stop.clone();
            let (tx, rx) = mpsc::sync_channel(1024);
            let cancelled = stop.clone();
            let target = dir.clone();
            std::thread::spawn(move || {
                scan::browse_projected(&target, &cancelled, index, rows, |msg| {
                    if tx.send(msg).is_err() {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                });
            });
            self.pump_scan(dir, stop, false, rx, cx);
            cx.notify();
            return;
        }
        let stop = if disk {
            let Some(token) = self.scans.begin(&dir) else {
                return;
            };
            self.record_scan(&dir, tr!("正在读取目录…").into());
            token
        } else {
            self.stop.store(true, Ordering::Relaxed);
            let stop = Arc::new(AtomicBool::new(false));
            self.stop = stop.clone();
            stop
        };
        let cached = self.indexes.find(&dir);
        let (tx, rx) = mpsc::sync_channel(1024);
        let cancelled = stop.clone();
        let path = dir.clone();
        std::thread::spawn(move || {
            if dir.as_os_str().is_empty() {
                let _ = tx.send(Update::Listed(scan::sample()));
                let _ = tx.send(Update::Progress(100000, 0));
                let _ = tx.send(Update::Done);
            } else {
                scan::browse(&dir, &cancelled, cached, refresh, |msg| {
                    if tx.send(msg).is_err() {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                });
            }
        });
        self.pump_scan(path, stop, disk, rx, cx);
        cx.notify();
    }
    /// One scan pump for foreground loads and background preloads alike.
    /// Results land on the current page when the path matches, else on the
    /// cached page for a disk scan or a registered preload. Anything else
    /// is stale and dropped without touching the visible page.
    fn pump_scan(
        &mut self,
        path: PathBuf,
        stop: Arc<AtomicBool>,
        disk: bool,
        rx: mpsc::Receiver<Update>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                if stop.load(Ordering::Relaxed) {
                    let _ = this.update(cx, |this, cx| {
                        this.scan_next(cx);
                        this.preload_next(cx);
                    });
                    break;
                }
                let mut batch = Vec::new();
                while batch.len() < 2048 {
                    match rx.try_recv() {
                        Ok(msg) => {
                            let capacity_ready = matches!(msg, Update::CapacityReady);
                            batch.push(msg);
                            // Let the capacity-only view render before the
                            // deeper suggestions and completion events arrive.
                            if capacity_ready {
                                break;
                            }
                        }
                        Err(mpsc::TryRecvError::Disconnected) => {
                            if !matches!(batch.last(), Some(Update::Done | Update::Error(_))) {
                                batch.push(Update::Error(tr!("扫描任务意外结束").to_owned()));
                            }
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
                if batch.is_empty() {
                    continue;
                }
                if !this
                    .update(cx, |this, cx| {
                        if stop.load(Ordering::Acquire) {
                            return false;
                        }
                        let current = this.page.path == path;
                        let page = if current {
                            &mut this.page
                        } else if (disk || this.preloads.running.contains_key(&path))
                            && let Some(page) = this.cache.iter_mut().find(|p| p.path == path)
                        {
                            page
                        } else {
                            this.scans.cancel(&path);
                            this.preloads.running.remove(&path);
                            this.scan_next(cx);
                            this.preload_next(cx);
                            return false;
                        };
                        let mut indexed = false;
                        for msg in batch {
                            if let Update::Indexed(index) = msg {
                                // A new whole-volume generation has no
                                // findings yet; never pair its index with
                                // rows collected by the previous scan.
                                if index.is_volume() {
                                    this.findings.remove(&path);
                                }
                                this.indexes.remember(index);
                                indexed = true;
                                continue;
                            }
                            if disk && let Update::Insights(rows) = &msg {
                                this.findings.insert(path.clone(), Arc::new(rows.clone()));
                            }
                            if matches!(msg, Update::Error(_)) {
                                diagnostics::record(diagnostics::Fault::Scan);
                            }
                            let listing = matches!(msg, Update::Listed(_));
                            page.apply_with_keep(msg, &this.keep);
                            if current && listing {
                                this.scroll
                                    .0
                                    .borrow()
                                    .base_handle
                                    .set_offset(point(px(0.), px(page.offset)));
                            }
                        }
                        page.finish_batch();
                        let ready = page.status == Status::Ready;
                        if ready {
                            if page.stats.cache_error {
                                diagnostics::record(diagnostics::Fault::Cache);
                            }
                            this.ai.restore(page, &this.keep);
                            // Reapply the saved/back view: advice filters
                            // are honored before analysis too, and a later
                            // publication merges into the same view.
                            if let Some(view) = this.saved_views.take(&page.path) {
                                page.restore_view(view);
                            }
                            if current {
                                this.suggestions.apply(page, &this.keep);
                            }
                        }
                        let busy = page.busy();
                        let failed = matches!(page.status, Status::Error(_));
                        if disk {
                            let status = match &page.status {
                                Status::Analyzing => tr!("容量已统计 · 正在分析清理建议…").into(),
                                Status::Ready => format!(
                                    "{} · {}",
                                    page.stats.source.label(),
                                    page.stats.duration_label()
                                ),
                                Status::Error(reason) => reason.clone(),
                                _ => tr!("{} · {} 项", page.stats.source.label(), page.visited),
                            };
                            this.record_scan(&path, status);
                            if !busy {
                                this.scans.running.remove(&path);
                            }
                        }
                        if ready && current {
                            // Restart recovery only reads the persisted
                            // published index in the background; it never
                            // creates a request client or blocks this frame.
                            this.restore_ai_cache(path.clone(), cx);
                        }
                        if ready && current && !this.page.sample() {
                            // "扫描并分析" continuation: the drive reload
                            // just finished, so the ordinary AI run for
                            // exactly this root may start now.
                            if this.pending_analyze_root.as_deref() == Some(path.as_path()) {
                                let root = this.pending_analyze_root.take().unwrap();
                                let direct = std::mem::take(&mut this.pending_direct_analyze);
                                if direct {
                                    this.start_direct_whole_drive_analysis(root, cx);
                                } else {
                                    this.flow_after_scan_ready(root, cx);
                                }
                            }
                        } else if current
                            && !busy
                            && this.pending_analyze_root.as_deref() == Some(path.as_path())
                        {
                            this.pending_analyze_root = None;
                            this.pending_direct_analyze = false;
                            this.flow.cancel_pending();
                        }
                        if !busy {
                            // A finished preload leaves the registry. A failed
                            // background page is dropped so a later click
                            // retries in the foreground instead of adopting
                            // a cached error.
                            this.preloads.running.remove(&path);
                            if !current && failed {
                                this.cache.retain(|p| p.path != path);
                            }
                        }
                        if current && ready {
                            this.schedule_preloads(cx);
                        }
                        if ready {
                            this.load_drive_usage(path.clone(), cx);
                            this.refresh_ai_checkpoint(cx);
                        }
                        if ready && disk {
                            // Growth snapshot hook (growth-contract §2.2):
                            // whole-drive Ready only; all gating lives in
                            // capture_growth_for (crate::growth).
                            this.capture_growth_for(&path);
                        }
                        if current {
                            if indexed {
                                this.refresh_drill(cx);
                            }
                            this.apply_jump(cx);
                            if !busy {
                                this.sync_duplicates(cx);
                            }
                        }
                        if current || !busy || this.panel == Some(Panel::Scan) {
                            cx.notify();
                        }
                        if !busy {
                            this.scan_next(cx);
                            this.preload_next(cx);
                        }
                        busy
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    /// Preloads may only run while the visible page is settled and no
    /// foreground scan is competing for the disk. Sample data, an
    /// unloaded/diverging whitelist, cleanup execution and the startup
    /// drive queue all defer prefetching; the click then falls back to
    /// the ordinary foreground load.
    fn preload_idle(&self) -> bool {
        self.page.status == Status::Ready
            && !self.page.sample()
            && self.keep_loaded
            && !self.keep_busy
            && !self.cleanup.executing()
            && self.scans.running.is_empty()
            && self.panel != Some(Panel::Preview)
    }
    /// Folders the user can see right now, in display order (largest
    /// first under the default sort). Under the layered Clean/Suggested
    /// filters these are the browse-only parents, exactly the rows a
    /// click can enter. Already-ready cached pages are not re-walked.
    fn preload_candidates(&self) -> Vec<PathBuf> {
        if !self.preload_idle() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for n in 0..self.page.row_count() {
            let Some(i) = self.page.row_at(n).and_then(TableRow::entry) else {
                continue;
            };
            let Some(entry) = self.page.entries.get(i) else {
                continue;
            };
            if !entry.is_dir || locations::bin_root(&entry.path) || entry.path == self.page.path {
                continue;
            }
            if self
                .cache
                .iter()
                .any(|p| p.path == entry.path && p.status == Status::Ready)
            {
                continue;
            }
            // Covered by the scan-first projection: the click presents
            // this folder from the resident index, so warming it with a
            // second scan would be duplicated work.
            if self.projection_for(&entry.path).is_some() {
                continue;
            }
            out.push(entry.path.clone());
            if out.len() >= PRELOAD_MAX {
                break;
            }
        }
        out
    }
    fn schedule_preloads(&mut self, cx: &mut Context<Self>) {
        if self.preload_idle() {
            let candidates = self.preload_candidates();
            self.preloads.offer(candidates);
            self.preload_next(cx);
        } else {
            self.preloads.queue.clear();
        }
    }
    /// Keyboard cursor or mouse hover over a folder row: bring that
    /// folder to the front of the queue without disturbing the visible page.
    fn promote_preload(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.page.sample()
            || !self.keep_loaded
            || self.cleanup.executing()
            || path == self.page.path
        {
            return;
        }
        if self.projection_for(&path).is_some() {
            return;
        }
        self.preloads.promote(&path);
        self.preload_next(cx);
    }
    /// Start the single allowed background scan, if idle. The scan reuses
    /// the ordinary browse pipeline and the resident drive index, so a
    /// warmed folder costs the same directory metadata a click would
    /// have paid — just earlier, one folder at a time, never a recursive
    /// pre-scan of siblings and never file contents.
    fn preload_next(&mut self, cx: &mut Context<Self>) {
        if self.preloads.busy() || !self.preload_idle() {
            return;
        }
        while let Some(path) = self.preloads.front() {
            if path == self.page.path
                || self
                    .cache
                    .iter()
                    .any(|p| p.path == path && p.status == Status::Ready)
            {
                self.preloads.pop(&path);
                continue;
            }
            if self.projection_for(&path).is_some() {
                self.preloads.pop(&path);
                continue;
            }
            // Drop any stale partial page for this path before re-scanning.
            self.cache.retain(|p| p.path != path);
            while self.cache.len() >= 10 {
                let Some(i) = self.cache.iter().position(|p| {
                    !self.scans.running.contains_key(&p.path)
                        && !self.preloads.running.contains_key(&p.path)
                }) else {
                    return;
                };
                self.cache.remove(i);
            }
            self.preloads.pop(&path);
            let stop = self.preloads.begin(path.clone());
            self.cache.push_back(Page::new(path.clone()));
            let cached = self.indexes.find(&path);
            let (tx, rx) = mpsc::sync_channel(1024);
            let cancelled = stop.clone();
            let dir = path.clone();
            std::thread::spawn(move || {
                scan::browse(&dir, &cancelled, cached, false, |msg| {
                    if tx.send(msg).is_err() {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                });
            });
            self.pump_scan(path, stop, false, rx, cx);
            return;
        }
    }
    /// Cancel every background preload and drop its partial cache page.
    /// Completed pages are no longer in the registry and stay cached
    /// (reclassified by the caller when protection changed).
    fn cancel_background_preloads(&mut self) {
        let cancelled = self.preloads.cancel_all();
        if !cancelled.is_empty() {
            self.cache.retain(|p| !cancelled.contains(&p.path));
        }
    }
    fn drop_preloads_overlapping(&mut self, path: &Path) {
        let cancelled = self.preloads.drop_overlapping(path);
        if !cancelled.is_empty() {
            self.cache.retain(|p| !cancelled.contains(&p.path));
        }
    }
    fn current_view(&self) -> page::View {
        self.page
            .view(self.scroll.0.borrow().base_handle.offset().y.into())
    }
    fn visit(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.visit_scope(path, true, window, cx);
    }
    fn visit_scope(
        &mut self,
        path: PathBuf,
        scan_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Only deliberate forward navigation creates a return point. A refresh,
        // background scan, preview jump or Back must not push another stop.
        if path != self.page.path {
            if self.history.len() >= 64 {
                self.history.pop_front();
            }
            self.history.push_back(self.current_view());
        }
        self.navigate_scope(path, None, scan_new, window, cx);
    }
    fn navigate(
        &mut self,
        path: PathBuf,
        restore: Option<page::View>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_scope(path, restore, true, window, cx);
    }
    fn navigate_scope(
        &mut self,
        path: PathBuf,
        restore: Option<page::View>,
        scan_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Deliberate navigation pauses any tour: the walk never pulls
        // the user back after they took over (manual reloads included,
        // since refresh may re-tier rows).
        self.pause_tours_manual();
        self.pending_analyze_root = None;
        let reload = path == self.page.path;
        if self.cleanup.executing() && reload {
            return;
        }
        if !reload {
            // A pending whole-drive confirmation belongs to the page
            // where it was requested; navigating away cancels it instead
            // of letting the confirmed scope drift to the new location.
            self.ai.whole_drive_confirm = None;
            self.ai.whole_drive_armed = None;
        }
        if !self.cleanup.executing() {
            self.cleanup.reset();
        }
        let live = !reload && self.scans.running.contains_key(&self.page.path);
        if !live {
            self.cancel(cx);
        }
        self.purpose_edit = None;
        self.jump = None;
        self.cursor = None;
        self.locations.hovered = None;
        self.locations.bin = None;
        self.group_tip = None;
        self.duplicate_check.reset();
        if self.page.sample() {
            self.basket.clear();
        }
        if reload {
            self.suggestions.invalidate(&path);
            self.tours.remove(&self.tour_drive_root(&path));
            self.ai.invalidate(&path);
            self.refresh.stop();
            self.prefs.start_allowed = false;
            self.basket.invalidate(&path);
            self.explicit_plan.invalidate_under(&path);
            self.indexes.invalidate(&path);
            self.findings.retain(|root, _| !scan::overlaps(root, &path));
            for cached in &self.cache {
                if scan::overlaps(&cached.path, &path) {
                    self.scans.cancel(&cached.path);
                }
            }
            self.cache.retain(|p| !scan::overlaps(&p.path, &path));
            self.drop_preloads_overlapping(&path);
        }
        self.panel = None;
        self.drill = Default::default();
        self.panel_target = false;
        self.resizing = None;
        self.page_id = self.page_id.wrapping_add(1);
        self.navigation = motion::navigation(&self.page.path, &path);
        self.page.offset = self.scroll.0.borrow().base_handle.offset().y.into();
        if !reload && path != self.page.path {
            let view = self.current_view();
            self.saved_views.remember(view);
        }
        let cached_page = self
            .cache
            .iter()
            .position(|p| p.path == path)
            .and_then(|i| self.cache.remove(i));
        let from_cache = cached_page.is_some();
        let mut target = cached_page.unwrap_or_else(|| Page::new(path.clone()));
        if !scan_new && target.status == Status::Loading && !self.scans.running.contains_key(&path)
        {
            target.status = Status::Unscanned;
        }
        // Clicking a folder whose preload is still in flight adopts that
        // very scan: its pump keeps feeding it, now as the current page.
        let adopted = self.preloads.adopt(&path);
        if let Some(token) = &adopted {
            self.stop = token.clone();
        }
        if reload {
            target.compare_with(&self.page);
            target.sort = self.page.sort;
            target.ascending = self.page.ascending;
            target.query = self.page.query.clone();
            target.filter = self.page.filter;
            // The live page's view wins over any older saved view.
            let _ = self.saved_views.take(&path);
        }
        if let Some(view) = restore {
            if !from_cache && !reload {
                // Remember the view before restore_view's rebuild can
                // normalize an advice filter on a not-yet-restored page;
                // the scan pump reapplies it once Recognition has
                // restored the analyzed gate (Ready branch).
                self.saved_views.remember(view.clone());
            }
            target.restore_view(view);
        } else if !reload
            && !from_cache
            && let Some(view) = self.saved_views.find(&path)
        {
            // The page was evicted from the bounded cache: rebuild its
            // last view instead of silently falling back to All. The
            // saved copy stays for the pump to reapply after the
            // analyzed gate is restored.
            target.restore_view(view);
        }
        if !reload {
            self.suggestions.remember(&mut self.page);
            self.suggestions.apply(&mut target, &self.keep);
        }
        // Every fresh install obeys the current product view's facet:
        // Cleanup carries an advice filter, Files never does. Reloads
        // keep the live page's already-normalized filter untouched.
        if !reload {
            target.filter = match (self.product_view, target.filter) {
                (ProductView::Cleanup, Filter::Both(a, _)) => Filter::Advice(a),
                (ProductView::Cleanup, Filter::Advice(_)) => target.filter,
                (ProductView::Cleanup, _) => Filter::Advice(Advice::Clean),
                (ProductView::Files, Filter::Both(_, k)) => Filter::Kind(k),
                (ProductView::Files, Filter::Advice(_)) => Filter::All,
                _ => target.filter,
            };
        }
        let old = std::mem::replace(&mut self.page, target);
        if !reload {
            self.cache
                .push_back(if live { old } else { old.for_history() });
            while self.cache.len() > 10
                || self.cache.iter().map(|p| p.entries.len()).sum::<usize>() > 150000
            {
                let Some(i) = self.cache.iter().position(|p| {
                    !self.scans.running.contains_key(&p.path)
                        && !self.preloads.running.contains_key(&p.path)
                }) else {
                    break;
                };
                self.cache.remove(i);
            }
        }
        self.scroll = UniformListScrollHandle::new();
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(self.page.offset)));
        self.search
            .update(cx, |s, cx| s.set_value(self.page.query.clone(), window, cx));
        window.focus(&self.focus, cx);
        // Any other in-flight preload belonged to the page just left;
        // cancel it so rapid switching never paints a stale sibling.
        self.cancel_background_preloads();
        if scan_new && self.page.status == Status::Unscanned {
            self.page.status = Status::Loading;
        }
        if self.page.status == Status::Loading
            && adopted.is_none()
            && !self.scans.running.contains_key(&self.page.path)
        {
            self.load(reload, cx);
        }
        if self.page.status == Status::Ready && !self.page.sample() {
            // Re-entering a Ready page from the bounded cache (or Back)
            // also gets the same non-blocking published-cache restore.
            let ready = self.page.path.clone();
            self.restore_ai_cache(ready, cx);
        }
        self.sync_duplicates(cx);
        self.scan_next(cx);
        self.schedule_preloads(cx);
        cx.notify();
    }
    fn can_go_back(&self) -> bool {
        self.jump.is_some() || !self.history.is_empty() || self.page.path.parent().is_some()
    }
    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.jump.is_some() {
            self.return_from_jump(window, cx);
        } else if let Some(view) = self.history.pop_back() {
            self.restore_location(view, window, cx);
        } else if let Some(path) = self.page.path.parent() {
            self.navigate(path.to_owned(), None, window, cx);
        }
    }
    fn restore_location(&mut self, view: page::View, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.path != view.path {
            self.navigate(view.path.clone(), Some(view), window, cx);
            return;
        }
        // Locating a selection can also temporarily change the current page.
        self.page.restore_view(view);
        self.cursor = None;
        self.locations.hovered = None;
        self.group_tip = None;
        self.sync_duplicates(cx);
        self.scroll = UniformListScrollHandle::new();
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(self.page.offset)));
        self.search
            .update(cx, |s, cx| s.set_value(self.page.query.clone(), window, cx));
        window.focus(&self.focus, cx);
        self.schedule_preloads(cx);
        cx.notify();
    }
    fn relist(&mut self, cx: &mut Context<Self>) {
        self.sync_duplicates(cx);
        if let Some(jump) = &mut self.jump {
            jump.stop_tracking();
        }
        self.locations.hovered = None;
        self.group_tip = None;
        self.cursor = None;
        self.page.rebuild();
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.schedule_preloads(cx);
        cx.notify();
    }
    fn show(&mut self, next: Option<Panel>, cx: &mut Context<Self>) {
        if next != Some(Panel::Preview) {
            self.preview_source_hint = None;
        } else {
            let opening = self.panel != Some(Panel::Preview) || !self.panel_target;
            let explicit = self.preview_source_hint.take();
            if opening || explicit.is_some() {
                let source = explicit.unwrap_or_else(|| self.view_selection_source());
                let drive = self.current_drive_root();
                if (self.preview_source != source || self.preview_drive != drive)
                    && !self.cleanup.executing()
                {
                    self.cleanup.reset();
                }
                self.preview_source = source;
                self.preview_drive = drive;
            }
        }
        if next != self.panel || !self.panel_target {
            self.change_drill(next, cx);
        }
        if next != self.panel {
            self.purpose_edit = None;
            self.keep_confirm_clear = false;
            self.pending_focus = None;
        }
        if matches!(next, Some(Panel::Preview | Panel::Keep)) {
            self.jump = None;
        }
        if self.wants_bin_stats(next) {
            self.refresh_bin(cx);
        } else {
            self.locations.bin = None;
        }
        if self.panel == Some(Panel::Preview) && next != self.panel && !self.cleanup.executing() {
            self.cleanup.reset();
        }
        if next == Some(Panel::Preview) && self.cleanup.idle() {
            self.begin_cleanup(false, cx);
        }
        self.panel_target = next.is_some();
        self.resizing = None;
        if next.is_some() {
            self.group_tip = None;
        }
        if next.is_some() && next != self.panel {
            if next == Some(Panel::Preview) {
                self.preview_page = 0;
            }
            self.detail = if self.panel.is_some() {
                motion::Reveal::new(0., 6.)
            } else {
                Default::default()
            };
            self.panel = next;
            self.pending_focus = next.map(|_| "close");
        }
        cx.notify();
    }
    /// Keep exactly one facet per product view: Cleanup owns the advice
    /// facet, Files owns the kind facet. Other views leave the page alone.
    pub(crate) fn normalize_filter_for_view(&mut self) {
        self.page.filter = match (self.product_view, self.page.filter) {
            (ProductView::Cleanup, Filter::Both(a, _)) => Filter::Advice(a),
            (ProductView::Cleanup, other @ (Filter::Advice(_) | Filter::Kind(_))) => match other {
                Filter::Kind(_) => Filter::Advice(Advice::Clean),
                _ => other,
            },
            (ProductView::Cleanup, Filter::All) => Filter::Advice(Advice::Clean),
            (ProductView::Files, Filter::Both(_, k)) => Filter::Kind(k),
            (ProductView::Files, Filter::Advice(_)) => Filter::All,
            _ => self.page.filter,
        };
    }
    pub(crate) fn set_product_view(&mut self, view: ProductView, cx: &mut Context<Self>) {
        let changed = view != self.product_view;
        if changed {
            self.pause_tours_manual();
            self.pending_analyze_root = None;
        }
        self.product_view = view;
        self.normalize_filter_for_view();
        if changed {
            self.show(None, cx);
        }
        if matches!(view, ProductView::Cleanup | ProductView::Files) {
            if self.page.status == Status::Unscanned {
                self.page.status = Status::Loading;
                self.load(false, cx);
            }
            self.relist(cx);
        } else {
            cx.notify();
        }
    }
    /// Jump to a real directory in file browsing. Callers in `ui::growth` /
    /// `ui::recovery` have no `Window`; Render drains the pending path and
    /// performs the ordinary `visit`, so Back returns to the origin page.
    pub(crate) fn open_product_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.product_view = ProductView::Files;
        self.pending_product_path = Some(path);
        cx.notify();
    }
    #[cfg(feature = "automation")]
    pub(crate) fn open_cleanup_advice(&mut self, advice: Advice, cx: &mut Context<Self>) {
        let changed = self.product_view != ProductView::Cleanup;
        self.product_view = ProductView::Cleanup;
        self.page.filter = Filter::Advice(advice);
        // This is a direct jump from an overview/scale number to the
        // full category: a hidden query from Files would silently empty
        // the list while the overview was counting the whole scope.
        self.page.query.clear();
        self.pending_search_clear = true;
        if changed {
            self.show(None, cx);
        }
        self.relist(cx);
    }
    #[cfg(feature = "automation")]
    pub(crate) fn open_cleanup_suggestions(&mut self, cx: &mut Context<Self>) {
        self.open_cleanup_advice(Advice::Clean, cx);
    }
    /// Manual takeover: every deliberate navigation, drive switch or
    /// cancel bumps the generation and pauses tours. A paused tour can
    /// be resumed explicitly; stale tour work can never jump back in.
    pub(crate) fn pause_tours_manual(&mut self) {
        self.deferred_scan_ready = None;
        self.deferred_direct_analyze = None;
        let target_hint = self.flow.last_target().cloned();
        self.flow.on_takeover(target_hint);
        self.visual.reset();
        self.close_question();
        self.tour_generation = self.tour_generation.wrapping_add(1);
        let generation = self.tour_generation;
        for tour in self.tours.values_mut() {
            if tour.generation != generation {
                tour.paused = true;
            }
        }
    }
    pub(crate) fn tour_drive_root(&self, scope: &Path) -> PathBuf {
        self.drives
            .iter()
            .find(|d| scope.starts_with(d))
            .cloned()
            .or_else(|| scope.ancestors().last().map(Path::to_path_buf))
            .unwrap_or_else(|| scope.to_path_buf())
    }
    /// Build (or rebuild) the proactive tour for a just-published scope.
    /// Only pages overlapping the scope contribute rows, so another
    /// drive's published results can never leak into this walk.
    pub(crate) fn start_tour_for(
        &mut self,
        root: &Path,
        extra: Option<&Page>,
        take_focus: bool,
        cx: &mut Context<Self>,
    ) {
        let drive = self.tour_drive_root(root);
        let pages: Vec<_> = std::iter::once(&self.page)
            .chain(self.cache.iter())
            .filter(|p| p.path.starts_with(root))
            .chain(extra)
            .collect();
        let built = proactive::build_tour(root.to_path_buf(), self.tour_generation, &pages);
        if take_focus {
            self.visual.reset();
            self.close_question();
            self.show(None, cx);
            self.product_view = ProductView::Overview;
            self.navigation = motion::Reveal::new(0., 12.);
        }
        let expired_plan = self.explicit_plan.invalidate_scope(&drive);
        if !expired_plan.is_empty() {
            self.cleanup.reset();
        }
        self.tours.remove(&drive);
        if let Some(mut t) = built {
            t.paused = !take_focus;
            let target = t
                .current()
                .and_then(|group| group.items.first().map(|entry| entry.path.clone()));
            self.tours.insert(drive, t);
            self.flow.remember_target(target);
            if take_focus {
                self.probe_archive_pairs(cx);
            }
        }
        cx.notify();
    }
    /// Save a just-published walk as paused without touching an existing
    /// tour, the explicit plan or an open preview. Used only when a result
    /// cannot legitimately take focus (e.g. the user is in another panel)
    /// and the drive has no tour yet.
    pub(crate) fn save_tour_paused(
        &mut self,
        root: &Path,
        extra: Option<&Page>,
        cx: &mut Context<Self>,
    ) {
        let drive = self.tour_drive_root(root);
        if self.tours.contains_key(&drive) {
            return;
        }
        let pages: Vec<_> = std::iter::once(&self.page)
            .chain(self.cache.iter())
            .filter(|p| p.path.starts_with(root))
            .chain(extra)
            .collect();
        if let Some(mut tour) =
            proactive::build_tour(root.to_path_buf(), self.tour_generation, &pages)
        {
            tour.paused = true;
            self.tours.insert(drive, tour);
            cx.notify();
        }
    }
    pub(crate) fn current_tour(&self) -> Option<&proactive::Tour> {
        let drive = self.current_drive_root()?;
        self.tours.get(&drive)
    }
    /// Start whole-drive AI analysis immediately after an explicit user click
    /// on 「开始 AI 分析」—never pauses to ask scope or consent again.
    pub(crate) fn start_direct_whole_drive_analysis(
        &mut self,
        drive_root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.ai.busy() || self.page.sample() {
            return;
        }
        if !self.auto_account_ready() {
            self.ai_preload_account(cx);
            self.deferred_direct_analyze = Some(drive_root);
            cx.notify();
            return;
        }
        if !self.ai_configured_for_auto(cx) {
            self.open_ai(None, cx);
            return;
        }
        self.pending_analyze_root = None;
        self.pending_direct_analyze = false;
        self.deferred_direct_analyze = None;
        self.flow.dismiss_consent();
        self.start_flow_analysis(drive_root, cx);
    }

    /// Overview hero 「开始 AI 分析」: always targets the full current drive directly
    /// and transitions straight into live AI analysis -> mechanical batch dial
    /// without prompting for scan scope or extra consent.
    pub(crate) fn scan_and_analyze_drive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self
            .current_drive_root()
            .unwrap_or_else(|| self.page.path.clone());
        if scope.as_os_str().is_empty() || self.page.sample() {
            return;
        }
        self.pause_tours_manual();
        self.pending_analyze_root = None;
        self.pending_direct_analyze = false;

        let on_drive_root = self.page.path == scope;
        if !on_drive_root || (self.page.status != Status::Ready && !self.page.busy()) {
            self.visit(scope.clone(), window, cx);
        }
        if self.page.path != scope || self.page.sample() {
            return;
        }
        if self.page.status == Status::Ready {
            self.start_direct_whole_drive_analysis(scope, cx);
        } else {
            self.flow.begin_scan(&scope);
            self.pending_analyze_root = Some(scope);
            self.pending_direct_analyze = true;
            cx.notify();
        }
    }
    #[allow(dead_code)]
    pub(crate) fn views_analyze_now(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.ai.busy() || self.page.sample() {
            return;
        }
        self.identify_run(
            dashao_huo::ai::RunMode::New,
            dashao_huo::ai::Reuse::Allowed,
            Some(root),
            cx,
        );
        // Whole-drive confirmation or missing configuration surfaces in
        // the AI panel; open it so the user sees the one action needed.
        if self.ai.active.is_none() {
            self.open_ai(None, cx);
        }
    }
    /// Title-bar drive switch: browsing contexts (Overview/Files/Cleanup)
    /// stay in their mode on the new root; snapshot views fall back to the
    /// new drive's overview instead of showing another drive's records.
    pub(crate) fn visit_drive(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pause_tours_manual();
        self.pending_analyze_root = None;
        if matches!(
            self.product_view,
            ProductView::Growth | ProductView::Recovery
        ) {
            self.product_view = ProductView::Overview;
        }
        self.visit_scope(path, self.product_view != ProductView::Overview, window, cx);
    }
    pub(crate) fn current_drive_root(&self) -> Option<PathBuf> {
        self.drives
            .iter()
            .find(|d| self.page.path.starts_with(d))
            .cloned()
            .or_else(|| self.page.path.ancestors().last().map(Path::to_path_buf))
    }
    fn toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.cleanup.executing() {
            return;
        }
        let Some(entry) = self.page.entries.get(i) else {
            return;
        };
        if !self.basket.contains(&entry.path)
            && (self.page.status != Status::Ready
                || self.page.browse_only(i)
                || self.basket.covered(&entry.path)
                || (!self.page.sample() && (!self.keep_loaded || self.keep_busy)))
        {
            return;
        }
        self.page.toggle_entry(i, &mut self.basket, &self.keep);
        self.selection_changed(cx);
        cx.notify();
    }
    fn toggle_result_group(&mut self, pos: usize, cx: &mut Context<Self>) {
        if self.page.toggle_group(pos) {
            self.locations.hovered = None;
            self.cursor = Some(pos);
            cx.notify();
        }
    }
    fn cursor_index(&self) -> Option<usize> {
        self.cursor.filter(|&i| i < self.page.row_count())
    }
    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.page.row_count() == 0 {
            self.cursor = None;
            return;
        }
        let Some(next) = self.page.next_row(self.cursor, delta) else {
            return;
        };
        self.cursor = Some(next);
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        let next_path = self
            .page
            .row_at(next)
            .and_then(TableRow::entry)
            .and_then(|i| self.page.entries.get(i))
            .filter(|e| e.is_dir)
            .map(|e| e.path.clone());
        if let Some(path) = next_path {
            self.promote_preload(path, cx);
        }
        cx.notify();
    }
    fn open_entry(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.page.row_at(i).and_then(TableRow::entry) else {
            self.toggle_result_group(i, cx);
            return;
        };
        let Some(entry) = self.page.entries.get(index) else {
            return;
        };
        if entry.is_dir && !locations::bin_root(&entry.path) {
            let path = entry.path.clone();
            self.visit(path, window, cx);
        } else {
            self.show(Some(Panel::Item(index)), cx);
        }
    }
    fn toggle_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some(pos) = self.cursor_index() {
            if let Some(i) = self.page.row_at(pos).and_then(TableRow::entry) {
                self.toggle(i, cx);
            } else {
                self.toggle_result_group(pos, cx);
            }
        }
    }
    fn detail_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some(pos) = self.cursor_index() {
            if let Some(i) = self.page.row_at(pos).and_then(TableRow::entry) {
                self.show(Some(Panel::Item(i)), cx);
            } else {
                self.toggle_result_group(pos, cx);
            }
        }
    }
}

fn main() {
    #[cfg(feature = "automation")]
    if let Some(code) = automation::try_run() {
        std::process::exit(code);
    }
    diagnostics::install();
    if elevation::relaunch() {
        return;
    }
    // Resolve the persisted language and theme before any window exists. A
    // corrupt or unknown value falls back to the original defaults without
    // rewriting settings.json.
    let (startup_lang, startup_theme) = preferences::startup_ui();
    i18n::set_lang(startup_lang);
    theme::set_active(startup_theme);
    gpui_kit::application()
        .with_assets(BrowserAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            launch::open(cx);
        });
}

#[cfg(test)]
mod preload_tests {
    use super::{PRELOAD_MAX, Path, PathBuf, Preloads, VecDeque};
    use std::sync::{Arc, atomic::Ordering};
    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }
    #[core::prelude::v1::test]
    fn offer_dedupes_caps_and_skips_running() {
        let mut p = Preloads::default();
        let running = p.begin(PathBuf::from("run"));
        p.offer(paths(&["run", "a", "b", "a", "c", "d", "e", "f", "g"]));
        assert_eq!(
            p.queue,
            VecDeque::from(paths(&["a", "b", "c", "d", "e", "f"]))
        );
        assert!(!running.load(Ordering::Relaxed));
    }
    #[core::prelude::v1::test]
    fn promote_jumps_queue_and_caps_tail() {
        let mut p = Preloads::default();
        p.offer(paths(&["a", "b", "c", "d", "e", "f"]));
        p.promote(Path::new("d"));
        assert_eq!(p.front(), Some(PathBuf::from("d")));
        p.promote(Path::new("z"));
        assert_eq!(p.front(), Some(PathBuf::from("z")));
        assert_eq!(p.queue.len(), PRELOAD_MAX);
        assert!(!p.queue.contains(&PathBuf::from("f")));
    }
    #[core::prelude::v1::test]
    fn adopt_keeps_token_alive_and_removes_only_that_path() {
        let mut p = Preloads::default();
        let token = p.begin(PathBuf::from("click"));
        p.begin(PathBuf::from("sibling"));
        p.offer(paths(&["click", "sibling", "other"]));
        let adopted = p.adopt(Path::new("click")).unwrap();
        assert!(Arc::ptr_eq(&adopted, &token));
        assert!(!adopted.load(Ordering::Relaxed));
        assert!(!p.running.contains_key(Path::new("click")));
        assert!(p.running.contains_key(Path::new("sibling")));
        assert!(!p.queue.contains(&PathBuf::from("click")));
    }
    #[core::prelude::v1::test]
    fn cancel_all_stops_tokens_clears_queue_and_reports_paths() {
        let mut p = Preloads::default();
        let a = p.begin(PathBuf::from("a"));
        let b = p.begin(PathBuf::from("b"));
        p.offer(paths(&["c", "d"]));
        let cancelled = p.cancel_all();
        assert_eq!(cancelled.len(), 2);
        assert!(a.load(Ordering::Acquire) && b.load(Ordering::Acquire));
        assert!(p.queue.is_empty() && !p.busy());
    }
    #[core::prelude::v1::test]
    fn drop_overlapping_only_cancels_the_changed_branch() {
        let mut p = Preloads::default();
        let hit = p.begin(PathBuf::from(r"Q:\keep\gone\child"));
        let miss = p.begin(PathBuf::from(r"Q:\keep\safe"));
        p.offer(paths(&[r"Q:\keep\gone", r"Q:\keep\safe", r"Q:\other"]));
        let cancelled = p.drop_overlapping(Path::new(r"Q:\keep\gone"));
        assert_eq!(cancelled, paths(&[r"Q:\keep\gone\child"]));
        assert!(hit.load(Ordering::Acquire));
        assert!(!miss.load(Ordering::Relaxed));
        // `safe` was running, so offer never queued it; only the changed
        // branch leaves the queue.
        assert_eq!(p.queue, VecDeque::from(paths(&[r"Q:\other"])));
    }
    #[core::prelude::v1::test]
    fn saved_views_restore_the_filter_after_cache_eviction() {
        use super::{Advice, Filter, Page, SavedViews, Update, model};
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![model::Entry {
            name: "Cache".into(),
            path: root.join("Cache"),
            is_dir: true,
            size: 10,
            complete: true,
            modified: None,
            kind: model::Kind::Cache,
            advice: Advice::Clean,
        }]));
        page.apply(Update::Done);
        page.mark_ai_analyzed();
        page.filter = Filter::Advice(Advice::Clean);
        let mut saved = SavedViews::default();
        saved.remember(page.view(0.));
        // Even if the page itself was evicted, forward navigation
        // restores its last view onto the rebuilt page. The pump
        // reapplies it after Recognition restores the analyzed gate,
        // which is what lets the advice filter survive project().
        let mut rebuilt = Page::new(root.clone());
        rebuilt.apply(Update::Listed(vec![model::Entry {
            name: "Cache".into(),
            path: root.join("Cache"),
            is_dir: true,
            size: 10,
            complete: true,
            modified: None,
            kind: model::Kind::Cache,
            advice: Advice::Clean,
        }]));
        rebuilt.apply(Update::Done);
        rebuilt.mark_ai_analyzed();
        let view = saved.take(&root).expect("saved view");
        rebuilt.restore_view(view);
        assert_eq!(rebuilt.filter, Filter::Advice(Advice::Clean));
        assert!(saved.take(&root).is_none());
    }
    #[core::prelude::v1::test]
    fn product_views_are_stable_and_default_to_overview() {
        use super::{Filter, Page, ProductView};
        assert_eq!(ProductView::default(), ProductView::Overview);
        let labels: Vec<_> = ProductView::ALL.iter().map(|v| v.label()).collect();
        assert_eq!(labels.len(), 3);
        for (i, a) in labels.iter().enumerate() {
            assert!(!labels[..i].contains(a), "duplicate nav label {a}");
        }
        // Files never carries the advice facet; Cleanup always does.
        // (Filter normalization itself is exercised through Browser, which
        // needs a window; here we pin the facet mapping it relies on.)
        let mut page = Page::new(PathBuf::from(r"Q:\"));
        page.filter = Filter::Both(super::Advice::Clean, super::model::Kind::Cache);
        assert!(page.filter.active(Filter::Advice(super::Advice::Clean)));
        assert!(page.filter.active(Filter::Kind(super::model::Kind::Cache)));
    }
    #[core::prelude::v1::test]
    fn front_and_pop_skip_settled_paths() {
        let mut p = Preloads::default();
        p.offer(paths(&["a", "b"]));
        assert_eq!(p.front(), Some(PathBuf::from("a")));
        p.pop(Path::new("b"));
        assert_eq!(p.queue.len(), 2);
        p.pop(Path::new("a"));
        assert_eq!(p.front(), Some(PathBuf::from("b")));
    }
}
