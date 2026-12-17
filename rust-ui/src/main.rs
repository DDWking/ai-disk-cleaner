#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use dashao_huo::tr;
use dashao_huo::{basket::Basket, i18n, keep::KeepList, model, page, scan};
#[cfg(feature = "automation")]
mod automation;
mod cleanup;
mod diagnostics;
mod elevation;
mod inspect;
mod launch;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use inspect::DuplicateCheck;
mod locations;
mod motion;
mod placement;
mod preferences;
mod recognition;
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
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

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
    history: VecDeque<page::View>,
    indexes: scan::IndexCache,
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
    close_when_idle: bool,
    logo: Arc<Image>,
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
    }
}
impl Browser {
    fn new(window: &mut Window, cx: &mut Context<Self>, panel_width: f32) -> Self {
        placement::save_on_close(window, cx);
        let targets = launch::Targets::discover();
        let automatic = targets.automatic;
        let mut browser = Self::with_targets(window, cx, panel_width, targets);
        browser.update_keep(None, cx);
        browser.load(false, cx);
        browser.load_preferences(automatic, cx);
        browser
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
            history: VecDeque::new(),
            indexes: Default::default(),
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
            close_when_idle: false,
            logo: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../../src/AiDiskCleaner/Assets/logo-256.png").to_vec(),
            )),
            _subscription: subscription,
        }
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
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
                                this.restore_ai_cache(path, cx);
                            }
                            this.refresh_ai_checkpoint(cx);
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
            self.basket.protect(&self.keep);
            self.duplicate_check.reset();
            self.page.refresh_protection(&self.keep);
            for p in &mut self.cache {
                p.refresh_protection(&self.keep);
            }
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
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn load(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.load_path(self.page.path.clone(), refresh, cx);
    }
    fn load_path(&mut self, dir: PathBuf, refresh: bool, cx: &mut Context<Self>) {
        let disk = self.drives.contains(&dir);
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
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                if stop.load(Ordering::Relaxed) {
                    let _ = this.update(cx, |this, cx| this.scan_next(cx));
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
                        } else if disk
                            && let Some(page) = this.cache.iter_mut().find(|p| p.path == path)
                        {
                            page
                        } else {
                            this.scans.cancel(&path);
                            this.scan_next(cx);
                            return false;
                        };
                        let mut indexed = false;
                        for msg in batch {
                            if let Update::Indexed(index) = msg {
                                this.indexes.remember(index);
                                indexed = true;
                                continue;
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
                            if current {
                                this.suggestions.apply(page, &this.keep);
                            }
                        }
                        let busy = page.busy();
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
                        if ready {
                            this.restore_ai_cache(path.clone(), cx);
                            this.refresh_ai_checkpoint(cx);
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
    fn current_view(&self) -> page::View {
        self.page
            .view(self.scroll.0.borrow().base_handle.offset().y.into())
    }
    fn visit(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Only deliberate forward navigation creates a return point. A refresh,
        // background scan, preview jump or Back must not push another stop.
        if path != self.page.path {
            if self.history.len() >= 64 {
                self.history.pop_front();
            }
            self.history.push_back(self.current_view());
        }
        self.navigate(path, None, window, cx);
    }
    fn navigate(
        &mut self,
        path: PathBuf,
        restore: Option<page::View>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reload = path == self.page.path;
        if self.cleanup.executing() && reload {
            return;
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
            self.ai.invalidate(&path);
            self.refresh.stop();
            self.prefs.start_allowed = false;
            self.basket.invalidate(&path);
            self.indexes.invalidate(&path);
            for cached in &self.cache {
                if scan::overlaps(&cached.path, &path) {
                    self.scans.cancel(&cached.path);
                }
            }
            self.cache.retain(|p| !scan::overlaps(&p.path, &path));
        }
        self.panel = None;
        self.drill = Default::default();
        self.panel_target = false;
        self.resizing = None;
        self.page_id = self.page_id.wrapping_add(1);
        self.navigation = motion::navigation(&self.page.path, &path);
        self.page.offset = self.scroll.0.borrow().base_handle.offset().y.into();
        let mut target = self
            .cache
            .iter()
            .position(|p| p.path == path)
            .and_then(|i| self.cache.remove(i))
            .unwrap_or_else(|| Page::new(path));
        if reload {
            target.compare_with(&self.page);
            target.sort = self.page.sort;
            target.ascending = self.page.ascending;
            target.query = self.page.query.clone();
            target.filter = self.page.filter;
        }
        if let Some(view) = restore {
            target.restore_view(view);
        }
        if !reload {
            self.suggestions.remember(&mut self.page);
            self.suggestions.apply(&mut target, &self.keep);
        }
        let old = std::mem::replace(&mut self.page, target);
        if !reload {
            self.cache
                .push_back(if live { old } else { old.for_history() });
            while self.cache.len() > 10
                || self.cache.iter().map(|p| p.entries.len()).sum::<usize>() > 150000
            {
                let Some(i) = self
                    .cache
                    .iter()
                    .position(|p| !self.scans.running.contains_key(&p.path))
                else {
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
        if self.page.status == Status::Loading && !self.scans.running.contains_key(&self.page.path)
        {
            self.load(reload, cx);
        }
        self.sync_duplicates(cx);
        self.scan_next(cx);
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
        cx.notify();
    }
    fn show(&mut self, next: Option<Panel>, cx: &mut Context<Self>) {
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
    fn toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.cleanup.executing() {
            return;
        }
        let Some(entry) = self.page.entries.get(i) else {
            return;
        };
        if !self.basket.contains(&entry.path)
            && (self.page.status != Status::Ready
                || (!self.page.sample() && (!self.keep_loaded || self.keep_busy)))
        {
            return;
        }
        self.basket.toggle(entry, &self.keep);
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
