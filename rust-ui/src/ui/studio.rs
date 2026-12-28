use super::*;
use crate::proactive::Tour;
use std::time::{Duration, Instant};

pub(super) struct DialVisualState {
    pub dial_rot_from: f32,
    pub dial_rot_to: f32,
    pub dial_rot_at: Instant,
    pub blade_pop_at: Instant,
    pub radar_slice_at: Instant,
    pub cleared_pulse_at: Option<Instant>,
    pub departing_sector: Option<(f32, f32, bool, Instant)>,
    pub rewinding_sector: Option<(f32, f32, bool, Instant)>,
    pub hover_intent: ai_dial::HoverIntent,
    pub hovered_sector: Option<usize>,
    pub hovered_sector_since: Instant,
    pub mouse_light_deg: f32,
    pub card_cursor_local: Option<(f32, f32)>,
    pub clean_btn_sheen_at: Option<Instant>,
    pub last_wheel_at: Instant,
    pub drag_last_deg: Option<(f32, f32)>, // (last_pointer_deg, total_moved_deg)
    pub hovered_wall_group: Option<usize>,
    pub chain_swallow_queue: Vec<(usize, usize)>, // (group_idx, pos_in_batch)
    pub chain_swallow_last_at: Instant,
    pub orb_vault_open: bool,
    pub ai_agent: ai_dial::FloatingAi,
    pub last_synced_key: Option<(u64, usize, usize)>,
}

impl Default for DialVisualState {
    fn default() -> Self {
        let now = Instant::now();
        let settled = now.checked_sub(Duration::from_secs(5)).unwrap_or(now);
        Self {
            dial_rot_from: 0.0,
            dial_rot_to: 0.0,
            dial_rot_at: settled,
            blade_pop_at: settled,
            radar_slice_at: settled,
            cleared_pulse_at: None,
            departing_sector: None,
            rewinding_sector: None,
            hover_intent: ai_dial::HoverIntent::None,
            hovered_sector: None,
            hovered_sector_since: settled,
            mouse_light_deg: -45.0,
            card_cursor_local: None,
            clean_btn_sheen_at: None,
            last_wheel_at: settled,
            drag_last_deg: None,
            hovered_wall_group: None,
            chain_swallow_queue: Vec::new(),
            chain_swallow_last_at: settled,
            orb_vault_open: false,
            ai_agent: ai_dial::FloatingAi::default(),
            last_synced_key: None,
        }
    }
}

impl DialVisualState {
    pub(super) fn current_rotation(&self) -> f32 {
        let t = (self.dial_rot_at.elapsed().as_secs_f32() / ai_dial::DIAL_ROT_SECS).clamp(0., 1.);
        let u = 1.0 - t;
        let ease = 1.0 - u * u * u * u * u;
        self.dial_rot_from + (self.dial_rot_to - self.dial_rot_from) * ease
    }

    pub(super) fn spin_to(&mut self, target_deg: f32, snap: bool) {
        let now = Instant::now();
        if snap {
            self.dial_rot_from = target_deg - 30.0;
            self.dial_rot_to = target_deg;
        } else {
            let cur = self.current_rotation();
            let delta = ((target_deg - cur + 540.0).rem_euclid(360.0)) - 180.0;
            self.dial_rot_from = cur;
            self.dial_rot_to = cur + delta;
        }
        self.dial_rot_at = now;
        self.blade_pop_at = now;
    }

    pub(super) fn needs_animation(&self) -> bool {
        let now_el = |t: Instant| t.elapsed().as_secs_f32();
        now_el(self.dial_rot_at) < ai_dial::DIAL_ROT_SECS
            || now_el(self.blade_pop_at) < ai_dial::BLADE_POP_SECS
            || now_el(self.radar_slice_at) < ai_dial::RADAR_SLICE_SECS
            || self
                .cleared_pulse_at
                .is_some_and(|t| now_el(t) < ai_dial::CLEARED_PULSE_SECS)
            || self
                .departing_sector
                .is_some_and(|(_, _, _, t)| now_el(t) < ai_dial::DEPART_SLICE_SECS)
            || self
                .rewinding_sector
                .is_some_and(|(_, _, _, t)| now_el(t) < ai_dial::REWIND_SLICE_SECS)
            || self
                .clean_btn_sheen_at
                .is_some_and(|t| now_el(t) < ai_dial::SHEEN_SECS)
            || !self.chain_swallow_queue.is_empty()
            || self.ai_agent.absorb_state().is_some()
            || self.ai_agent.spit_progress().is_some()
            || self.ai_agent.scan_pulse_progress().is_some()
    }
}

#[derive(Default)]
pub(crate) struct VisualState {
    stamp: Option<(usize, bool)>,
    pub(super) capacity: HashMap<PathBuf, (u64, u64)>,
    capacity_stamp: Option<(PathBuf, usize, bool)>,
    capacity_pending: std::collections::HashSet<PathBuf>,
    start: Option<Instant>,
    pub(super) phase: f32,
    pub(super) pulse: f32,
    pub(super) reduced: bool,
    pub(super) inspect: Option<PathBuf>,
    pub(super) ring_hovered: Option<usize>,
    pub(super) orb_hovered: bool,
    pub(super) mft_card_cursor: Option<(usize, f32, f32)>,
    pub(super) mft_orb: ai_dial::FloatingAi,
    pub(super) analyze_started_at: Option<Instant>,
    pub(super) analyze_displayed_progress: f32,
    pub(super) analyze_last_step: Option<Instant>,
    pub(super) analyze_block_absorbed_at: [Option<Instant>; 6],
    pub(super) dial: DialVisualState,
    /// Completed read-only ZIP-vs-directory reports, one per probed folder.
    /// Keeping them per path lets the proactive walk check every matching
    /// pair (and revisit them) instead of only the first directory.
    pub(super) compare: HashMap<PathBuf, dashao_huo::archive_content_check::ArchiveCheckReport>,
    /// In-flight probes, keyed by folder; each owns a cancellation token.
    pub(super) comparing: HashMap<PathBuf, Arc<AtomicBool>>,
    pub(super) plan: bool,
    pub(crate) compare_open: Option<PathBuf>,
}
impl VisualState {
    pub(crate) fn reset(&mut self) {
        self.start = None;
        self.inspect = None;
        self.compare.clear();
        self.compare_open = None;
        for (_, stop) in self.comparing.drain() {
            stop.store(true, Ordering::Relaxed);
        }
        self.plan = false;
        self.mft_card_cursor = None;
        self.analyze_started_at = None;
        self.analyze_displayed_progress = 0.0;
        self.analyze_last_step = None;
        self.analyze_block_absorbed_at = [None; 6];
        self.dial.orb_vault_open = false;
        self.dial.last_synced_key = None;
        self.dial.hover_intent = ai_dial::HoverIntent::None;
        self.dial.hovered_sector = None;
        self.dial.hovered_wall_group = None;
        self.dial.chain_swallow_queue.clear();
    }
    pub(crate) fn restart_motion(&mut self) {
        if !self.reduced {
            self.start = None;
            self.phase = 0.;
        }
    }
    pub(super) fn stop_comparing(&mut self, path: &Path) {
        if let Some(stop) = self.comparing.remove(path) {
            stop.store(true, Ordering::Relaxed);
        }
    }
    /// Arrival of the in-place answer card, matched to cd-proactive's
    /// `answer-in` (0.38s, 7-9px rise) while ring/compare motion keeps the
    /// shared 0.66s phase for arc drawing and diff lines.
    pub(super) fn answer_phase(&self) -> f32 {
        if self.reduced {
            1.
        } else {
            (self.phase * (0.66 / 0.38)).min(1.)
        }
    }
    pub(super) fn update(&mut self, id: usize, ready: bool, w: &mut Window, cx: &App) {
        self.reduced = cx.reduce_motion();
        if self.stamp != Some((id, ready)) {
            self.stamp = Some((id, ready));
            self.start = None;
        }
        let now = cx.background_executor().now();
        let elapsed = now
            .saturating_duration_since(*self.start.get_or_insert(now))
            .as_secs_f32();
        self.phase = if self.reduced {
            1.
        } else {
            (elapsed / 0.66).min(1.)
        };
        self.pulse = if self.reduced {
            0.
        } else {
            // cd-proactive's ring sweep / audit strip run at 1.3s.
            (elapsed / 1.3).fract()
        };
        if self.phase < 1. && !self.reduced {
            w.request_animation_frame()
        }
    }
}
impl Browser {
    /// Capacity is informational and may block in a storage driver. The
    /// overview paints before this returns, and at most one read per drive
    /// can be pending even when the user switches back and forth.
    pub(super) fn load_overview_capacity(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.current_drive_root() else {
            return;
        };
        if root.as_os_str().is_empty() {
            return;
        }
        let stamp = (
            root.clone(),
            self.page_id,
            self.page.status == Status::Ready,
        );
        if self.visual.capacity_stamp.as_ref() == Some(&stamp)
            || !self.visual.capacity_pending.insert(root.clone())
        {
            return;
        }
        self.visual.capacity_stamp = Some(stamp);
        let target = root.clone();
        let job = cx
            .background_executor()
            .spawn(async move { overview::disk_space(&target) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.visual.capacity_pending.remove(&root);
                if let Some(result) = result {
                    this.visual.capacity.insert(root, result);
                } else {
                    this.visual.capacity.remove(&root);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
/// Drives are labelled by role without inventing volume names: the Windows
/// system drive is "系统盘", other fixed drives are "数据盘".
pub(super) fn drive_role(path: &std::path::Path) -> &'static str {
    let root = path.to_string_lossy();
    let root = root.trim_end_matches(['\\', '/']);
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    if root.eq_ignore_ascii_case(system.trim_end_matches(['\\', '/'])) {
        tr!("系统盘")
    } else {
        tr!("数据盘")
    }
}

pub(super) fn tile() -> Div {
    column()
        .flex_shrink_0()
        .rounded(px(18.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(WHITE))
        .shadow_sm()
}
pub(super) fn muted() -> Div {
    div().text_color(rgb(MUTED)).text_size(px(12.))
}
pub(super) fn strong(size: f32) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).text_size(px(size))
}
pub(super) fn spark(color: u32, size: f32) -> Div {
    div().size(px(size)).flex_shrink_0().child(
        canvas(
            |_, _, _| (),
            move |b, _, w, _| {
                let p =
                    |x: f32, y: f32| point(b.origin.x + px(x * size), b.origin.y + px(y * size));
                let mut path = PathBuilder::fill();
                for (x, y, r) in [(0.44, 0.55, 0.45), (0.84, 0.16, 0.16)] {
                    path.move_to(p(x, y - r));
                    path.curve_to(p(x + r, y), p(x + 0.14 * r, y - 0.14 * r));
                    path.curve_to(p(x, y + r), p(x + 0.14 * r, y + 0.14 * r));
                    path.curve_to(p(x - r, y), p(x - 0.14 * r, y + 0.14 * r));
                    path.curve_to(p(x, y - r), p(x - 0.14 * r, y - 0.14 * r));
                    path.close();
                }
                if let Ok(path) = path.build() {
                    w.paint_path(path, rgb(color))
                }
            },
        )
        .size_full(),
    )
}
pub(super) fn badge(symbol: IconName, accent: bool) -> Div {
    row()
        .justify_center()
        .size(px(32.))
        .flex_shrink_0()
        .rounded(px(9.))
        .bg(rgb(if accent { 0xfff1e7 } else { 0xf3f5f7 }))
        .child(icon(symbol, if accent { ORANGE } else { 0x8591a3 }))
}
impl Browser {
    pub(super) fn studio_tour(&self) -> Option<&Tour> {
        self.current_tour()
            .filter(|t| !t.paused && self.product_view == ProductView::Overview)
    }
    pub(super) fn studio_view(&self) -> ProductView {
        if self
            .studio_tour()
            .is_some_and(|t| !t.finished && !self.visual.plan)
        {
            ProductView::Files
        } else {
            self.product_view
        }
    }
    pub(super) fn inline_asking(&self) -> bool {
        self.studio_tour().is_some_and(|t| !t.finished)
            && !self.visual.plan
            && self.ask_context.is_some()
            && self.visual.compare_open.is_none()
    }
    pub(super) fn primary(
        &self,
        key: &'static str,
        text: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let text = text.into();
        self.btn(key, text.clone(), cx)
            .rounded(px(10.))
            .px(px(17.))
            .h(px(38.))
            .bg(rgb(ORANGE))
            .text_color(rgb(WHITE))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.bg(rgb(LIGHT.orange_hover)))
            .shadow_sm()
            .child(text)
    }
    pub(super) fn secondary(
        &self,
        key: &'static str,
        text: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn(key, text, cx)
            .rounded(px(9.))
            .px(px(13.))
            .h(px(36.))
            .border_1()
            .border_color(rgb(0xdde1e7))
            .bg(rgb(WHITE))
            .child(text)
    }
    pub(super) fn drive_cards(&self, cx: &mut Context<Self>) -> Div {
        column()
            .mx(px(5.))
            .mt(px(6.))
            .pt(px(22.))
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(muted().pl(px(12.)).pb(px(4.)).child(tr!("本机磁盘")))
            .children(self.drives.iter().enumerate().map(|(i, d)| {
                let path = d.clone();
                let name = launch::name(d);
                let active = self.page.path.starts_with(d);
                let cap = self.visual.capacity.get(d).copied();
                self.wired(
                    &format!("drive-{i}"),
                    column()
                        .id(("drive", i))
                        .p(px(14.))
                        .gap(px(7.))
                        .cursor_pointer()
                        .rounded(px(13.))
                        .border_1()
                        .border_color(rgb(SIDE))
                        .when(active, |s| {
                            s.bg(rgb(WHITE)).border_color(rgb(LINE)).shadow_sm()
                        })
                        .when(!active, |s| s.hover(|s| s.bg(rgb(WHITE))))
                        .child(
                            row()
                                .gap(px(10.))
                                .child(icon(IconName::HardDrive, if active { INK } else { MUTED }))
                                .child(strong(13.).child(format!("{} {}", drive_role(d), name))),
                        )
                        .when_some(cap, |s, (total, free)| {
                            s.child(
                                div()
                                    .ml(px(26.))
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(rgb(0xe6e7e8))
                                    .child(
                                        div()
                                            .rounded_full()
                                            .h_full()
                                            .bg(rgb(if active { ORANGE } else { 0x9ca6b4 }))
                                            .w(relative(1. - free as f32 / total as f32)),
                                    ),
                            )
                            .child(muted().pl(px(26.)).child(tr!("{} 可用", bytes(free))))
                        }),
                    name,
                    cx,
                )
                .role(Role::Tab)
                .aria_selected(active)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.page.path != path {
                        this.visit_drive(path.clone(), w, cx)
                    }
                    w.focus(&this.focus, cx)
                }))
            }))
    }
    pub(super) fn compact_drives(&self, cx: &mut Context<Self>) -> Div {
        column()
            .w_full()
            .mt(px(4.))
            .pt(px(8.))
            .gap(px(4.))
            .border_t_1()
            .border_color(rgb(LINE))
            .children(self.drives.iter().enumerate().map(|(i, d)| {
                let path = d.clone();
                let key_path = path.clone();
                let name = launch::name(d);
                let tip: SharedString = format!("{} {}", drive_role(d), name).into();
                let active = self.page.path.starts_with(d);
                self.wired(
                    &format!("drive-{i}"),
                    column()
                        .id(("drive", i))
                        .cursor_pointer()
                        .w_full()
                        .h(px(40.))
                        .items_center()
                        .justify_center()
                        .gap(px(1.))
                        .rounded(px(11.))
                        .when(active, |s| s.bg(rgb(TINT)).text_color(rgb(RUST)))
                        .when(!active, |s| s.hover(|s| s.bg(rgb(LIGHT.row_hover)))),
                    tip.clone(),
                    cx,
                )
                .role(Role::Tab)
                .aria_selected(active)
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .child(icon(
                    IconName::HardDrive,
                    if active { ORANGE } else { MUTED },
                ))
                .child(
                    div()
                        .text_size(px(10.))
                        .line_height(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate_drive(path.clone(), window, cx);
                }))
                .on_key_down(cx.listener(
                    move |this, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.activate_drive(key_path.clone(), window, cx);
                        }
                    },
                ))
            }))
    }
    pub(super) fn side_tools(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        if compact {
            let ai_label = if self.ai.busy() {
                tr!("识别中…")
            } else {
                tr!("AI 分析")
            };
            let ai_busy = self.ai.busy();
            return column()
                .px(px(10.))
                .pb(px(12.))
                .flex_shrink_0()
                .gap(px(6.))
                .child(
                    self.btn("ai-panel", ai_label, cx)
                        .w_full()
                        .px_0()
                        .h(px(32.))
                        .justify_center()
                        .tooltip(move |w, cx| Tooltip::new(ai_label).build(w, cx))
                        .child(icon(
                            IconName::Sparkles,
                            if ai_busy { ORANGE } else { MUTED },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.open_ai(None, cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.open_ai(None, cx);
                            }
                        })),
                )
                .child(
                    column()
                        .pt(px(8.))
                        .gap(px(4.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .child(
                            self.btn("preferences", tr!("设置"), cx)
                                .w_full()
                                .px_0()
                                .h(px(32.))
                                .justify_center()
                                .tooltip(|w, cx| Tooltip::new(tr!("设置")).build(w, cx))
                                .child(icon(IconName::Settings, MUTED))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show(Some(Panel::Preferences), cx)
                                }))
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.show(Some(Panel::Preferences), cx);
                                    }
                                })),
                        )
                        .child(
                            self.btn("manage-keep", tr!("白名单"), cx)
                                .w_full()
                                .px_0()
                                .h(px(32.))
                                .justify_center()
                                .tooltip(|w, cx| Tooltip::new(tr!("白名单")).build(w, cx))
                                .child(icon(IconName::Lock, MUTED))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.show(Some(Panel::Keep), cx)),
                                )
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.show(Some(Panel::Keep), cx);
                                    }
                                })),
                        )
                        .child(
                            self.btn("scan-info", tr!("扫描信息"), cx)
                                .w_full()
                                .px_0()
                                .h(px(32.))
                                .justify_center()
                                .tooltip(|w, cx| Tooltip::new(tr!("扫描信息")).build(w, cx))
                                .child(icon(IconName::Info, MUTED))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.show(Some(Panel::Scan), cx)),
                                )
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.show(Some(Panel::Scan), cx);
                                    }
                                })),
                        ),
                );
        }
        column()
            .px(px(14.))
            .pb(px(12.))
            .flex_shrink_0()
            .gap(px(9.))
            .child(
                self.btn("ai-panel", tr!("AI 分析"), cx)
                    .justify_start()
                    .gap(px(10.))
                    .text_color(rgb(MUTED))
                    .child(div().size(px(7.)).rounded_full().bg(rgb(if self.ai.busy() {
                        ORANGE
                    } else {
                        0x9ba4b1
                    })))
                    .child(if self.ai.busy() {
                        tr!("识别中…")
                    } else {
                        tr!("AI 分析")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.open_ai(None, cx))),
            )
            .child(
                row()
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        self.btn("preferences", tr!("设置"), cx)
                            .child(icon(IconName::Settings, MUTED))
                            .child(tr!("设置"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show(Some(Panel::Preferences), cx)
                            })),
                    )
                    .child(div().flex_1())
                    .children(
                        [
                            ("manage-keep", tr!("白名单"), IconName::Lock, Panel::Keep),
                            ("scan-info", tr!("扫描信息"), IconName::Info, Panel::Scan),
                        ]
                        .into_iter()
                        .map(|(id, name, ico, p)| {
                            self.btn(id, name, cx)
                                .px(px(7.))
                                .child(icon(ico, MUTED))
                                .tooltip(move |w, cx| Tooltip::new(name).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| this.show(Some(p), cx)))
                        }),
                    ),
            )
    }
    pub(super) fn title_bar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let files = matches!(self.product_view, ProductView::Files | ProductView::Cleanup);
        let compact = compact_window(window);
        let tour = self.studio_tour();
        let title = self.studio_view().label();
        let busy = self.page.busy();
        let probing = !self.visual.comparing.is_empty();
        TitleBar::new()
            .h(px(66.))
            .pl_0()
            .bg(rgb(WHITE))
            .border_color(rgb(LINE))
            .child(
                row()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .pr(px(16.))
                    .gap(px(12.))
                    .child(
                        row()
                            .w(px(rail_width(compact)))
                            .h_full()
                            .flex_shrink_0()
                            .border_r_1()
                            .border_color(rgb(LINE))
                            .bg(rgb(SIDE))
                            .when(compact, |s| s.justify_center())
                            .when(!compact, |s| s.pl(px(25.)).gap(px(11.)))
                            .child(
                                row()
                                    .justify_center()
                                    .size(px(32.))
                                    .rounded(px(10.))
                                    .bg(rgb(ORANGE))
                                    .shadow_sm()
                                    .child(spark(WHITE, 25.)),
                            )
                            .when(!compact, |s| s.child(strong(19.).child(tr!("大扫货")))),
                    )
                    .child(
                        strong(17.)
                            .pl(px(if compact { 6. } else { 24. }))
                            .child(title),
                    )
                    .when(tour.is_some() && !compact, |s| {
                        s.child(muted().child("/  ")).child(muted().child(
                            if self.studio_view() == ProductView::Files {
                                tr!("逐组带看")
                            } else {
                                tr!("清理方案")
                            },
                        ))
                    })
                    .child(div().flex_1().min_w_0())
                    .when(files, |s| {
                        s.child(
                            div()
                                .occlude()
                                .w(px(if compact { 124. } else { 186. }))
                                .child(
                                    Input::new(&self.search)
                                        .small()
                                        .cleanable(true)
                                        .accessibility_id("search"),
                                ),
                        )
                    })
                    .when(!matches!(self.product_view, ProductView::Overview), |s| {
                        s.child(
                            self.btn(
                                "action",
                                if busy {
                                    tr!("停止")
                                } else {
                                    tr!("重新扫描")
                                },
                                cx,
                            )
                            .occlude()
                            .child(icon(
                                if busy {
                                    IconName::X
                                } else {
                                    IconName::RefreshCw
                                },
                                MUTED,
                            ))
                            .on_click(cx.listener(|this, _, w, cx| {
                                if this.page.busy() {
                                    this.cancel(cx)
                                } else {
                                    this.visit(this.page.path.clone(), w, cx)
                                }
                            })),
                        )
                    })
                    .when(tour.is_some() && probing && !compact, |s| {
                        s.child(
                            row()
                                .gap(px(7.))
                                .child(div().size(px(7.)).rounded_full().bg(rgb(ORANGE)))
                                .child(
                                    strong(13.)
                                        .text_color(rgb(RUST))
                                        .child(tr!("正在核对两边的文件…")),
                                ),
                        )
                    })
                    .when(tour.is_some(), |s| {
                        s.child(
                            self.btn("guide-pause", tr!("停止带看"), cx)
                                .occlude()
                                .text_color(rgb(RUST))
                                .child(div().rounded_full().size(px(7.)).bg(rgb(ORANGE)))
                                .child(tr!("停止带看"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pause_tours_manual();
                                    cx.notify()
                                })),
                        )
                    })
                    .child(
                        self.btn("agent-ask", tr!("问 AI"), cx)
                            .occlude()
                            .border_1()
                            .border_color(rgb(0xdde1e7))
                            .h(px(36.))
                            .rounded(px(10.))
                            .gap(px(8.))
                            .px(px(12.))
                            .child(spark(ORANGE, 16.))
                            .child(tr!("问 AI"))
                            .when(!compact, |s| {
                                s.child(
                                    muted()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .bg(rgb(0xf3f5f7))
                                        .rounded(px(5.))
                                        .child("Ctrl K"),
                                )
                            })
                            .on_click(cx.listener(|this, _, w, cx| {
                                let path = this.ask_target();
                                this.ask_here(path, w, cx)
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn reset_stops_every_inflight_probe_and_clears_guide_overlays() {
        let mut visual = VisualState::default();
        let a = Arc::new(AtomicBool::new(false));
        let b = Arc::new(AtomicBool::new(false));
        visual.comparing.insert(PathBuf::from(r"Q:\A"), a.clone());
        visual.comparing.insert(PathBuf::from(r"Q:\B"), b.clone());
        visual.plan = true;
        visual.compare_open = Some(PathBuf::from(r"Q:\A"));
        visual.inspect = Some(PathBuf::from(r"Q:\A"));
        visual.reset();
        assert!(a.load(Ordering::Relaxed));
        assert!(b.load(Ordering::Relaxed));
        assert!(visual.comparing.is_empty());
        assert!(visual.compare.is_empty());
        assert!(visual.compare_open.is_none());
        assert!(visual.inspect.is_none());
        assert!(!visual.plan);
    }
}
