//! Unified 2-tab spatial GPUI Demo (v7 — Proactive AI Suggestion Stage):
//! - Topbar ALWAYS has strictly 2 mode buttons in the exact same position:
//!   `空间概览` | `列表视图`
//! - `空间概览`: starts as MFT Spatial Ring -> click「开始 AI 分析」-> content-driven
//!   directory highlight & extraction -> smooth morph into Proactive AI Suggestion Stage.
//! - AI presents batches ordered by RiskTier -> Confidence -> gain (opening with regenerable
//!   software caches), keeps safety exceptions visibly stepped aside, lets user hover/click to
//!   inspect & keep/restore individual items, adopt into a pending plan (animated into topbar
//!   capacity pill), switch freely via compact persistent bottom batch nav, and review/confirm
//!   the unified plan before offline simulated cleanup.
//! - `列表视图`: preserves DashaoHuo's existing category rail (including 大文件) + fine-grained list.
use super::{
    canvas_art::{self, AiDialGeometry, DepartingSector, DialSectorDraw, RingGeometry},
    state::{
        BatchDecision, BatchItemSpec, BatchMode, BatchSpec,
        DRIVE_FREE_GB, DRIVE_TOTAL_GB, DRIVE_USED_GB, DemoState, ItemVisual,
        LIST_ENTRIES, ListCategory, MFT_DIRS, ModalView, OverviewStage, TopTab,
    },
    *,
};
use crate::flow::FILES;

const ADOPT_FLIGHT_SECS: f32 = 0.54;
const PLAN_COUNT_SECS: f32 = 0.46;
const BLADE_POP_SECS: f32 = 0.36;
const CARD_SWAP_SECS: f32 = 0.28;
const DEPART_SLICE_SECS: f32 = 0.36;
const RECHARGE_SECS: f32 = 0.58;
const EMPTY_HOLD_SECS: f32 = 0.48;

#[derive(Clone, Copy)]
struct AdoptAnim {
    started_at: Clock,
    card_count: usize,
}

pub(super) struct ReviewDemo {
    state: DemoState,
    logo: Arc<Image>,
    icons: Vec<Arc<Image>>,
    opened_at: Clock,
    from_splash: bool,
    tab_switched_at: Clock,
    adopt_anim: Option<AdoptAnim>,
    plan_mb_from: f32,
    plan_mb_to: f32,
    plan_mb_changed_at: Clock,
    // Living Mechanical Dial Ring animations
    blade_pop_at: Clock,
    card_swap_at: Clock,
    departing_sector: Option<(f32, f32, bool, Clock)>,
    ring_recharge_at: Clock,
    auto_recharge_pending: Option<(usize, Clock)>,
}

fn ease_out_quint(t: f32) -> f32 {
    let u = 1. - t.clamp(0., 1.);
    1. - u * u * u * u * u
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1. - t.clamp(0., 1.);
    1. - u * u * u
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl ReviewDemo {
    pub(super) fn new(initial: OverviewStage, from_splash: bool) -> Self {
        let now = Clock::now();
        let settled = now - std::time::Duration::from_secs(5);
        Self {
            state: DemoState::new(initial),
            logo: image(LOGO),
            icons: FILES.iter().map(|f| image(f.icon)).collect(),
            opened_at: now,
            from_splash,
            tab_switched_at: now,
            adopt_anim: None,
            plan_mb_from: 0.,
            plan_mb_to: 0.,
            plan_mb_changed_at: now,
            blade_pop_at: settled,
            card_swap_at: settled,
            departing_sector: None,
            ring_recharge_at: settled,
            auto_recharge_pending: None,
        }
    }

    pub(super) fn open_list_tab(&mut self) {
        self.state.tab = TopTab::ListView;
    }

    pub(super) fn begin_intro(&mut self, cx: &mut Context<Self>) {
        self.opened_at = Clock::now();
        self.from_splash = true;
        cx.notify();
    }

    fn displayed_plan_mb(&self) -> u32 {
        let t = (self.plan_mb_changed_at.elapsed().as_secs_f32() / PLAN_COUNT_SECS).clamp(0., 1.);
        let cur = self.plan_mb_from + (self.plan_mb_to - self.plan_mb_from) * ease_out_cubic(t);
        cur.round().max(0.) as u32
    }

    fn sync_plan_counter_anim(&mut self) {
        let current_shown = self.displayed_plan_mb() as f32;
        let next_target = self.state.plan_totals().1 as f32;
        if (next_target - self.plan_mb_to).abs() > 0.5 {
            self.plan_mb_from = current_shown;
            self.plan_mb_to = next_target;
            self.plan_mb_changed_at = Clock::now();
        }
    }

    fn plan_pulse_strength(&self) -> f32 {
        let elapsed = self.plan_mb_changed_at.elapsed().as_secs_f32();
        if elapsed >= 0.65 || self.plan_mb_to <= 0.5 {
            return 0.;
        }
        (1. - elapsed / 0.65).clamp(0., 1.)
    }

    fn trigger_ring_recharge(&mut self) {
        let now = Clock::now();
        self.ring_recharge_at = now;
        self.blade_pop_at = now;
        self.card_swap_at = now;
        self.departing_sector = None;
        self.auto_recharge_pending = None;
    }

    fn sector_span_for(&self, slot: usize, item_idx: usize) -> Option<(f32, f32)> {
        let spec = self.state.batch_at(slot);
        let ring_items = self.state.ring_item_indices(slot);
        let pos = ring_items.iter().position(|&idx| idx == item_idx)?;
        let sizes: Vec<u32> = ring_items
            .iter()
            .map(|&idx| spec.items[idx].size_mb)
            .collect();
        let spans = canvas_art::compute_dial_sectors(&sizes);
        spans.get(pos).copied()
    }

    fn mft_intro(&self) -> f32 {
        if !self.from_splash {
            return 1.0;
        }
        (self.opened_at.elapsed().as_secs_f32() / 0.96).clamp(0., 1.)
    }

    fn tab_intro(&self) -> f32 {
        (self.tab_switched_at.elapsed().as_secs_f32() / 0.30).clamp(0., 1.)
    }

    fn folder_glyph(&self, side: f32, highlight: bool) -> Div {
        div()
            .size(px(side))
            .flex_shrink_0()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        canvas_art::paint_folder_icon(window, bounds, highlight);
                    },
                )
                .size_full(),
            )
    }

    fn item_visual(&self, visual: ItemVisual, side: f32) -> AnyElement {
        match visual {
            ItemVisual::AppIcon(idx) => picture(&self.icons[idx], side).into_any_element(),
            ItemVisual::GenericFolder => self.folder_glyph(side, false).into_any_element(),
        }
    }

    fn checkbox(&self, checked: bool, side: f32) -> Div {
        div()
            .size(px(side))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(if checked { GOLD } else { 0xc5c4c1 }))
            .bg(rgb(if checked { GOLD } else { WHITE }))
            .when(checked, |d| d.child(icon(IconName::Check, side * 0.68, WHITE)))
    }

    // -------------------------------------------------------------------------
    // FIXED 54px TOPBAR (STRICTLY 2 VIEWS: 空间概览 | 列表视图 + PLAN CAPACITY PILL)
    // -------------------------------------------------------------------------

    fn topbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_overview = self.state.tab == TopTab::Overview;
        let is_ai_ready = self.state.ai_ready;
        let is_analyzing = self.state.stage == OverviewStage::Analyzing;
        let morph_t = if is_analyzing {
            self.state.analyze_exit_progress()
        } else {
            0.0
        };
        let (plan_count, _) = self.state.plan_totals();
        let shown_plan_mb = self.displayed_plan_mb();
        let pulse_glow = self.plan_pulse_strength();
        let show_plan_pill = is_ai_ready || morph_t > 0.30;

        let bar_t = (self.mft_intro() / 0.48).clamp(0., 1.);
        let bar_content_alpha = smoothstep(bar_t);
        let bar_slide_y = (1. - ease_out_quint(bar_t)) * -5.;
        let is_maximized = window.is_maximized();
        let show_ai_sparkle = is_ai_ready || morph_t > 0.28;

        row()
            .id("custom-titlebar")
            .relative()
            .w_full()
            .h(px(54.))
            .flex_shrink_0()
            .bg(rgb(WHITE).opacity(0.94))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .pt(px(bar_slide_y.max(0.)))
                    .pb(px((-bar_slide_y).max(0.)))
                    .opacity(bar_content_alpha)
                    // Drag segment 1: brand logo + drive info
                    .child(
                        row()
                            .h_full()
                            .pl(px(18.))
                            .pr(px(12.))
                            .gap(px(12.))
                            .flex_shrink_0()
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                row()
                                    .gap(px(9.))
                                    .flex_shrink_0()
                                    .child(picture(&self.logo, 26.))
                                    .child(bold("大扫货", 16.5).whitespace_nowrap()),
                            )
                            .child(div().w(px(1.)).h(px(18.)).bg(rgb(LINE)).flex_shrink_0())
                            .child(
                                row()
                                    .gap(px(6.))
                                    .flex_shrink_0()
                                    .child(icon(IconName::HardDrive, 15., MUTED))
                                    .child(
                                        semibold(
                                            format!("本地磁盘 (C:) · {:.0} GB", DRIVE_TOTAL_GB),
                                            12.5,
                                            INK,
                                        )
                                        .whitespace_nowrap(),
                                    ),
                            ),
                    )
                    // Interactive segment 1 (HTCLIENT): STRICTLY 2-VIEW SWITCHER
                    .child(
                        row()
                            .ml(px(4.))
                            .gap(px(3.))
                            .p(px(3.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(0xf4f2ec))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(
                                row()
                                    .id("top-tab-overview")
                                    .cursor_pointer()
                                    .gap(px(6.))
                                    .px(px(14.))
                                    .h(px(28.))
                                    .rounded_full()
                                    .bg(rgb(if is_overview {
                                        CHARCOAL_PILL
                                    } else {
                                        0xf4f2ec
                                    }))
                                    .hover(|s| {
                                        if is_overview {
                                            s
                                        } else {
                                            s.bg(rgb(WHITE).opacity(0.75))
                                        }
                                    })
                                    .when(show_ai_sparkle, |r| {
                                        r.child(icon(
                                            IconName::Sparkles,
                                            13.,
                                            if is_overview { GOLD_BRIGHT } else { GOLD_TEXT },
                                        ))
                                    })
                                    .child(
                                        semibold(
                                            "空间概览",
                                            12.5,
                                            if is_overview { WHITE } else { MUTED },
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.state.tab != TopTab::Overview {
                                            this.state.tab = TopTab::Overview;
                                            this.tab_switched_at = Clock::now();
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                row()
                                    .id("top-tab-list")
                                    .cursor_pointer()
                                    .gap(px(5.))
                                    .px(px(14.))
                                    .h(px(28.))
                                    .rounded_full()
                                    .bg(rgb(if !is_overview {
                                        CHARCOAL_PILL
                                    } else {
                                        0xf4f2ec
                                    }))
                                    .hover(|s| {
                                        if !is_overview {
                                            s
                                        } else {
                                            s.bg(rgb(WHITE).opacity(0.75))
                                        }
                                    })
                                    .child(
                                        semibold(
                                            "列表视图",
                                            12.5,
                                            if !is_overview { WHITE } else { MUTED },
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.state.tab != TopTab::ListView {
                                            this.state.tab = TopTab::ListView;
                                            this.state.modal = ModalView::None;
                                            this.tab_switched_at = Clock::now();
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    // Interactive segment 1b (HTCLIENT): Live Plan Capacity Pill once AI is ready
                    .when(show_plan_pill, |bar| {
                        let has_plan = plan_count > 0;
                        let pill_bg = if pulse_glow > 0.05 {
                            GOLD_TINT
                        } else if has_plan {
                            GOLD_SOFT
                        } else {
                            0xf6f4ef
                        };
                        let pill_border = if has_plan || pulse_glow > 0.05 {
                            GOLD
                        } else {
                            LINE
                        };
                        let alpha = if is_ai_ready {
                            1.0
                        } else {
                            smoothstep(((morph_t - 0.30) / 0.42).clamp(0., 1.))
                        };
                        bar.child(
                            row()
                                .id("top-plan-pill")
                                .ml(px(12.))
                                .cursor_pointer()
                                .flex_shrink_0()
                                .gap(px(7.))
                                .px(px(13.))
                                .h(px(31.))
                                .rounded_full()
                                .bg(rgb(pill_bg))
                                .border_1()
                                .border_color(rgb(pill_border))
                                .opacity(alpha)
                                .when(pulse_glow > 0.05, |d| {
                                    d.shadow(vec![BoxShadow::new(
                                        px(0.),
                                        px(2.),
                                        rgb(GOLD).opacity(0.28 * pulse_glow).into(),
                                    )
                                    .blur_radius(px(14.))])
                                })
                                .hover(|s| s.border_color(rgb(GOLD)).bg(rgb(GOLD_TINT)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.open_plan_review();
                                    cx.notify();
                                }))
                                .child(icon(
                                    IconName::FileCheck,
                                    14.,
                                    if has_plan { GOLD } else { MUTED },
                                ))
                                .child(
                                    semibold(
                                        if has_plan {
                                            format!(
                                                "待确认计划 · {plan_count} 项 · {}",
                                                DemoState::format_mb(shown_plan_mb)
                                            )
                                        } else {
                                            "待确认计划 · 0 项 (空)".into()
                                        },
                                        12.5,
                                        if has_plan { INK } else { MUTED },
                                    )
                                    .whitespace_nowrap(),
                                )
                                .when(has_plan, |r| {
                                    r.child(
                                        div()
                                            .px(px(7.))
                                            .py(px(1.5))
                                            .rounded_full()
                                            .bg(rgb(GOLD))
                                            .child(
                                                semibold("核对", 10.5, WHITE)
                                                    .whitespace_nowrap(),
                                            ),
                                    )
                                }),
                        )
                    })
                    // Drag segment 2: contextual MFT / Analyzing status + flexible drag spacer
                    .child(
                        row()
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .pl(px(12.))
                            .pr(px(8.))
                            .gap(px(10.))
                            .window_control_area(WindowControlArea::Drag)
                            .when(!is_ai_ready && !is_analyzing, |bar| {
                                bar.child(
                                    row()
                                        .gap(px(7.))
                                        .px(px(11.))
                                        .h(px(29.))
                                        .rounded_full()
                                        .bg(rgb(GOLD_SOFT).opacity(0.92))
                                        .border_1()
                                        .border_color(rgb(GOLD_BORDER))
                                        .child(icon(IconName::CircleCheckBig, 15., GOLD))
                                        .child(
                                            semibold(
                                                "MFT 扫描完成 · 1.2 秒 · 128.4 万项",
                                                12.5,
                                                INK,
                                            )
                                            .whitespace_nowrap(),
                                        ),
                                )
                            })
                            .when(is_analyzing && morph_t <= 0.35, |bar| {
                                let pct =
                                    (self.state.analyze_scan_progress() * 100.).round() as u32;
                                let pill_out =
                                    1. - smoothstep((morph_t / 0.35).clamp(0., 1.));
                                bar.child(
                                    row()
                                        .gap(px(8.))
                                        .px(px(12.))
                                        .h(px(29.))
                                        .rounded_full()
                                        .bg(rgb(CHARCOAL_PILL))
                                        .opacity(pill_out)
                                        .child(icon(IconName::Sparkles, 13., GOLD_BRIGHT))
                                        .child(
                                            semibold(
                                                format!("AI 正在按风险与置信度分批... {pct}%"),
                                                12.5,
                                                WHITE,
                                            )
                                            .whitespace_nowrap(),
                                        ),
                                )
                            })
                            .when(is_ai_ready && is_overview, |bar| {
                                bar.child(
                                    label(
                                        format!(
                                            "第 {} / {} 批 · 按可信度从高到低",
                                            self.state.current_slot + 1,
                                            self.state.batch_count()
                                        ),
                                        12.,
                                        MUTED,
                                    )
                                    .whitespace_nowrap(),
                                )
                            })
                            .child(div().flex_1()),
                    )
                    // Interactive segment 2 (HTCLIENT): Right utility icons (History + Settings)
                    .child(
                        row()
                            .gap(px(4.))
                            .pr(px(10.))
                            .flex_shrink_0()
                            .child(
                                row()
                                    .id("top-history-btn")
                                    .cursor_pointer()
                                    .justify_center()
                                    .size(px(32.))
                                    .rounded(px(8.))
                                    .hover(|s| s.bg(rgb(0xf4f2ec)))
                                    .child(icon(IconName::Clock, 17., INK))
                                    .when(!self.state.history.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top(px(5.))
                                                .right(px(5.))
                                                .size(px(7.))
                                                .rounded_full()
                                                .bg(rgb(GOLD)),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.modal =
                                            if this.state.modal == ModalView::History {
                                                ModalView::None
                                            } else {
                                                ModalView::History
                                            };
                                        cx.notify();
                                    })),
                            )
                            .child(
                                row()
                                    .id("top-settings-btn")
                                    .cursor_pointer()
                                    .justify_center()
                                    .size(px(32.))
                                    .rounded(px(8.))
                                    .hover(|s| s.bg(rgb(0xf4f2ec)))
                                    .child(icon(IconName::Settings, 17., INK))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.modal =
                                            if this.state.modal == ModalView::Settings {
                                                ModalView::None
                                            } else {
                                                ModalView::Settings
                                            };
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Native Windows controls (Minimize, Maximize/Restore, Close)
            .child(
                row()
                    .h_full()
                    .flex_shrink_0()
                    .opacity(bar_content_alpha)
                    .child(
                        div()
                            .id("win-ctrl-min")
                            .flex()
                            .w(px(46.))
                            .h_full()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(INK))
                            .hover(|s| s.bg(rgb(0xf4f2ec)))
                            .active(|s| s.bg(rgb(0xe8e4da)))
                            .window_control_area(WindowControlArea::Min)
                            .child(
                                Icon::new(gpui_kit::component::IconName::WindowMinimize)
                                    .with_size(px(14.)),
                            ),
                    )
                    .child(
                        div()
                            .id("win-ctrl-max")
                            .flex()
                            .w(px(46.))
                            .h_full()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(INK))
                            .hover(|s| s.bg(rgb(0xf4f2ec)))
                            .active(|s| s.bg(rgb(0xe8e4da)))
                            .window_control_area(WindowControlArea::Max)
                            .child(
                                Icon::new(if is_maximized {
                                    gpui_kit::component::IconName::WindowRestore
                                } else {
                                    gpui_kit::component::IconName::WindowMaximize
                                })
                                .with_size(px(14.)),
                            ),
                    )
                    .child(
                        div()
                            .id("win-ctrl-close")
                            .flex()
                            .w(px(46.))
                            .h_full()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(INK))
                            .hover(|s| s.bg(rgb(0xe81123)).text_color(rgb(WHITE)))
                            .active(|s| s.bg(rgb(0xc50f1f)).text_color(rgb(WHITE)))
                            .window_control_area(WindowControlArea::Close)
                            .child(
                                Icon::new(gpui_kit::component::IconName::WindowClose)
                                    .with_size(px(14.)),
                            ),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // OVERVIEW STAGE A: MFT SPATIAL RING + CONTENT-DRIVEN EXTRACTION MORPH
    // -------------------------------------------------------------------------

    fn mft_dir_card(&self, idx: usize, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let dir = &MFT_DIRS[idx];
        let inspected = self.state.analyze_inspect_dir() == Some(idx);
        let selected = self.state.selected_mft_dir == idx || inspected;
        let fill_ratio = (dir.percent / 45.0).clamp(0.08, 1.0);
        let id = format!("mft-card-{idx}");

        col()
            .id(id)
            .w(px(width))
            .cursor_pointer()
            .px(px(18.))
            .py(px(15.))
            .gap(px(9.))
            .rounded(px(16.))
            .bg(rgb(if inspected { 0xfff6f1 } else { WHITE }).opacity(0.97))
            .border_1()
            .border_color(rgb(if inspected {
                GOLD_BRIGHT
            } else if selected {
                GOLD
            } else {
                LINE
            }))
            .shadow(if inspected {
                hero_card_shadow()
            } else {
                card_shadow()
            })
            .hover(|s| s.border_color(rgb(GOLD)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.state.stage == OverviewStage::Analyzing {
                    return;
                }
                if this.state.selected_mft_dir == idx {
                    this.state.list_category = MFT_DIRS[idx].list_category;
                    this.state.tab = TopTab::ListView;
                    this.tab_switched_at = Clock::now();
                } else {
                    this.state.selected_mft_dir = idx;
                }
                cx.notify();
            }))
            .child(
                row()
                    .gap(px(12.))
                    .items_start()
                    .child(div().pt(px(2.)).child(self.folder_glyph(34., selected)))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(bold(dir.title, 15.5).whitespace_nowrap().truncate())
                                    .when(inspected, |r| {
                                        r.child(
                                            div()
                                                .px(px(7.))
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(rgb(GOLD_SOFT))
                                                .child(
                                                    semibold("抽取中", 10., GOLD_TEXT)
                                                        .whitespace_nowrap(),
                                                ),
                                        )
                                    }),
                            )
                            .child(label(dir.path, 12., MUTED).whitespace_nowrap().truncate())
                            .child(
                                div()
                                    .mt(px(4.))
                                    .child(mono_bold(dir.size_text, 19., INK).whitespace_nowrap()),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(22.))
                            .child(icon(IconName::ChevronRight, 16., 0x9ca3af)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(5.5))
                    .rounded_full()
                    .bg(rgb(0xf0eee8))
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(fill_ratio))
                            .rounded_full()
                            .bg(rgb(if selected { GOLD } else { dir.bar_color })),
                    ),
            )
            .when_some(dir.summary_line, |card, summary| {
                card.child(
                    label(summary, 11.5, MUTED)
                        .whitespace_nowrap()
                        .truncate(),
                )
            })
    }

    fn mft_ring_workspace(&self, w: f32, h: f32, cx: &mut Context<Self>) -> Div {
        let selected_dir = self.state.selected_mft_dir;
        let is_analyzing = self.state.stage == OverviewStage::Analyzing;
        let scan_prog = is_analyzing.then(|| self.state.analyze_scan_progress());
        let inspect_dir = self.state.analyze_inspect_dir();
        let exit_t = if is_analyzing {
            self.state.analyze_exit_progress()
        } else {
            0.0
        };
        let card_exit = (exit_t / 0.28).clamp(0., 1.);
        let exit_alpha = 1. - smoothstep(card_exit);
        let exit_slide = ease_out_cubic(card_exit) * 58.;

        let card_margin_x = (w * 0.042).clamp(24., 64.);
        let card_w = (w * 0.255).clamp(248., 354.);
        let geom = RingGeometry::for_bounds(Bounds::new(Point::default(), size(px(w), px(h))));
        let ring_cx = f32::from(geom.center.x);
        let ring_cy = f32::from(geom.center.y);
        let inner_r = geom.inner_r;

        let left_tops = [h * 0.215 - 78., h * 0.455 - 62., h * 0.655 - 62.];
        let right_tops = [h * 0.215 - 62., h * 0.440 - 62., h * 0.650 - 62.];
        let cta_top = ring_cy + geom.outer_r + 42.;

        let intro = self.mft_intro();
        let tab_fade = smoothstep(self.tab_intro());
        let conn_draw = smoothstep(((intro - 0.08) / 0.54).clamp(0., 1.));
        let readout_raw = ((intro - 0.06) / 0.50).clamp(0., 1.);
        let readout_alpha = smoothstep(readout_raw) * exit_alpha * tab_fade;
        let readout_count = ease_out_quint(readout_raw);
        let readout_rise = (1. - ease_out_quint(readout_raw)) * 10.;
        let cta_raw = ((intro - 0.44) / 0.48).clamp(0., 1.);
        let cta_pos = ease_out_quint(cta_raw);
        let cta_alpha = smoothstep(cta_raw) * exit_alpha * tab_fade;

        let mut stage = div()
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        canvas_art::paint_mft_ring_scene(
                            window,
                            bounds,
                            selected_dir,
                            scan_prog,
                            exit_t,
                            conn_draw,
                            intro,
                        );
                    },
                )
                .absolute()
                .size_full(),
            );

        for idx in 0..3 {
            let start = 0.18 + idx as f32 * 0.14;
            let raw = ((intro - start) / 0.46).clamp(0., 1.);
            let slide_in = (1. - ease_out_quint(raw)) * 54.;
            let alpha = smoothstep(raw) * exit_alpha * tab_fade;
            stage = stage.child(
                div()
                    .absolute()
                    .left(px(card_margin_x + slide_in - exit_slide))
                    .top(px(left_tops[idx].max(16.)))
                    .opacity(alpha)
                    .child(self.mft_dir_card(idx, card_w, cx)),
            );
        }

        for j in 0..3 {
            let idx = 3 + j;
            let start = 0.18 + j as f32 * 0.14;
            let raw = ((intro - start) / 0.46).clamp(0., 1.);
            let slide_in = (1. - ease_out_quint(raw)) * 54.;
            let alpha = smoothstep(raw) * exit_alpha * tab_fade;
            stage = stage.child(
                div()
                    .absolute()
                    .right(px(card_margin_x + slide_in - exit_slide))
                    .top(px(right_tops[j].max(16.)))
                    .opacity(alpha)
                    .child(self.mft_dir_card(idx, card_w, cx)),
            );
        }

        let active_dir = &MFT_DIRS[selected_dir];
        let shown_gb = DRIVE_USED_GB * (0.25 + 0.75 * readout_count);
        let shown_pct = (shown_gb / DRIVE_TOTAL_GB) * 100.;
        let shown_free = (DRIVE_TOTAL_GB - shown_gb).max(DRIVE_FREE_GB);
        stage = stage.child(
            col()
                .absolute()
                .left(px(ring_cx - inner_r))
                .top(px(ring_cy - inner_r + readout_rise))
                .w(px(inner_r * 2.))
                .h(px(inner_r * 2.))
                .items_center()
                .justify_center()
                .gap(px(4.))
                .opacity(readout_alpha)
                .child(mono_bold(format!("{:.1} GB", shown_gb), 33., INK).whitespace_nowrap())
                .child(
                    label(
                        format!("已用 {:.1}% · 剩余 {:.1} GB", shown_pct, shown_free),
                        12.5,
                        MUTED,
                    )
                    .whitespace_nowrap(),
                )
                .when_some(scan_prog, |c, p| {
                    let pct = (p * 100.).round() as u32;
                    let text = if let Some(d_idx) = inspect_dir {
                        format!("抽取 {} · {pct}%", MFT_DIRS[d_idx].title)
                    } else {
                        format!("核实分级中 {pct}%")
                    };
                    c.child(
                        div()
                            .mt(px(4.))
                            .px(px(10.))
                            .py(px(2.))
                            .rounded_full()
                            .bg(rgb(GOLD_SOFT))
                            .child(semibold(text, 11., GOLD_TEXT).whitespace_nowrap()),
                    )
                })
                .when(scan_prog.is_none() && selected_dir != 0, |c| {
                    c.child(
                        div()
                            .mt(px(4.))
                            .px(px(10.))
                            .py(px(2.))
                            .rounded_full()
                            .bg(rgb(0xf4f2ec))
                            .child(
                                label(
                                    format!("{} · {}", active_dir.title, active_dir.size_text),
                                    11.,
                                    INK,
                                )
                                .whitespace_nowrap(),
                            ),
                    )
                }),
        );

        let cta_label = if is_analyzing {
            "AI 正在整理建议..."
        } else {
            "开始 AI 分析"
        };

        stage.child(
            col()
                .absolute()
                .left(px(ring_cx - 210.))
                .top(px(cta_top + (1. - cta_pos) * 22. + exit_slide * 0.45))
                .w(px(420.))
                .items_center()
                .gap(px(14.))
                .opacity(cta_alpha)
                .child(
                    row()
                        .id("start-ai-analysis-btn")
                        .cursor_pointer()
                        .justify_center()
                        .gap(px(9.))
                        .w(px(248.))
                        .h(px(56.))
                        .rounded(px(14.))
                        .bg(rgb(GOLD))
                        .border_1()
                        .border_color(rgb(0xff6b2b))
                        .shadow(keycap_shadow())
                        .hover(|s| s.bg(rgb(GOLD_HOVER)))
                        .child(icon(IconName::Sparkles, 19., WHITE))
                        .child(
                            semibold(cta_label, 18., WHITE)
                                .font_weight(FontWeight::BOLD)
                                .whitespace_nowrap(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.state.stage == OverviewStage::MftRing {
                                this.state.start_ai_analysis();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    label(
                        if is_analyzing {
                            "正在从高置信度可重建缓存开始归拢，并自动分离安全例外..."
                        } else {
                            "MFT 已就绪 · 点击后由 AI 按清理置信度从高到低主动递交建议"
                        },
                        13.,
                        MUTED,
                    )
                    .whitespace_nowrap(),
                ),
        )
    }

    // -------------------------------------------------------------------------
    // LIST VIEW: DASHAOHUO EXISTING CATEGORY RAIL + DETAIL LIST (大文件 INCLUDED)
    // -------------------------------------------------------------------------

    fn category_icon(cat: ListCategory) -> IconName {
        match cat {
            ListCategory::All => IconName::LayoutDashboard,
            ListCategory::LargeFiles => IconName::HardDrive,
            ListCategory::Games => IconName::Gamepad2,
            ListCategory::Media => IconName::Image,
            ListCategory::Installers => IconName::Download,
            ListCategory::Dev => IconName::Code,
            ListCategory::Docs => IconName::File,
            ListCategory::Apps => IconName::Settings,
            ListCategory::Cache => IconName::Clock,
            ListCategory::Other => IconName::Folder,
        }
    }

    fn list_workspace(&self, cx: &mut Context<Self>) -> Div {
        let active_cat = self.state.list_category;
        let rows = self.state.filtered_list_indices();
        let tab_t = self.tab_intro();
        let fade = smoothstep(tab_t);
        let settle_y = (1. - ease_out_quint(tab_t)) * 10.;
        let ai_done = self.state.ai_ready;
        let list_sel = self.state.list_checked_count();

        row()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .items_stretch()
            .px(px(26.))
            .pt(px(16. + settle_y))
            .pb(px(20.))
            .gap(px(16.))
            .opacity(fade)
            // Left: DashaoHuo existing "用途分类" sidebar
            .child(
                col()
                    .w(px(236.))
                    .flex_shrink_0()
                    .min_h(px(0.))
                    .p(px(14.))
                    .gap(px(8.))
                    .rounded(px(18.))
                    .bg(rgb(WHITE).opacity(0.96))
                    .border_1()
                    .border_color(rgb(LINE))
                    .shadow(card_shadow())
                    .child(
                        col()
                            .px(px(6.))
                            .pb(px(6.))
                            .gap(px(6.))
                            .border_b_1()
                            .border_color(rgb(0xf2efe7))
                            .child(
                                row()
                                    .justify_between()
                                    .child(bold("用途分类", 14.))
                                    .child(
                                        label(
                                            format!(
                                                "{:.1} / {:.0} GB",
                                                DRIVE_USED_GB, DRIVE_TOTAL_GB
                                            ),
                                            11.5,
                                            MUTED,
                                        )
                                        .whitespace_nowrap(),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(5.))
                                    .rounded_full()
                                    .bg(rgb(0xf0eee8))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(DRIVE_USED_GB / DRIVE_TOTAL_GB))
                                            .rounded_full()
                                            .bg(rgb(GOLD)),
                                    ),
                            ),
                    )
                    .child(
                        col()
                            .id("list-cat-rail")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .gap(px(3.))
                            .children(ListCategory::ALL.into_iter().map(|cat| {
                                let selected = active_cat == cat;
                                let count = self.state.category_count(cat);
                                row()
                                    .id(format!("cat-tab-{}", cat.label()))
                                    .cursor_pointer()
                                    .h(px(38.))
                                    .px(px(10.))
                                    .gap(px(9.))
                                    .rounded(px(10.))
                                    .bg(rgb(if selected { GOLD_SOFT } else { WHITE }))
                                    .border_1()
                                    .border_color(rgb(if selected { GOLD_BORDER } else { WHITE }))
                                    .hover(|s| {
                                        if selected {
                                            s
                                        } else {
                                            s.bg(rgb(0xf7f6f4))
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.list_category = cat;
                                        cx.notify();
                                    }))
                                    .child(icon(
                                        Self::category_icon(cat),
                                        15.,
                                        if selected { GOLD_TEXT } else { MUTED },
                                    ))
                                    .child(
                                        semibold(
                                            cat.label(),
                                            12.5,
                                            if selected { INK } else { MUTED },
                                        )
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_nowrap()
                                        .truncate(),
                                    )
                                    .child(
                                        label(format!("{count}"), 11., 0x9ca3af)
                                            .whitespace_nowrap(),
                                    )
                                    .child(
                                        semibold(
                                            cat.size_summary(),
                                            11.5,
                                            if selected { INK } else { MUTED },
                                        )
                                        .whitespace_nowrap(),
                                    )
                            })),
                    ),
            )
            // Right: DashaoHuo detail list table
            .child(
                col()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .rounded(px(18.))
                    .bg(rgb(WHITE).opacity(0.97))
                    .border_1()
                    .border_color(rgb(LINE))
                    .shadow(card_shadow())
                    .overflow_hidden()
                    .child(
                        row()
                            .px(px(22.))
                            .py(px(15.))
                            .justify_between()
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .child(
                                col()
                                    .gap(px(2.))
                                    .child(
                                        row()
                                            .gap(px(10.))
                                            .child(bold(active_cat.label(), 18.))
                                            .child(
                                                div()
                                                    .px(px(10.))
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .bg(rgb(0xf4f2ec))
                                                    .child(
                                                        semibold(
                                                            format!(
                                                                "{} 项 · {}",
                                                                rows.len(),
                                                                active_cat.size_summary()
                                                            ),
                                                            12.,
                                                            MUTED,
                                                        )
                                                        .whitespace_nowrap(),
                                                    ),
                                            )
                                            .when(list_sel > 0, |r| {
                                                r.child(
                                                    row()
                                                        .id("list-clear-sel")
                                                        .cursor_pointer()
                                                        .gap(px(5.))
                                                        .px(px(10.))
                                                        .py(px(2.))
                                                        .rounded_full()
                                                        .bg(rgb(GOLD_SOFT))
                                                        .border_1()
                                                        .border_color(rgb(GOLD_BORDER))
                                                        .child(
                                                            semibold(
                                                                format!(
                                                                    "列表已勾选 {list_sel} 项 · 清空"
                                                                ),
                                                                11.5,
                                                                GOLD_TEXT,
                                                            )
                                                            .whitespace_nowrap(),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.state.list_checked.fill(false);
                                                            cx.notify();
                                                        })),
                                                )
                                            }),
                                    )
                                    .child(label(
                                        if ai_done {
                                            "大扫货精细列表 · 保留原始分类与手动勾选，与空间概览待确认计划状态互通且不丢失"
                                        } else {
                                            "大扫货用途分类列表 · 纯本地 MFT 扫描结果，点击右侧按钮由 AI 分批整理"
                                        },
                                        12.,
                                        MUTED,
                                    )),
                            )
                            .child(
                                row()
                                    .id("list-primary-ai-btn")
                                    .cursor_pointer()
                                    .gap(px(7.))
                                    .px(px(18.))
                                    .h(px(40.))
                                    .rounded_full()
                                    .bg(rgb(if ai_done { CHARCOAL_PILL } else { GOLD }))
                                    .shadow(if ai_done {
                                        pill_shadow()
                                    } else {
                                        gold_button_shadow()
                                    })
                                    .hover(|s| {
                                        s.bg(rgb(if ai_done { 0x2c2c2a } else { GOLD_HOVER }))
                                    })
                                    .child(icon(
                                        IconName::Sparkles,
                                        15.,
                                        if ai_done { GOLD_BRIGHT } else { WHITE },
                                    ))
                                    .child(
                                        semibold(
                                            if ai_done {
                                                "回到空间概览（AI 建议）"
                                            } else {
                                                "开始 AI 分析"
                                            },
                                            13.5,
                                            WHITE,
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.state.ai_ready {
                                            this.state.tab = TopTab::Overview;
                                            this.tab_switched_at = Clock::now();
                                        } else {
                                            this.state.start_ai_analysis();
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        row()
                            .h(px(36.))
                            .px(px(20.))
                            .gap(px(12.))
                            .bg(rgb(0xfaf8f2))
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .child(div().w(px(20.)))
                            .child(semibold("名称与路径", 12., MUTED).flex_1())
                            .child(semibold("用途分类", 12., MUTED).w(px(142.)))
                            .child(semibold("占用大小", 12., MUTED).w(px(172.)))
                            .child(semibold("最近修改", 12., MUTED).w(px(94.))),
                    )
                    .child(
                        col()
                            .id("list-rows-scroll")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .children(rows.into_iter().map(|idx| {
                                let entry = &LIST_ENTRIES[idx];
                                let checked = self.state.list_checked[idx];
                                let in_ai_plan = ai_done && self.state.is_list_entry_in_plan(entry);
                                row()
                                    .id(format!("list-entry-{idx}"))
                                    .cursor_pointer()
                                    .min_h(px(56.))
                                    .px(px(20.))
                                    .py(px(8.))
                                    .gap(px(12.))
                                    .border_b_1()
                                    .border_color(rgb(0xf2f1ed))
                                    .bg(rgb(if checked { 0xfff5f0 } else { WHITE }))
                                    .hover(|s| s.bg(rgb(0xfaf9f7)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.list_checked[idx] =
                                            !this.state.list_checked[idx];
                                        cx.notify();
                                    }))
                                    .child(self.checkbox(checked, 17.))
                                    .child(if entry.is_dir {
                                        self.folder_glyph(28., false).into_any_element()
                                    } else {
                                        self.item_visual(entry.visual, 28.)
                                    })
                                    .child(
                                        col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(
                                                row()
                                                    .gap(px(7.))
                                                    .child(
                                                        semibold(entry.name, 13.5, INK)
                                                            .whitespace_nowrap()
                                                            .truncate(),
                                                    )
                                                    .when(in_ai_plan, |r| {
                                                        r.child(
                                                            div()
                                                                .px(px(7.))
                                                                .py(px(1.5))
                                                                .rounded_full()
                                                                .bg(rgb(GOLD))
                                                                .child(
                                                                    semibold(
                                                                        "已在待确认计划",
                                                                        10.,
                                                                        WHITE,
                                                                    )
                                                                    .whitespace_nowrap(),
                                                                ),
                                                        )
                                                    })
                                                    .when(entry.is_large_file, |r| {
                                                        r.child(
                                                            div()
                                                                .px(px(7.))
                                                                .py(px(1.5))
                                                                .rounded_full()
                                                                .bg(rgb(GOLD_SOFT))
                                                                .child(
                                                                    semibold(
                                                                        "大文件",
                                                                        10.5,
                                                                        GOLD_TEXT,
                                                                    )
                                                                    .whitespace_nowrap(),
                                                                ),
                                                        )
                                                    })
                                                    .when(ai_done && !in_ai_plan, |r| {
                                                        r.when_some(entry.ai_hint, |r, hint| {
                                                            r.child(
                                                                div()
                                                                    .px(px(8.))
                                                                    .py(px(1.5))
                                                                    .rounded_full()
                                                                    .bg(rgb(0xf3f2ee))
                                                                    .child(
                                                                        label(hint, 10.5, MUTED)
                                                                            .whitespace_nowrap(),
                                                                    ),
                                                            )
                                                        })
                                                    }),
                                            )
                                            .child(
                                                label(entry.path, 11., MUTED)
                                                    .whitespace_nowrap()
                                                    .truncate(),
                                            ),
                                    )
                                    .child(
                                        div().w(px(142.)).child(
                                            div()
                                                .px(px(9.))
                                                .py(px(3.))
                                                .rounded_full()
                                                .bg(rgb(0xf5f4ef))
                                                .child(
                                                    label(entry.category.label(), 11.5, INK)
                                                        .whitespace_nowrap(),
                                                ),
                                        ),
                                    )
                                    .child(
                                        col()
                                            .w(px(172.))
                                            .pr(px(12.))
                                            .gap(px(4.))
                                            .child(
                                                row()
                                                    .justify_between()
                                                    .child(
                                                        bold(entry.size_text, 13.)
                                                            .whitespace_nowrap(),
                                                    )
                                                    .child(
                                                        label(entry.percent_text, 11., MUTED)
                                                            .whitespace_nowrap(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(4.5))
                                                    .rounded_full()
                                                    .bg(rgb(0xf0eee8))
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(relative(entry.ratio))
                                                            .rounded_full()
                                                            .bg(rgb(if entry.is_large_file {
                                                                GOLD
                                                            } else {
                                                                0x7c818b
                                                            })),
                                                    ),
                                            ),
                                    )
                                    .child(label(entry.modified, 12., MUTED).w(px(94.)))
                            })),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // OVERVIEW STAGE B: LIVING MECHANICAL DIAL RING (LOGO-ECHOING SECTOR CONSUMPTION)
    // -------------------------------------------------------------------------

    fn dial_status_badge(spec: &BatchSpec, item: &BatchItemSpec) -> (u32, &'static str) {
        if item.role.is_protected() {
            return (GREEN, "AI 自动保护 · 建议保留");
        }
        match spec.mode {
            BatchMode::CacheByApp => (GREEN, "低风险 · 可安全重建"),
            BatchMode::VerifiedResidue => (GREEN, "双证据核实 · 已卸载残留"),
            BatchMode::InstallerMatch => (GOLD_TEXT, "版本比对 · 已有更新版本"),
            BatchMode::DuplicateCompare => (GOLD_TEXT, "逐组比对 · 原件已锁定"),
            BatchMode::LargeFolderSummary => (INK, "人工判断 · 默认不动"),
        }
    }

    /// Clean, spacious 5-step bottom batch sequencer matching the approved industrial dial aesthetic.
    fn bottom_batch_nav(&self, cx: &mut Context<Self>) -> Div {
        let cur_slot = self.state.current_slot;
        row()
            .w_full()
            .h(px(46.))
            .flex_shrink_0()
            .gap(px(12.))
            .children((0..self.state.batch_count()).map(|slot| {
                let spec = self.state.batch_at(slot);
                let active = slot == cur_slot;
                let decision = self.state.batch_decision[slot];
                let remaining = self.state.ring_remaining_indices(slot).len();
                let total = self.state.ring_item_indices(slot).len();
                let (_, planned_mb) = self.state.plan_in_slot(slot);

                let suffix: String = if active {
                    if remaining == 0 {
                        "（已清空）".into()
                    } else if planned_mb > 0 {
                        format!("（进行中） +{}", DemoState::format_mb(planned_mb))
                    } else {
                        "（进行中）".into()
                    }
                } else if decision == BatchDecision::Executed {
                    " · 已模拟清理".into()
                } else if planned_mb > 0 {
                    format!(" +{}", DemoState::format_mb(planned_mb))
                } else if remaining == 0 && total > 0 {
                    " · 已保留".into()
                } else {
                    String::new()
                };

                let key_bg = if active {
                    CHARCOAL_PILL
                } else if planned_mb > 0 {
                    0xfff6f1
                } else if remaining == 0 {
                    SOFT_GREEN
                } else {
                    WHITE
                };

                col()
                    .id(format!("nav-batch-{slot}"))
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .cursor_pointer()
                    .overflow_hidden()
                    .rounded(px(10.))
                    .bg(rgb(key_bg).opacity(if active { 0.98 } else { 0.95 }))
                    .border_1()
                    .border_color(rgb(if active {
                        INK
                    } else if planned_mb > 0 {
                        GOLD_BORDER
                    } else {
                        0xe6e3dc
                    }))
                    .shadow(if active {
                        hero_card_shadow()
                    } else {
                        instrument_shadow()
                    })
                    .hover(|s| {
                        if active {
                            s
                        } else {
                            s.border_color(rgb(GOLD))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.current_slot != slot {
                            this.state.select_slot(slot);
                            this.trigger_ring_recharge();
                            cx.notify();
                        }
                    }))
                    // Signature vivid orange top accent LED bar on active step!
                    .child(div().w_full().h(px(if active { 3.0 } else { 0.0 })).bg(rgb(GOLD)))
                    .child(
                        row()
                            .flex_1()
                            .px(px(14.))
                            .gap(px(7.))
                            .items_center()
                            .justify_center()
                            .child(
                                mono_bold(
                                    format!("{:02}", slot + 1),
                                    11.5,
                                    if active {
                                        GOLD_BRIGHT
                                    } else if planned_mb > 0 {
                                        GOLD_TEXT
                                    } else if remaining == 0 {
                                        GREEN
                                    } else {
                                        MUTED
                                    },
                                )
                                .whitespace_nowrap(),
                            )
                            .child(
                                semibold(
                                    spec.short_name,
                                    13.,
                                    if active { WHITE } else { INK },
                                )
                                .whitespace_nowrap()
                                .truncate(),
                            )
                            .when(!suffix.is_empty(), |r| {
                                r.child(
                                    mono(
                                        suffix,
                                        11.,
                                        if active {
                                            if planned_mb > 0 { GOLD_BRIGHT } else { 0xd0cec6 }
                                        } else if planned_mb > 0 {
                                            GOLD_TEXT
                                        } else {
                                            GREEN
                                        },
                                    )
                                    .whitespace_nowrap()
                                    .truncate(),
                                )
                            }),
                    )
            }))
    }

    /// Right-side Precision Decision Card anchored to the protruding brand-orange ring sector.
    fn render_dial_decision_card(
        &self,
        slot: usize,
        spec: &BatchSpec,
        item_idx: usize,
        item_pos: usize,
        total_items: usize,
        batch_total_mb: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let item = &spec.items[item_idx];
        let is_protected = item.role.is_protected();
        let (dot_col, badge_text) = Self::dial_status_badge(spec, item);
        let share = (item.size_mb as f32 / batch_total_mb.max(1.0)).clamp(0.08, 1.0);
        let lit_leds = ((share * 12.0).round() as usize).clamp(2, 12);
        let swap_t = (self.card_swap_at.elapsed().as_secs_f32() / CARD_SWAP_SECS).clamp(0., 1.);
        let swap_alpha = smoothstep(swap_t);
        let swap_dy = (1. - ease_out_quint(swap_t)) * 10.;

        let top_bar_col = if is_protected { GREEN } else { GOLD };

        let mut card = col()
            .w_full()
            .mt(px(swap_dy))
            .opacity(swap_alpha)
            .overflow_hidden()
            .rounded(px(18.))
            .bg(rgb(WHITE).opacity(0.99))
            .border_1()
            .border_color(rgb(0xe3e0d8))
            .shadow(hero_card_shadow())
            // Crisp 3.5px brand-orange (or emerald-protected) top accent rail
            .child(div().w_full().h(px(3.5)).bg(rgb(top_bar_col)));

        let mut body = col()
            .w_full()
            .px(px(26.))
            .pt(px(20.))
            .pb(px(24.))
            .gap(px(12.))
            // Row 1: ITEM 01 / 05  •  ● 低风险 · 可安全重建
            .child(
                row()
                    .justify_between()
                    .items_center()
                    .child(
                        mono_bold(
                            format!("ITEM {:02} / {:02}", item_pos + 1, total_items),
                            12.,
                            MUTED,
                        )
                        .whitespace_nowrap(),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .items_center()
                            .child(div().size(px(7.)).rounded_full().bg(rgb(dot_col)))
                            .child(semibold(badge_text, 12.2, dot_col).whitespace_nowrap()),
                    ),
            )
            // Row 2: Icon + Bold Item Name
            .child(
                row()
                    .gap(px(13.))
                    .items_center()
                    .child(self.item_visual(item.visual, 36.))
                    .child(
                        bold(item.name, 20.)
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate(),
                    ),
            )
            // Row 3: Crisp Cascadia Mono real path
            .child(
                mono(item.dir, 12.2, 0x4b4a45)
                    .w_full()
                    .whitespace_nowrap()
                    .truncate(),
            )
            // Row 4: MASSIVE Bold Mono Capacity + 12-Segment Orange LED Scale Bar
            .child(
                col()
                    .gap(px(9.))
                    .child(mono_bold(item.size_text, 32., INK).whitespace_nowrap())
                    .child(
                        row()
                            .w_full()
                            .gap(px(5.))
                            .children((0..12).map(|seg| {
                                let lit = seg < lit_leds;
                                div()
                                    .flex_1()
                                    .h(px(8.5))
                                    .rounded(px(2.5))
                                    .bg(rgb(if lit {
                                        if is_protected {
                                            GREEN
                                        } else if seg + 2 >= lit_leds {
                                            0xff8f3d
                                        } else {
                                            GOLD
                                        }
                                    } else {
                                        0xebe9e3
                                    }))
                            })),
                    ),
            );

        // Optional Row 4b: Bespoke mode-specific precision instrument module
        match spec.mode {
            BatchMode::InstallerMatch if !is_protected => {
                let mut parts = item.subtitle.split('→');
                let left_ver = parts.next().unwrap_or(item.subtitle).trim();
                let right_ver = parts.next().unwrap_or("已匹配本机").trim();
                body = body.child(
                    row()
                        .w_full()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(9.))
                        .bg(rgb(0xf7f5f0))
                        .border_1()
                        .border_color(rgb(0xe8e5dd))
                        .items_center()
                        .child(mono(left_ver, 11.5, MUTED).whitespace_nowrap())
                        .child(div().flex_1().h(px(1.5)).bg(rgb(GOLD).opacity(0.75)))
                        .child(icon(IconName::ArrowRight, 12., GOLD))
                        .child(
                            row()
                                .gap(px(5.))
                                .px(px(9.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(rgb(INK))
                                .child(div().size(px(6.)).rounded_full().bg(rgb(GREEN)))
                                .child(mono_bold(right_ver, 11., WHITE).whitespace_nowrap()),
                        ),
                );
            }
            BatchMode::DuplicateCompare => {
                if let Some(orig) = self.state.duplicate_original_for(slot, item_idx) {
                    body = body.child(
                        col()
                            .w_full()
                            .p(px(11.))
                            .gap(px(6.))
                            .rounded(px(10.))
                            .bg(rgb(0xf3faf7))
                            .border_1()
                            .border_color(rgb(0xd2ebe0))
                            .child(
                                row()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        row()
                                            .gap(px(6.))
                                            .child(icon(IconName::ShieldCheck, 13., GREEN))
                                            .child(
                                                semibold("已锁定保留原件", 11.5, GREEN)
                                                    .whitespace_nowrap(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgb(INK))
                                            .child(
                                                mono_bold("SHA-256 · 100%", 9.5, WHITE)
                                                    .whitespace_nowrap(),
                                            ),
                                    ),
                            )
                            .child(
                                mono(
                                    format!("{} ({})", orig.dir, orig.modified),
                                    11.,
                                    0x355c4d,
                                )
                                .whitespace_nowrap()
                                .truncate(),
                            ),
                    );
                }
            }
            BatchMode::LargeFolderSummary if !item.composition.is_empty() => {
                body = body.child(
                    col()
                        .w_full()
                        .p(px(10.))
                        .gap(px(6.))
                        .rounded(px(10.))
                        .bg(rgb(0xf7f5f0))
                        .border_1()
                        .border_color(rgb(0xe8e5dd))
                        .child(
                            row()
                                .w_full()
                                .h(px(8.))
                                .rounded(px(3.))
                                .overflow_hidden()
                                .gap(px(2.))
                                .children(item.composition.iter().map(|s| {
                                    div()
                                        .h_full()
                                        .w(relative(s.percent as f32 / 100.0))
                                        .bg(rgb(s.color))
                                })),
                        )
                        .child(row().gap(px(10.)).flex_wrap().children(
                            item.composition.iter().map(|s| {
                                row()
                                    .gap(px(4.))
                                    .items_center()
                                    .child(div().size(px(7.)).rounded(px(2.)).bg(rgb(s.color)))
                                    .child(
                                        mono(format!("{} {}%", s.label, s.percent), 10.5, 0x454440)
                                            .whitespace_nowrap(),
                                    )
                            }),
                        )),
                );
            }
            BatchMode::VerifiedResidue if !is_protected => {
                body = body.child(
                    row()
                        .gap(px(6.))
                        .flex_wrap()
                        .child(
                            row()
                                .gap(px(5.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(5.))
                                .bg(rgb(INK))
                                .child(div().size(px(5.5)).rounded_full().bg(rgb(GOLD)))
                                .child(mono_bold("UNLINKED", 10., WHITE).whitespace_nowrap()),
                        )
                        .children(item.evidence_tags.iter().map(|tag| {
                            row()
                                .gap(px(4.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(5.))
                                .bg(rgb(SOFT_GREEN))
                                .child(icon(IconName::ShieldCheck, 11.5, GREEN))
                                .child(semibold(*tag, 11., GREEN).whitespace_nowrap())
                        })),
                );
            }
            _ => {}
        }

        // Row 5: Clean Warm-Gray AI Evidence Box
        body = body.child(
            col()
                .w_full()
                .px(px(14.))
                .py(px(12.))
                .gap(px(4.))
                .rounded(px(11.))
                .bg(rgb(if is_protected { 0xf2faf6 } else { 0xf3f2ee }))
                .child(
                    label(item.reason, 13., 0x2f2e2b).line_height(px(20.)),
                )
                .child(
                    label(
                        format!("{} · 修改于 {}", item.evidence_detail, item.modified),
                        11.2,
                        MUTED,
                    )
                    .whitespace_nowrap()
                    .truncate(),
                ),
        );

        // Row 6: Tactile Hardware Decision Keys (ZERO checkboxes!)
        let actions = if is_protected {
            row()
                .w_full()
                .pt(px(4.))
                .child(
                    row()
                        .id("dial-btn-keep")
                        .flex_1()
                        .h(px(46.))
                        .cursor_pointer()
                        .justify_center()
                        .gap(px(7.))
                        .rounded(px(11.))
                        .bg(rgb(GREEN))
                        .hover(|s| s.bg(rgb(0x1c7d60)))
                        .child(icon(IconName::ShieldCheck, 16., WHITE))
                        .child(
                            semibold("确认保留此项（AI 已保护） →", 14.5, WHITE)
                                .font_weight(FontWeight::BOLD)
                                .whitespace_nowrap(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let span = this.sector_span_for(slot, item_idx);
                            if let Some(batch_done) = this.state.decide_ring_item_keep(item_idx) {
                                let now = Clock::now();
                                if let Some((a0, a1)) = span {
                                    this.departing_sector = Some((a0, a1, false, now));
                                }
                                this.blade_pop_at = now;
                                this.card_swap_at = now;
                                if batch_done {
                                    this.auto_recharge_pending = Some((slot, now));
                                }
                                cx.notify();
                            }
                        })),
                )
        } else {
            row()
                .w_full()
                .pt(px(4.))
                .gap(px(12.))
                .child(
                    row()
                        .id("dial-btn-keep")
                        .w(px(142.))
                        .h(px(46.))
                        .cursor_pointer()
                        .justify_center()
                        .rounded(px(11.))
                        .bg(rgb(0xf4f3ef))
                        .border_1()
                        .border_color(rgb(0xdfdcd4))
                        .hover(|s| s.bg(rgb(SOFT_GREEN)).border_color(rgb(GREEN)))
                        .child(semibold("保留此项", 14.5, INK).whitespace_nowrap())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let span = this.sector_span_for(slot, item_idx);
                            if let Some(batch_done) = this.state.decide_ring_item_keep(item_idx) {
                                let now = Clock::now();
                                if let Some((a0, a1)) = span {
                                    this.departing_sector = Some((a0, a1, false, now));
                                }
                                this.blade_pop_at = now;
                                this.card_swap_at = now;
                                if batch_done {
                                    this.auto_recharge_pending = Some((slot, now));
                                }
                                cx.notify();
                            }
                        })),
                )
                .child(
                    row()
                        .id("dial-btn-clean")
                        .flex_1()
                        .h(px(46.))
                        .cursor_pointer()
                        .justify_center()
                        .gap(px(6.))
                        .rounded(px(11.))
                        .bg(rgb(GOLD))
                        .border_1()
                        .border_color(rgb(0xff6b2b))
                        .shadow(keycap_shadow())
                        .hover(|s| s.bg(rgb(GOLD_HOVER)))
                        .child(
                            semibold(
                                format!("加入清理 · {} →", item.size_text),
                                14.5,
                                WHITE,
                            )
                            .font_weight(FontWeight::BOLD)
                            .whitespace_nowrap(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let span = this.sector_span_for(slot, item_idx);
                            if let Some((_mb, batch_done)) =
                                this.state.decide_ring_item_clean(item_idx)
                            {
                                let now = Clock::now();
                                this.sync_plan_counter_anim();
                                if let Some((a0, a1)) = span {
                                    this.departing_sector = Some((a0, a1, true, now));
                                }
                                this.adopt_anim = Some(AdoptAnim {
                                    started_at: now,
                                    card_count: 1,
                                });
                                this.blade_pop_at = now;
                                this.card_swap_at = now;
                                if batch_done {
                                    this.auto_recharge_pending = Some((slot, now));
                                }
                                cx.notify();
                            }
                        })),
                )
        };

        card = card.child(body.child(actions));
        card
    }

    /// Scene 2: Living Mechanical Batch Dial Ring (left) + Precision Decision Card (right)
    /// + 5-Step Bottom Sequencer Bar.
    fn ai_batches_workspace(
        &self,
        w: f32,
        h: f32,
        morph_t: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Div {
        let slot = self.state.current_slot;
        let spec = self.state.batch();
        let ring_items = self.state.ring_item_indices(slot);
        let remaining = self.state.ring_remaining_indices(slot);
        let total_items = ring_items.len().max(1);
        let consumed_count = total_items.saturating_sub(remaining.len());

        // Ensure focused item points to a remaining unresolved sector when any remain
        let raw_focus = self.state.focus_idx();
        let active_item_idx = if remaining.contains(&raw_focus) {
            Some(raw_focus)
        } else {
            remaining.first().copied()
        };
        let active_pos = active_item_idx
            .and_then(|idx| ring_items.iter().position(|&r| r == idx))
            .unwrap_or(0);

        let sizes: Vec<u32> = ring_items
            .iter()
            .map(|&idx| spec.items[idx].size_mb)
            .collect();
        let batch_total_mb: f32 = sizes.iter().map(|&m| m as f32).sum::<f32>().max(1.0);
        let spans = canvas_art::compute_dial_sectors(&sizes);

        // Morph handoff from MFT Ring (exit_t 0.45..1.00) -> full settled dial
        let ring_alpha = morph_t
            .map(|mt| smoothstep(((mt - 0.50) / 0.28).clamp(0., 1.)))
            .unwrap_or(1.0);
        let card_enter = morph_t
            .map(|mt| ((mt - 0.56) / 0.44).clamp(0., 1.))
            .unwrap_or(1.0);
        let card_alpha = smoothstep(card_enter);
        let card_slide_x = (1. - ease_out_quint(card_enter)) * 38.;
        let conn_draw = morph_t
            .map(|mt| ((mt - 0.62) / 0.36).clamp(0., 1.))
            .unwrap_or(1.0);
        let nav_alpha = morph_t
            .map(|mt| smoothstep(((mt - 0.54) / 0.38).clamp(0., 1.)))
            .unwrap_or(1.0);

        let blade_pop_t = if let Some(mt) = morph_t {
            ((mt - 0.58) / 0.40).clamp(0., 1.)
        } else {
            (self.blade_pop_at.elapsed().as_secs_f32() / BLADE_POP_SECS).clamp(0., 1.)
        };
        let recharge_t = if morph_t.is_some() {
            1.0
        } else {
            (self.ring_recharge_at.elapsed().as_secs_f32() / RECHARGE_SECS).clamp(0., 1.)
        };

        let sectors_draw: Vec<DialSectorDraw> = ring_items
            .iter()
            .enumerate()
            .map(|(pos, &item_idx)| DialSectorDraw {
                a0: spans[pos].0,
                a1: spans[pos].1,
                resolved: self.state.is_ring_item_resolved(slot, item_idx),
                focused: active_item_idx == Some(item_idx),
                protected: spec.items[item_idx].role.is_protected(),
                shade_idx: pos,
            })
            .collect();

        let departing = self.departing_sector.map(|(a0, a1, cleaned, started)| {
            DepartingSector {
                a0,
                a1,
                t: (started.elapsed().as_secs_f32() / DEPART_SLICE_SECS).clamp(0., 1.),
                cleaned,
            }
        });
        let adopt_flight = self.adopt_anim.map(|a| {
            (
                (a.started_at.elapsed().as_secs_f32() / ADOPT_FLIGHT_SECS).clamp(0., 1.),
                a.card_count,
            )
        });

        let geom = AiDialGeometry::for_bounds(Bounds::new(Point::default(), size(px(w), px(h))));
        let cx_f = f32::from(geom.center.x);
        let cy_f = f32::from(geom.center.y);
        let (rem_adopt_count, rem_adopt_mb) = self.state.ring_remaining_adoptable(slot);
        let (total_plan_count, _) = self.state.plan_totals();
        let shown_plan_mb = self.displayed_plan_mb();
        let (slot_plan_count, slot_plan_mb) = self.state.plan_in_slot(slot);

        let mut root = div().relative().flex_1().w_full().min_h(px(0.));

        // 1. Living Mechanical Dial Ring Canvas (60-tick dial, sectors, protruding orange blade, dashed curve, flights)
        let sectors_for_paint = sectors_draw.clone();
        root = root.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    canvas_art::paint_ai_dial_stage(
                        window,
                        bounds,
                        &sectors_for_paint,
                        blade_pop_t,
                        recharge_t,
                        ring_alpha,
                        conn_draw,
                        departing,
                        adopt_flight.map(|(t, _)| t),
                        adopt_flight.map(|(_, c)| c).unwrap_or(0),
                    );
                },
            )
            .absolute()
            .size_full(),
        );

        // 2. Clickable Sector Number Badges (01..05) placed cleanly on each remaining solid sector!
        if morph_t.is_none() && recharge_t > 0.65 {
            let label_alpha = smoothstep(((recharge_t - 0.65) / 0.35).clamp(0., 1.));
            for (pos, &item_idx) in ring_items.iter().enumerate() {
                if self.state.is_ring_item_resolved(slot, item_idx) {
                    continue;
                }
                let is_foc = active_item_idx == Some(item_idx);
                let (a0, a1) = spans[pos];
                let mid_deg = (a0 + a1) * 0.5;
                let r_mid = (geom.inner_r + geom.outer_r) * 0.5
                    + if is_foc { geom.protrude_extra * 0.45 } else { 0.0 };
                let (s, c) = mid_deg.to_radians().sin_cos();
                let lx = cx_f + r_mid * c;
                let ly = cy_f + r_mid * s;

                root = root.child(
                    row()
                        .id(format!("dial-sector-{slot}-{item_idx}"))
                        .absolute()
                        .left(px(lx - 22.))
                        .top(px(ly - 16.))
                        .w(px(44.))
                        .h(px(32.))
                        .cursor_pointer()
                        .justify_center()
                        .items_center()
                        .opacity(label_alpha)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.state.focus_idx() != item_idx {
                                let now = Clock::now();
                                this.state.set_focus(item_idx);
                                this.blade_pop_at = now;
                                this.card_swap_at = now;
                                cx.notify();
                            }
                        }))
                        .when(!is_foc || consumed_count > 0, |d| {
                            d.child(
                                mono_bold(
                                    format!("{:02}", pos + 1),
                                    13.,
                                    if is_foc { WHITE } else { 0xfaf9f7 },
                                )
                                .opacity(if is_foc { 0.92 } else { 0.85 })
                                .whitespace_nowrap(),
                            )
                        }),
                );
            }
        }

        // 3. Sculpted Pure-White Center Dial Face Readout (matches approved Images 1 & 2!)
        let center_box = geom.inner_r * 1.82;
        let center_content: Div = if let Some(item_idx) = active_item_idx {
            let item = &spec.items[item_idx];
            let top_caption = if consumed_count == 0 {
                format!("BATCH {:02} / {:02} · {}", slot + 1, self.state.batch_count(), spec.short_name)
            } else {
                format!(
                    "BATCH {:02} / {:02} · 剩余 {} / {} 项",
                    slot + 1,
                    self.state.batch_count(),
                    remaining.len(),
                    total_items
                )
            };
            let done_ratio = consumed_count as f32 / total_items as f32;

            col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(
                    mono(top_caption, 11.5, MUTED)
                        .whitespace_nowrap(),
                )
                .child(
                    mono_bold(item.size_text, 34., INK)
                        .whitespace_nowrap(),
                )
                .when(consumed_count == 0, |c| {
                    c.child(
                        label(
                            format!("当前聚焦 · 第 {} / {} 项", active_pos + 1, total_items),
                            13.,
                            MUTED,
                        )
                        .whitespace_nowrap(),
                    )
                })
                .when(consumed_count > 0, |c| {
                    c.child(
                        div()
                            .mt(px(2.))
                            .w(px(118.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(0xebe9e3))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(done_ratio.clamp(0.08, 1.0)))
                                    .rounded_full()
                                    .bg(rgb(GOLD)),
                            ),
                    )
                    .child(
                        label(
                            if remaining.len() == 1 {
                                format!("已处理 {consumed_count} 项 · 最后 1 项清空本批")
                            } else {
                                format!("已处理 {consumed_count} 项 · 即将清空本批")
                            },
                            11.8,
                            MUTED,
                        )
                        .whitespace_nowrap(),
                    )
                })
        } else {
            // Ring completely emptied! Celebratory cleared dial state
            col()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .child(icon(IconName::CircleCheckBig, 30., GREEN))
                .child(bold("本批圆环已清空", 18.))
                .child(
                    label(
                        if slot_plan_count > 0 {
                            format!(
                                "已加入计划 {slot_plan_count} 项 · {}",
                                DemoState::format_mb(slot_plan_mb)
                            )
                        } else {
                            "本批已全部由你保留".into()
                        },
                        12.,
                        MUTED,
                    )
                    .whitespace_nowrap(),
                )
        };

        root = root.child(
            div()
                .absolute()
                .left(px(cx_f - center_box * 0.5))
                .top(px(cy_f - center_box * 0.5))
                .w(px(center_box))
                .h(px(center_box))
                .flex()
                .items_center()
                .justify_center()
                .opacity(ring_alpha)
                .child(center_content),
        );

        // 4. Right Precision Decision Panel + Subtle One-Click Whole-Ring Link Below
        let card_top = (geom.card_anchor_y - 196.).clamp(34., (h - 460.).max(34.));
        let right_panel = if let Some(item_idx) = active_item_idx {
            col()
                .w(px(geom.card_w))
                .gap(px(16.))
                .child(self.render_dial_decision_card(
                    slot,
                    spec,
                    item_idx,
                    active_pos,
                    total_items,
                    batch_total_mb,
                    cx,
                ))
                // Subtle centered divider action for one-click adopting the whole ring (non-explicit batches)
                .when(rem_adopt_count >= 2, |c| {
                    c.child(
                        row()
                            .id("dial-btn-adopt-all")
                            .w_full()
                            .cursor_pointer()
                            .items_center()
                            .justify_center()
                            .gap(px(12.))
                            .py(px(4.))
                            .hover(|s| s.opacity(0.72))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some((cnt, _mb)) = this.state.adopt_remaining_ring_batch() {
                                    let now = Clock::now();
                                    this.sync_plan_counter_anim();
                                    this.adopt_anim = Some(AdoptAnim {
                                        started_at: now,
                                        card_count: cnt,
                                    });
                                    this.auto_recharge_pending = Some((slot, now));
                                    cx.notify();
                                }
                            }))
                            .child(div().w(px(28.)).h(px(1.)).bg(rgb(0xd8d5cd)))
                            .child(
                                label(
                                    format!(
                                        "或者直接整批采纳本圈剩余 {rem_adopt_count} 项（{}）",
                                        DemoState::format_mb(rem_adopt_mb)
                                    ),
                                    12.5,
                                    0x5c5b56,
                                )
                                .whitespace_nowrap(),
                            )
                            .child(div().w(px(28.)).h(px(1.)).bg(rgb(0xd8d5cd))),
                    )
                })
                // For explicit batches (Duplicates / Large Folders), give a clean quiet skip/next-batch link
                .when(spec.requires_explicit_selection(), |c| {
                    c.child(
                        row()
                            .id("dial-btn-skip-batch")
                            .w_full()
                            .cursor_pointer()
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .py(px(4.))
                            .hover(|s| s.opacity(0.72))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(next) = this.state.defer_current_batch() {
                                    let _ = next;
                                    this.trigger_ring_recharge();
                                    cx.notify();
                                }
                            }))
                            .child(div().w(px(24.)).h(px(1.)).bg(rgb(0xd8d5cd)))
                            .child(
                                label("此批由你逐项决定 · 或跳过先看下一批 →", 12., MUTED)
                                    .whitespace_nowrap(),
                            )
                            .child(div().w(px(24.)).h(px(1.)).bg(rgb(0xd8d5cd))),
                    )
                })
        } else {
            // Empty-ring summary card (shown during hold or when returning to an already-cleared batch)
            let next_slot = self.state.next_undecided_slot(slot);
            col()
                .w(px(geom.card_w))
                .p(px(28.))
                .gap(px(14.))
                .rounded(px(18.))
                .bg(rgb(WHITE).opacity(0.98))
                .border_1()
                .border_color(rgb(0xe3e0d8))
                .shadow(hero_card_shadow())
                .child(
                    row()
                        .gap(px(10.))
                        .items_center()
                        .child(icon(IconName::CircleCheckBig, 24., GREEN))
                        .child(bold(format!("{} · 本圈已完成", spec.short_name), 19.)),
                )
                .child(label(
                    if slot_plan_count > 0 {
                        format!(
                            "本批共 {} 项已加入待清理计划（{}），其余已安全保留。",
                            slot_plan_count,
                            DemoState::format_mb(slot_plan_mb)
                        )
                    } else {
                        "本批所有文件均已保留，未加入待清理计划。".into()
                    },
                    13.2,
                    MUTED,
                ))
                .child(
                    row()
                        .pt(px(6.))
                        .gap(px(10.))
                        .child(
                            row()
                                .id("dial-btn-reset-ring")
                                .cursor_pointer()
                                .px(px(16.))
                                .h(px(42.))
                                .gap(px(6.))
                                .rounded(px(10.))
                                .bg(rgb(0xf4f3ef))
                                .border_1()
                                .border_color(rgb(0xdfdcd4))
                                .hover(|s| s.border_color(rgb(GOLD)))
                                .child(icon(IconName::RotateCcw, 14., INK))
                                .child(semibold("重新展开本圈", 13.5, INK).whitespace_nowrap())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state.reset_ring_batch(slot);
                                    this.sync_plan_counter_anim();
                                    this.trigger_ring_recharge();
                                    cx.notify();
                                })),
                        )
                        .when_some(next_slot, |r, ns| {
                            r.child(
                                row()
                                    .id("dial-btn-load-next")
                                    .flex_1()
                                    .cursor_pointer()
                                    .justify_center()
                                    .h(px(42.))
                                    .gap(px(6.))
                                    .rounded(px(10.))
                                    .bg(rgb(GOLD))
                                    .shadow(keycap_shadow())
                                    .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                    .child(
                                        semibold(
                                            format!(
                                                "载入下一批 · {} →",
                                                self.state.batch_at(ns).short_name
                                            ),
                                            13.5,
                                            WHITE,
                                        )
                                        .font_weight(FontWeight::BOLD)
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.select_slot(ns);
                                        this.trigger_ring_recharge();
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(next_slot.is_none() && total_plan_count > 0, |r| {
                            r.child(
                                row()
                                    .id("dial-btn-open-plan")
                                    .flex_1()
                                    .cursor_pointer()
                                    .justify_center()
                                    .h(px(42.))
                                    .gap(px(6.))
                                    .rounded(px(10.))
                                    .bg(rgb(CHARCOAL_PILL))
                                    .hover(|s| s.bg(rgb(0x2c2b29)))
                                    .child(icon(IconName::FileCheck, 15., GOLD_BRIGHT))
                                    .child(
                                        semibold(
                                            format!(
                                                "核对待清理计划 ({total_plan_count} 项 · {})",
                                                DemoState::format_mb(shown_plan_mb)
                                            ),
                                            13.5,
                                            WHITE,
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.open_plan_review();
                                        cx.notify();
                                    })),
                            )
                        }),
                )
        };

        root = root.child(
            div()
                .absolute()
                .left(px(geom.card_left + card_slide_x))
                .top(px(card_top))
                .opacity(card_alpha)
                .child(right_panel),
        );

        // 5. Bottom 5-Step Hardware Sequencer Navigation (pinned cleanly along bottom)
        root = root.child(
            div()
                .absolute()
                .left(px(36.))
                .right(px(36.))
                .bottom(px(22.))
                .opacity(nav_alpha)
                .child(self.bottom_batch_nav(cx)),
        );

        root
    }

    // -------------------------------------------------------------------------
    // IN-WINDOW MODALS (UNIFIED PLAN REVIEW / SIMULATED CLEAN / HISTORY / SETTINGS)
    // -------------------------------------------------------------------------

    fn modal_overlay(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.state.modal == ModalView::None {
            return None;
        }
        let (plan_count, plan_mb) = self.state.plan_totals();

        let dialog: Div = match self.state.modal {
            ModalView::None => return None,
            ModalView::PlanReview => {
                let planned = self.state.planned_items();
                col()
                    .w(px(640.))
                    .max_h(px(580.))
                    .overflow_hidden()
                    .p(px(24.))
                    .gap(px(14.))
                    .rounded(px(20.))
                    .bg(rgb(WHITE))
                    .border_1()
                    .border_color(rgb(LINE))
                    .shadow(hero_card_shadow())
                    .child(
                        row()
                            .justify_between()
                            .child(
                                row()
                                    .gap(px(9.))
                                    .child(icon(IconName::FileCheck, 20., GOLD))
                                    .child(bold(
                                        format!(
                                            "待确认清理计划 · {plan_count} 项 · {}",
                                            DemoState::format_mb(plan_mb)
                                        ),
                                        17.5,
                                    )),
                            )
                            .child(
                                row()
                                    .id("close-plan-modal")
                                    .cursor_pointer()
                                    .size(px(30.))
                                    .justify_center()
                                    .rounded_full()
                                    .hover(|s| s.bg(rgb(0xf4f2ec)))
                                    .child(icon(IconName::X, 16., MUTED))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.modal = ModalView::None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .items_start()
                            .gap(px(8.))
                            .p(px(11.))
                            .rounded(px(10.))
                            .bg(rgb(0xfff6f1))
                            .border_1()
                            .border_color(rgb(GOLD_BORDER))
                            .child(
                                div()
                                    .pt(px(2.))
                                    .child(icon(IconName::ShieldCheck, 15., GOLD_TEXT)),
                            )
                            .child(
                                label(
                                    "仅列出你已采纳或手动选择的项目，安全例外与重复原件均已排除；点击确认仅执行离线模拟，不会触碰真实磁盘。",
                                    11.8,
                                    GOLD_TEXT,
                                )
                                .flex_1()
                                .min_w_0()
                                .line_height(px(17.)),
                            ),
                    )
                    .when(planned.is_empty(), |c| {
                        c.child(
                            col()
                                .py(px(34.))
                                .items_center()
                                .gap(px(8.))
                                .child(icon(IconName::FileCheck, 32., 0xc4c1b9))
                                .child(semibold("待确认计划目前为空", 14.5, INK))
                                .child(label(
                                    "默认不预选任何内容；请在各批次中采纳建议或手动选择后在此统一核对。",
                                    12.5,
                                    MUTED,
                                )),
                        )
                    })
                    .when(!planned.is_empty(), |c| {
                        c.child(
                            col()
                                .id("plan-items-scroll")
                                .max_h(px(310.))
                                .overflow_y_scroll()
                                .gap(px(8.))
                                .children(planned.into_iter().map(|p| {
                                    let raw_b = p.raw_batch;
                                    let item_idx = p.item_idx;
                                    row()
                                        .w_full()
                                        .p(px(11.))
                                        .gap(px(10.))
                                        .rounded(px(12.))
                                        .bg(rgb(0xfaf8f4))
                                        .border_1()
                                        .border_color(rgb(LINE))
                                        .child(self.item_visual(p.item.visual, 26.))
                                        .child(
                                            col()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.))
                                                .child(
                                                    row()
                                                        .gap(px(6.))
                                                        .child(
                                                            semibold(p.item.name, 13., INK)
                                                                .whitespace_nowrap()
                                                                .truncate(),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(7.))
                                                                .py(px(1.))
                                                                .rounded_full()
                                                                .bg(rgb(0xefede6))
                                                                .child(
                                                                    label(
                                                                        p.batch_name,
                                                                        10.5,
                                                                        MUTED,
                                                                    )
                                                                    .whitespace_nowrap(),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    label(p.item.dir, 11., MUTED)
                                                        .whitespace_nowrap()
                                                        .truncate(),
                                                ),
                                        )
                                        .child(
                                            semibold(p.item.size_text, 13., GOLD_TEXT)
                                                .whitespace_nowrap(),
                                        )
                                        .child(
                                            row()
                                                .id(format!("plan-remove-{raw_b}-{item_idx}"))
                                                .cursor_pointer()
                                                .px(px(9.))
                                                .h(px(26.))
                                                .rounded_full()
                                                .bg(rgb(WHITE))
                                                .border_1()
                                                .border_color(rgb(LINE))
                                                .hover(|s| s.border_color(rgb(GOLD)))
                                                .child(
                                                    semibold("移出", 11., MUTED)
                                                        .whitespace_nowrap(),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.state
                                                        .remove_planned_item(raw_b, item_idx);
                                                    this.sync_plan_counter_anim();
                                                    cx.notify();
                                                })),
                                        )
                                })),
                        )
                    })
                    .child(
                        row()
                            .justify_between()
                            .items_center()
                            .pt(px(4.))
                            .child(
                                label(
                                    format!(
                                        "已完成 {} / {} 批决策",
                                        self.state
                                            .batch_decision
                                            .iter()
                                            .filter(|&&d| matches!(
                                                d,
                                                BatchDecision::Adopted | BatchDecision::Kept
                                            ))
                                            .count(),
                                        self.state.batch_count()
                                    ),
                                    12.,
                                    MUTED,
                                ),
                            )
                            .child(
                                row()
                                    .gap(px(10.))
                                    .child(
                                        row()
                                            .id("plan-cancel-btn")
                                            .cursor_pointer()
                                            .px(px(18.))
                                            .h(px(40.))
                                            .rounded_full()
                                            .bg(rgb(0xf4f2ec))
                                            .child(semibold("返回继续核对", 13., INK))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.state.modal = ModalView::None;
                                                cx.notify();
                                            })),
                                    )
                                    .when(plan_count > 0, |r| {
                                        r.child(
                                            row()
                                                .id("confirm-run-sim-btn")
                                                .cursor_pointer()
                                                .gap(px(6.))
                                                .px(px(20.))
                                                .h(px(40.))
                                                .rounded_full()
                                                .bg(rgb(GOLD))
                                                .shadow(gold_button_shadow())
                                                .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                                .child(icon(IconName::Check, 15., WHITE))
                                                .child(
                                                    semibold(
                                                        format!(
                                                            "确认模拟清理 · {}",
                                                            DemoState::format_mb(plan_mb)
                                                        ),
                                                        13.5,
                                                        WHITE,
                                                    )
                                                    .font_weight(FontWeight::BOLD)
                                                    .whitespace_nowrap(),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.state.start_simulated_clean();
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            ),
                    )
            }

            ModalView::Cleaning => {
                let p = self.state.clean_progress();
                col()
                    .w(px(460.))
                    .p(px(28.))
                    .gap(px(14.))
                    .items_center()
                    .rounded(px(20.))
                    .bg(rgb(WHITE))
                    .border_1()
                    .border_color(rgb(LINE))
                    .shadow(hero_card_shadow())
                    .child(icon(IconName::Sparkles, 28., GOLD_TEXT))
                    .child(bold("正在执行离线模拟清理...", 17.))
                    .child(
                        div()
                            .w_full()
                            .h(px(8.))
                            .rounded_full()
                            .bg(rgb(0xf0eee8))
                            .overflow_hidden()
                            .child(div().h_full().w(relative(p)).rounded_full().bg(rgb(GOLD))),
                    )
                    .child(label(
                        format!("进度 {:.0}% · 仅更新演示记录，不改动真实磁盘", p * 100.),
                        12.,
                        MUTED,
                    ))
            }

            ModalView::CleanDone => col()
                .w(px(480.))
                .p(px(28.))
                .gap(px(12.))
                .items_center()
                .rounded(px(20.))
                .bg(rgb(WHITE))
                .border_1()
                .border_color(rgb(LINE))
                .shadow(hero_card_shadow())
                .child(
                    div()
                        .size(px(46.))
                        .rounded_full()
                        .bg(rgb(SOFT_GREEN))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::CircleCheckBig, 26., GREEN)),
                )
                .child(bold("离线模拟清理已完成", 18.))
                .child(label(
                    format!(
                        "本次模拟释放 {}（共 {} 项），已记入右上角「操作记录」，未改动任何真实文件。",
                        DemoState::format_mb(self.state.last_cleaned_mb),
                        self.state.last_cleaned_count
                    ),
                    13.,
                    MUTED,
                ))
                .child(
                    row().mt(px(6.)).child(
                        row()
                            .id("done-close-btn")
                            .cursor_pointer()
                            .px(px(22.))
                            .h(px(40.))
                            .rounded_full()
                            .bg(rgb(CHARCOAL_PILL))
                            .child(semibold("返回空间概览", 13.5, WHITE))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.modal = ModalView::None;
                                cx.notify();
                            })),
                    ),
                ),

            ModalView::History => col()
                .w(px(540.))
                .p(px(24.))
                .gap(px(14.))
                .rounded(px(20.))
                .bg(rgb(WHITE))
                .border_1()
                .border_color(rgb(LINE))
                .shadow(hero_card_shadow())
                .child(
                    row()
                        .justify_between()
                        .child(bold("本次演示操作记录", 17.))
                        .child(
                            row()
                                .id("close-history")
                                .cursor_pointer()
                                .size(px(30.))
                                .justify_center()
                                .rounded_full()
                                .hover(|s| s.bg(rgb(0xf4f2ec)))
                                .child(icon(IconName::X, 16., MUTED))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.modal = ModalView::None;
                                    cx.notify();
                                })),
                        ),
                )
                .when(self.state.history.is_empty(), |c| {
                    c.child(
                        col()
                            .py(px(28.))
                            .items_center()
                            .gap(px(6.))
                            .child(icon(IconName::Clock, 28., 0xb8bdc6))
                            .child(label(
                                "暂无执行记录 · 在「待确认计划」确认模拟清理后将显示在此",
                                13.,
                                MUTED,
                            )),
                    )
                })
                .when(!self.state.history.is_empty(), |c| {
                    c.child(
                        col()
                            .gap(px(8.))
                            .children(self.state.history.iter().rev().take(6).map(|rec| {
                                col()
                                    .p(px(12.))
                                    .gap(px(4.))
                                    .rounded(px(12.))
                                    .bg(rgb(0xfaf8f2))
                                    .child(
                                        row()
                                            .justify_between()
                                            .child(semibold(rec.summary.clone(), 13.5, INK))
                                            .child(semibold(
                                                format!(
                                                    "{} · {}",
                                                    rec.action_label,
                                                    DemoState::format_mb(rec.total_mb)
                                                ),
                                                12.,
                                                GREEN,
                                            )),
                                    )
                                    .child(label(rec.item_names.join("、"), 11.5, MUTED))
                            })),
                    )
                }),

            ModalView::Settings => col()
                .w(px(520.))
                .p(px(24.))
                .gap(px(14.))
                .rounded(px(20.))
                .bg(rgb(WHITE))
                .border_1()
                .border_color(rgb(LINE))
                .shadow(hero_card_shadow())
                .child(
                    row()
                        .justify_between()
                        .child(bold("演示说明与安全边界", 17.))
                        .child(
                            row()
                                .id("close-settings")
                                .cursor_pointer()
                                .size(px(30.))
                                .justify_center()
                                .rounded_full()
                                .hover(|s| s.bg(rgb(0xf4f2ec)))
                                .child(icon(IconName::X, 16., MUTED))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.modal = ModalView::None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    col()
                        .p(px(14.))
                        .gap(px(8.))
                        .rounded(px(12.))
                        .bg(rgb(0xfaf8f2))
                        .child(semibold("1. 纯离线演示，不触碰真实磁盘", 13., INK))
                        .child(label(
                            "本程序仅使用离线样例数据展示空间概览、AI 分批建议与列表视图，不扫描磁盘、不调用网络 AI、不删除任何真实文件。",
                            12.,
                            MUTED,
                        ))
                        .child(semibold("2. 先风险后置信度，安全例外不可随批采纳", 13., INK))
                        .child(label(
                            "按可重建缓存 → 证据充分残留 → 旧安装包 → 重复文件 → 大文件夹依次递交；默认待确认计划为空，安全例外与重复原件锁定保留，最终由你统一核对确认。",
                            12.,
                            MUTED,
                        )),
                ),
        };

        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .inset_0()
                .bg(rgb(0x16181d).opacity(0.28))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.state.modal != ModalView::Cleaning {
                        this.state.modal = ModalView::None;
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .id("modal-card-stop")
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }))
                        .child(dialog),
                ),
        )
    }
}

impl Render for ReviewDemo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state.stage == OverviewStage::Analyzing {
            if self.state.analyze_done() {
                self.state.finish_ai_analysis();
                cx.notify();
            } else {
                window.request_animation_frame();
            }
        }
        if let Some((_, _, _, started)) = self.departing_sector {
            if started.elapsed().as_secs_f32() >= DEPART_SLICE_SECS {
                self.departing_sector = None;
            } else {
                window.request_animation_frame();
            }
        }
        if let Some((from_slot, started)) = self.auto_recharge_pending {
            if started.elapsed().as_secs_f32() >= EMPTY_HOLD_SECS {
                self.auto_recharge_pending = None;
                if let Some(next_slot) = self.state.advance_to_next_undecided(from_slot) {
                    let _ = next_slot;
                    self.trigger_ring_recharge();
                }
                cx.notify();
            } else {
                window.request_animation_frame();
            }
        }
        if let Some(anim) = self.adopt_anim {
            if anim.started_at.elapsed().as_secs_f32() >= ADOPT_FLIGHT_SECS {
                self.adopt_anim = None;
            } else {
                window.request_animation_frame();
            }
        }
        if self.blade_pop_at.elapsed().as_secs_f32() < BLADE_POP_SECS
            || self.card_swap_at.elapsed().as_secs_f32() < CARD_SWAP_SECS
            || self.ring_recharge_at.elapsed().as_secs_f32() < RECHARGE_SECS
            || self.plan_mb_changed_at.elapsed().as_secs_f32() < 0.68
            || self.mft_intro() < 1.
            || self.tab_intro() < 1.
        {
            window.request_animation_frame();
        }
        if self.state.modal == ModalView::Cleaning {
            if self.state.clean_progress() >= 1. {
                self.state.finish_simulated_clean();
                self.sync_plan_counter_anim();
                cx.notify();
            } else {
                window.request_animation_frame();
            }
        }

        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width).max(1080.);
        let vh = f32::from(viewport.height).max(700.);
        let body_h = (vh - 54.).max(620.);
        let morph_t = if self.state.stage == OverviewStage::Analyzing {
            self.state.analyze_exit_progress()
        } else {
            0.0
        };
        let is_ai_stage = self.state.tab == TopTab::Overview
            && (self.state.stage == OverviewStage::AiBatches || morph_t > 0.35);

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(INK))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        canvas_art::paint_atmosphere(window, bounds, is_ai_stage);
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                col()
                    .relative()
                    .size_full()
                    .child(self.topbar(window, cx))
                    .child(match self.state.tab {
                        TopTab::Overview => match self.state.stage {
                            OverviewStage::MftRing => self.mft_ring_workspace(vw, body_h, cx),
                            OverviewStage::Analyzing => div()
                                .relative()
                                .flex_1()
                                .w_full()
                                .min_h(px(0.))
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .child(self.mft_ring_workspace(vw, body_h, cx)),
                                )
                                .when(morph_t > 0.45, |stack| {
                                    stack.child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .child(self.ai_batches_workspace(
                                                vw,
                                                body_h,
                                                Some(morph_t),
                                                cx,
                                            )),
                                    )
                                }),
                            OverviewStage::AiBatches => {
                                self.ai_batches_workspace(vw, body_h, None, cx)
                            }
                        },
                        TopTab::ListView => self.list_workspace(cx),
                    }),
            )
            .when_some(self.modal_overlay(cx), |root, modal| root.child(modal))
    }
}
