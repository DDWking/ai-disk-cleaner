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
    canvas_art::{self, RingGeometry},
    state::{
        BatchDecision, BatchItemSpec, BatchMode, BatchSpec, Confidence,
        DRIVE_FREE_GB, DRIVE_TOTAL_GB, DRIVE_USED_GB, DemoState, ItemRole, ItemVisual,
        LIST_ENTRIES, ListCategory, MFT_DIRS, ModalView, OverviewStage, RiskTier, TopTab,
    },
    *,
};
use crate::flow::FILES;

const BATCH_SWITCH_SECS: f32 = 0.42;
const ADOPT_FLIGHT_SECS: f32 = 0.56;
const ADOPT_ADVANCE_AT: f32 = 0.40;
const PLAN_COUNT_SECS: f32 = 0.48;

#[derive(Clone, Copy)]
struct BatchSwitchAnim {
    dir: f32, // +1.0 = advancing forward, -1.0 = stepping backward
    started_at: Clock,
}

#[derive(Clone, Copy)]
struct AdoptAnim {
    started_at: Clock,
    card_count: usize,
    from_slot: usize,
    auto_advance: bool,
    advanced: bool,
}

pub(super) struct ReviewDemo {
    state: DemoState,
    logo: Arc<Image>,
    icons: Vec<Arc<Image>>,
    opened_at: Clock,
    from_splash: bool,
    tab_switched_at: Clock,
    batch_switch: Option<BatchSwitchAnim>,
    adopt_anim: Option<AdoptAnim>,
    plan_mb_from: f32,
    plan_mb_to: f32,
    plan_mb_changed_at: Clock,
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
        Self {
            state: DemoState::new(initial),
            logo: image(LOGO),
            icons: FILES.iter().map(|f| image(f.icon)).collect(),
            opened_at: now,
            from_splash,
            tab_switched_at: now,
            batch_switch: None,
            adopt_anim: None,
            plan_mb_from: 0.,
            plan_mb_to: 0.,
            plan_mb_changed_at: now,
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

    fn record_batch_switch(&mut self, from_slot: usize, to_slot: usize) {
        if from_slot != to_slot {
            let dir = if to_slot > from_slot { 1.0 } else { -1.0 };
            self.batch_switch = Some(BatchSwitchAnim {
                dir,
                started_at: Clock::now(),
            });
        }
    }

    fn batch_switch_progress(&self) -> Option<(BatchSwitchAnim, f32)> {
        let anim = self.batch_switch?;
        let t = (anim.started_at.elapsed().as_secs_f32() / BATCH_SWITCH_SECS).clamp(0., 1.);
        if t >= 1.0 {
            None
        } else {
            Some((anim, t))
        }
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
    // OVERVIEW STAGE B: PROACTIVE AI SUGGESTION STAGE (TAILORED PER BATCH)
    // -------------------------------------------------------------------------

    fn risk_badge_colors(risk: RiskTier, conf: Confidence) -> (u32, u32) {
        match (risk, conf) {
            (RiskTier::Low, Confidence::High) => (SOFT_GREEN, GREEN),
            (RiskTier::Verify, _) => (GOLD_SOFT, GOLD_TEXT),
            _ => (0xf1efe9, INK),
        }
    }

    /// Precision Swiss/Braun industrial module card for Auto/Verify batches (Cache / Residue / Installers).
    /// Zero checkboxes: uses proportional footprint, Mono telemetry, 12-segment volume LED bar,
    /// bespoke instrument internals (Version Caliper / Unlinked Status), and explicit「保留此项」switch.
    #[allow(clippy::too_many_arguments)]
    fn suggested_item_card(
        &self,
        slot: usize,
        item_idx: usize,
        spec: &BatchSpec,
        item: &BatchItemSpec,
        flex_weight: f32,
        share_ratio: f32,
        focused: bool,
        in_plan: bool,
        slide_y: f32,
        alpha: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let border_col = if in_plan {
            GOLD
        } else if focused {
            INK
        } else {
            0xdedbd4
        };
        let top_rail_col = if in_plan || focused { GOLD } else { 0xd0cdc6 };
        let module_prefix = match spec.mode {
            BatchMode::CacheByApp => "CACHE",
            BatchMode::VerifiedResidue => "RESIDUE",
            BatchMode::InstallerMatch => "SETUP",
            _ => "ITEM",
        };
        let lit_leds = ((share_ratio * 12.0).round() as usize).clamp(2, 12);
        let lift_y = if focused { -3.0 } else { 0.0 };

        col()
            .id(format!("sugg-card-{slot}-{item_idx}"))
            .flex_1()
            .flex_grow(flex_weight)
            .min_w(px(0.))
            .cursor_pointer()
            .mt(px((slide_y + lift_y).max(0.)))
            .mb(px((-lift_y).max(0.)))
            .rounded(px(14.))
            .overflow_hidden()
            .bg(rgb(if in_plan { 0xfff8f4 } else { WHITE }).opacity(0.98))
            .border_1()
            .border_color(rgb(border_col))
            .shadow(if focused {
                hero_card_shadow()
            } else {
                instrument_shadow()
            })
            .opacity(alpha)
            .hover(|s| s.border_color(rgb(GOLD)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.state.focus_idx() != item_idx {
                    this.state.set_focus(item_idx);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.set_focus(item_idx);
                cx.notify();
            }))
            // Precision hardware top accent rail
            .child(
                div()
                    .w_full()
                    .h(px(if focused || in_plan { 3.5 } else { 2.5 }))
                    .bg(rgb(top_rail_col)),
            )
            // Main body
            .child(
                col()
                    .flex_1()
                    .px(px(15.))
                    .pt(px(11.))
                    .pb(px(13.))
                    .gap(px(8.))
                    // Technical micro-telemetry strip: CODE + App/Group + Oversized Mono Size
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                row()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.))
                                            .py(px(1.5))
                                            .rounded(px(4.))
                                            .bg(rgb(if focused { INK } else { 0xf0eee8 }))
                                            .child(
                                                mono_bold(
                                                    format!("{module_prefix}·{:02}", item_idx + 1),
                                                    10.,
                                                    if focused { WHITE } else { MUTED },
                                                )
                                                .whitespace_nowrap(),
                                            ),
                                    )
                                    .child(
                                        label(item.app_or_group, 11.2, MUTED)
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_nowrap()
                                            .truncate(),
                                    ),
                            )
                            .child(
                                mono_bold(
                                    item.size_text,
                                    if flex_weight < 1.25 { 18. } else { 20. },
                                    if focused || in_plan { GOLD } else { INK },
                                )
                                .flex_shrink_0()
                                .whitespace_nowrap(),
                            ),
                    )
                    // Row 1b: Icon + Bold Item Name + 12-segment physical volume LED meter
                    .child(
                        row()
                            .gap(px(10.))
                            .items_center()
                            .child(self.item_visual(item.visual, 34.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(5.))
                                    .child(
                                        bold(item.name, 14.5)
                                            .whitespace_nowrap()
                                            .truncate(),
                                    )
                                    // Braun 12-segment physical volume meter
                                    .child(
                                        row()
                                            .gap(px(2.5))
                                            .items_center()
                                            .children((0..12).map(|seg| {
                                                let lit = seg < lit_leds;
                                                div()
                                                    .w(px(10.))
                                                    .h(px(4.5))
                                                    .rounded(px(1.5))
                                                    .bg(rgb(if lit {
                                                        if focused || in_plan {
                                                            GOLD
                                                        } else {
                                                            INK
                                                        }
                                                    } else {
                                                        0xeae8e1
                                                    }))
                                            }))
                                            .child(
                                                mono(
                                                    format!("{:.0}%", share_ratio * 100.),
                                                    9.5,
                                                    MUTED,
                                                )
                                                .pl(px(4.))
                                                .whitespace_nowrap(),
                                            ),
                                    ),
                            ),
                    )
                    // Row 2: Bespoke Mode-Specific Precision Instrument Readout
                    .child(match spec.mode {
                        BatchMode::InstallerMatch => {
                            // Braun Visual Version Caliper Track: 旧包 17.8 ━━▶ 本机已装 17.12
                            let mut parts = item.subtitle.split('→');
                            let left_ver = parts.next().unwrap_or(item.subtitle).trim();
                            let right_ver = parts.next().unwrap_or("已匹配本机").trim();
                            row()
                                .w_full()
                                .gap(px(6.))
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(8.))
                                .bg(rgb(0xf7f5f0))
                                .border_1()
                                .border_color(rgb(0xe8e5dd))
                                .items_center()
                                .child(
                                    mono(left_ver, 10.5, MUTED)
                                        .flex_shrink_0()
                                        .whitespace_nowrap(),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(12.))
                                        .h(px(1.5))
                                        .bg(rgb(GOLD).opacity(0.70)),
                                )
                                .child(icon(IconName::ArrowRight, 11., GOLD))
                                .child(
                                    row()
                                        .flex_shrink_0()
                                        .gap(px(4.))
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(5.))
                                        .bg(rgb(INK))
                                        .child(
                                            div()
                                                .size(px(5.5))
                                                .rounded_full()
                                                .bg(rgb(GREEN)),
                                        )
                                        .child(
                                            mono_bold(right_ver, 10., WHITE)
                                                .whitespace_nowrap(),
                                        ),
                                )
                        }
                        BatchMode::VerifiedResidue => row()
                            .w_full()
                            .gap(px(6.))
                            .items_center()
                            .flex_wrap()
                            .child(
                                row()
                                    .gap(px(4.))
                                    .px(px(7.))
                                    .py(px(2.5))
                                    .rounded(px(5.))
                                    .bg(rgb(INK))
                                    .child(div().size(px(5.5)).rounded_full().bg(rgb(GOLD)))
                                    .child(mono_bold("UNLINKED", 9.5, WHITE).whitespace_nowrap()),
                            )
                            .children(item.evidence_tags.iter().map(|tag| {
                                row()
                                    .gap(px(4.))
                                    .px(px(7.))
                                    .py(px(2.5))
                                    .rounded(px(5.))
                                    .bg(rgb(SOFT_GREEN))
                                    .child(icon(IconName::ShieldCheck, 11., GREEN))
                                    .child(semibold(*tag, 10.5, GREEN).whitespace_nowrap())
                            })),
                        _ => row()
                            .gap(px(6.))
                            .px(px(9.))
                            .py(px(4.))
                            .rounded(px(7.))
                            .bg(rgb(0xf6f4ef))
                            .border_1()
                            .border_color(rgb(0xebe8e0))
                            .child(div().size(px(5.5)).rounded_full().bg(rgb(GOLD)))
                            .child(
                                mono(item.subtitle, 10.5, 0x454440)
                                    .whitespace_nowrap()
                                    .truncate(),
                            ),
                    })
                    // Row 3: Honest 1-sentence reason
                    .child(
                        label(item.reason, 11.8, 0x454440)
                            .line_height(px(17.))
                            .flex_1(),
                    )
                    // Row 4: Hardware status + Tactile「保留此项」switch
                    .child(
                        row()
                            .pt(px(6.))
                            .justify_between()
                            .items_center()
                            .border_t_1()
                            .border_color(rgb(0xf0ede6))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(6.5))
                                            .rounded_full()
                                            .bg(rgb(if in_plan { GOLD } else { GREEN })),
                                    )
                                    .child(
                                        semibold(
                                            if in_plan {
                                                "已入待确认计划"
                                            } else {
                                                item.badge
                                            },
                                            11.,
                                            if in_plan { GOLD_TEXT } else { MUTED },
                                        )
                                        .whitespace_nowrap(),
                                    ),
                            )
                            .child(
                                row()
                                    .id(format!("keep-item-{slot}-{item_idx}"))
                                    .cursor_pointer()
                                    .gap(px(4.))
                                    .px(px(10.))
                                    .h(px(26.))
                                    .rounded(px(7.))
                                    .bg(rgb(0xf3f1eb))
                                    .border_1()
                                    .border_color(rgb(0xdcd9d1))
                                    .hover(|s| s.bg(rgb(SOFT_GREEN)).border_color(rgb(GREEN)))
                                    .child(icon(IconName::ShieldCheck, 12., INK))
                                    .child(semibold("保留此项", 11.2, INK).whitespace_nowrap())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.toggle_item_keep(item_idx);
                                        this.sync_plan_counter_anim();
                                        cx.stop_propagation();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    /// Compact architectural specimen chip inside the Recessed Safety Vault:
    /// - User-kept items (warm orange left rail, click「恢复建议」)
    /// - Safety exceptions (emerald green lock rail, strictly untouched)
    fn aside_retained_card(
        &self,
        slot: usize,
        item_idx: usize,
        item: &BatchItemSpec,
        is_user_kept: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rail_col = if is_user_kept { GOLD } else { GREEN };
        row()
            .id(format!("aside-card-{slot}-{item_idx}"))
            .w_full()
            .cursor_pointer()
            .overflow_hidden()
            .rounded(px(10.))
            .bg(rgb(WHITE).opacity(if focused { 0.98 } else { 0.88 }))
            .border_1()
            .border_color(rgb(if focused { rail_col } else { 0xe1ded6 }))
            .hover(|s| s.border_color(rgb(rail_col)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.state.focus_idx() != item_idx {
                    this.state.set_focus(item_idx);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.set_focus(item_idx);
                cx.notify();
            }))
            // Left vertical safety rail
            .child(div().w(px(3.5)).h_full().flex_shrink_0().bg(rgb(rail_col)))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .p(px(11.))
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(8.))
                            .items_center()
                            .child(self.item_visual(item.visual, 24.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        semibold(item.name, 12.2, INK)
                                            .whitespace_nowrap()
                                            .truncate(),
                                    )
                                    .child(
                                        mono(item.size_text, 10.5, MUTED).whitespace_nowrap(),
                                    ),
                            )
                            .when(is_user_kept, |r| {
                                r.child(
                                    row()
                                        .id(format!("restore-item-{slot}-{item_idx}"))
                                        .cursor_pointer()
                                        .gap(px(4.))
                                        .px(px(8.))
                                        .h(px(23.))
                                        .rounded(px(6.))
                                        .bg(rgb(GOLD_SOFT))
                                        .border_1()
                                        .border_color(rgb(GOLD_BORDER))
                                        .hover(|s| s.bg(rgb(GOLD_TINT)).border_color(rgb(GOLD)))
                                        .child(icon(IconName::RotateCcw, 11., GOLD_TEXT))
                                        .child(
                                            semibold("恢复建议", 10.5, GOLD_TEXT)
                                                .whitespace_nowrap(),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.toggle_item_keep(item_idx);
                                            this.sync_plan_counter_anim();
                                            cx.stop_propagation();
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(!is_user_kept, |r| {
                                r.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(4.))
                                        .bg(rgb(SOFT_GREEN))
                                        .child(
                                            mono_bold("LOCKED", 9.5, GREEN).whitespace_nowrap(),
                                        ),
                                )
                            }),
                    )
                    .child(label(item.reason, 11., MUTED).line_height(px(15.))),
            )
    }

    /// Layout 1: Proportional Volume Bento Deck + Recessed Anodized Safety Vault.
    fn render_recommended_batch_body(
        &self,
        slot: usize,
        spec: &BatchSpec,
        focus: usize,
        enter_t: f32,
        slide_dir: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let active_indices = self.state.active_suggested_indices(slot);
        let user_kept_indices = self.state.user_kept_indices(slot);
        let exc_indices = self.state.exception_indices(slot);
        let aside_total = user_kept_indices.len() + exc_indices.len();
        let total_active_mb: f32 = active_indices
            .iter()
            .map(|&i| spec.items[i].size_mb as f32)
            .sum::<f32>()
            .max(1.0);

        let weight_for = |item_idx: usize| -> f32 {
            // Physically map real disk volume to horizontal card weight while guaranteeing clean legibility!
            let mb = spec.items[item_idx].size_mb as f32;
            (0.96 + (mb / total_active_mb) * 1.65).clamp(1.12, 1.85)
        };

        let primary_content: Div = if active_indices.is_empty() {
            col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .rounded(px(14.))
                .bg(rgb(WHITE).opacity(0.90))
                .border_1()
                .border_color(rgb(0xdedbd4))
                .child(icon(IconName::ShieldCheck, 34., GREEN))
                .child(bold("本批建议项已全部退入保护舱", 16.))
                .child(label(
                    "右侧保护舱内随时可点「恢复建议」，或直接切换至下一批。",
                    12.5,
                    MUTED,
                ))
        } else if active_indices.len() == 4 {
            // Asymmetric Proportional Volume Instrument Deck (larger items physically command more space!)
            let row1 = &active_indices[0..2];
            let row2 = &active_indices[2..4];
            col()
                .flex_1()
                .gap(px(12.))
                .justify_center()
                .child(
                    row()
                        .w_full()
                        .items_stretch()
                        .gap(px(12.))
                        .children(row1.iter().enumerate().map(|(pos, &item_idx)| {
                            let st = ((enter_t - pos as f32 * 0.06) / 0.72).clamp(0., 1.);
                            let dy = (1. - ease_out_quint(st)) * 20.;
                            let share = (spec.items[item_idx].size_mb as f32 / total_active_mb)
                                .clamp(0.08, 1.0);
                            self.suggested_item_card(
                                slot,
                                item_idx,
                                spec,
                                &spec.items[item_idx],
                                weight_for(item_idx),
                                share,
                                focus == item_idx,
                                self.state.is_in_plan(slot, item_idx),
                                dy,
                                smoothstep(st),
                                cx,
                            )
                        })),
                )
                .child(
                    row()
                        .w_full()
                        .items_stretch()
                        .gap(px(12.))
                        .children(row2.iter().enumerate().map(|(pos, &item_idx)| {
                            let st =
                                ((enter_t - (pos + 2) as f32 * 0.06) / 0.72).clamp(0., 1.);
                            let dy = (1. - ease_out_quint(st)) * 20.;
                            let share = (spec.items[item_idx].size_mb as f32 / total_active_mb)
                                .clamp(0.08, 1.0);
                            self.suggested_item_card(
                                slot,
                                item_idx,
                                spec,
                                &spec.items[item_idx],
                                weight_for(item_idx),
                                share,
                                focus == item_idx,
                                self.state.is_in_plan(slot, item_idx),
                                dy,
                                smoothstep(st),
                                cx,
                            )
                        })),
                )
        } else {
            // 1..=3 items: proportional tactile showcase deck (focused card elevates cleanly!)
            col()
                .flex_1()
                .w_full()
                .justify_center()
                .child(
                    row()
                        .w_full()
                        .h(px(286.))
                        .items_stretch()
                        .gap(px(13.))
                        .children(active_indices.iter().enumerate().map(|(pos, &item_idx)| {
                            let st = ((enter_t - pos as f32 * 0.07) / 0.74).clamp(0., 1.);
                            let dy = (1. - ease_out_quint(st)) * 22.;
                            let share = (spec.items[item_idx].size_mb as f32 / total_active_mb)
                                .clamp(0.10, 1.0);
                            self.suggested_item_card(
                                slot,
                                item_idx,
                                spec,
                                &spec.items[item_idx],
                                weight_for(item_idx),
                                share,
                                focus == item_idx,
                                self.state.is_in_plan(slot, item_idx),
                                dy,
                                smoothstep(st),
                                cx,
                            )
                        })),
                )
        };

        let aside_st = ((enter_t - 0.14) / 0.76).clamp(0., 1.);
        let aside_alpha = smoothstep(aside_st);
        let aside_dx = (1. - ease_out_quint(aside_st)) * 24. * slide_dir;

        row()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .items_stretch()
            .gap(px(16.))
            // Left: Primary Proportional Instrument Stage
            .child(
                col()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .gap(px(8.))
                    .child(
                        row()
                            .justify_between()
                            .items_center()
                            .child(
                                row()
                                    .gap(px(7.))
                                    .items_center()
                                    .child(div().size(px(7.)).rounded_full().bg(rgb(GOLD)))
                                    .child(
                                        mono_bold(
                                            format!("ACTIVE DECK // {:02}", active_indices.len()),
                                            11.,
                                            INK,
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .child(semibold("AI 建议清理模块", 12.5, MUTED)),
                            )
                            .child(
                                label("卡片宽度按占用体积比例排布 · 单项可随时退入右侧保护舱", 11.2, MUTED)
                                    .whitespace_nowrap(),
                            ),
                    )
                    .child(primary_content),
            )
            // Right: Recessed Anodized Safety Vault (visually stepped back from the active deck!)
            .child(
                col()
                    .w(px(314.))
                    .flex_shrink_0()
                    .min_h(px(0.))
                    .pl(px(aside_dx.max(0.)))
                    .opacity(aside_alpha)
                    .rounded(px(14.))
                    .overflow_hidden()
                    .bg(rgb(0xefede7).opacity(0.95))
                    .border_1()
                    .border_color(rgb(0xdcd9d0))
                    // Anodized dark-charcoal Vault Header Chassis
                    .child(
                        row()
                            .w_full()
                            .h(px(38.))
                            .px(px(13.))
                            .justify_between()
                            .items_center()
                            .bg(rgb(INK))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .items_center()
                                    .child(div().size(px(7.)).rounded_full().bg(rgb(GREEN)))
                                    .child(
                                        mono_bold("SAFE VAULT", 11., WHITE).whitespace_nowrap(),
                                    )
                                    .child(label("保护舱", 11.5, 0xa8a69e).whitespace_nowrap()),
                            )
                            .child(
                                div()
                                    .px(px(7.))
                                    .py(px(1.5))
                                    .rounded(px(4.))
                                    .bg(rgb(0x282826))
                                    .child(
                                        mono_bold(format!("{:02} LOCKED", aside_total), 10., GREEN)
                                            .whitespace_nowrap(),
                                    ),
                            ),
                    )
                    .child(
                        col()
                            .id(format!("aside-scroll-{slot}"))
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .p(px(11.))
                            .gap(px(8.))
                            .when(!user_kept_indices.is_empty(), |c| {
                                c.child(
                                    mono_bold("USER KEPT // 手动保留", 10., GOLD_TEXT)
                                        .pl(px(2.)),
                                )
                                .children(user_kept_indices.iter().map(|&idx| {
                                    self.aside_retained_card(
                                        slot,
                                        idx,
                                        &spec.items[idx],
                                        true,
                                        focus == idx,
                                        cx,
                                    )
                                }))
                            })
                            .when(!exc_indices.is_empty(), |c| {
                                c.child(
                                    mono_bold("AUTO SHIELD // AI 自动保护", 10., GREEN)
                                        .pl(px(2.)),
                                )
                                .children(exc_indices.iter().map(|&idx| {
                                    self.aside_retained_card(
                                        slot,
                                        idx,
                                        &spec.items[idx],
                                        false,
                                        focus == idx,
                                        cx,
                                    )
                                }))
                            }),
                    )
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(px(6.))
                            .px(px(12.))
                            .py(px(8.))
                            .bg(rgb(0xe6e3db))
                            .border_t_1()
                            .border_color(rgb(0xd8d5cc))
                            .child(icon(IconName::ShieldCheck, 12., GREEN))
                            .child(
                                label("保护舱隔离项绝不随整批采纳", 10.8, 0x565550)
                                    .whitespace_nowrap()
                                    .truncate(),
                            ),
                    ),
            )
    }

    /// Layout 2: Duplicate File Group-by-Group Comparison (Protected original locked >= 1 copy).
    fn render_duplicate_compare_body(
        &self,
        slot: usize,
        spec: &BatchSpec,
        focus: usize,
        enter_t: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut group_ids: Vec<usize> = Vec::new();
        for item in spec.items {
            if let Some(g) = item.dup_group
                && !group_ids.contains(&g)
            {
                group_ids.push(g);
            }
        }

        col()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon(IconName::Copy, 14., GOLD))
                            .child(semibold(
                                "逐组比对 · 左侧原件已锁定保留，右侧副本须由你明确选择",
                                13.,
                                INK,
                            )),
                    )
                    .child(label(
                        "每组至少保留 1 份 · 绝不批量误收未选副本",
                        11.5,
                        GREEN,
                    )),
            )
            .child(
                col()
                    .id(format!("dup-groups-scroll-{slot}"))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .justify_center()
                    .gap(px(13.))
                    .children(group_ids.into_iter().enumerate().map(|(g_pos, gid)| {
                        let st = ((enter_t - g_pos as f32 * 0.08) / 0.72).clamp(0., 1.);
                        let dy = (1. - ease_out_quint(st)) * 18.;
                        let alpha = smoothstep(st);
                        let orig_idx = spec
                            .items
                            .iter()
                            .position(|it| {
                                it.dup_group == Some(gid) && it.role == ItemRole::DuplicateProtected
                            })
                            .unwrap_or(0);
                        let cand_idx = spec
                            .items
                            .iter()
                            .position(|it| {
                                it.dup_group == Some(gid)
                                    && it.role == ItemRole::DuplicateCandidate
                            })
                            .unwrap_or(1);
                        let orig = &spec.items[orig_idx];
                        let cand = &spec.items[cand_idx];
                        let cand_selected = self.state.is_explicit_selected(slot, cand_idx);
                        let cand_in_plan = self.state.is_in_plan(slot, cand_idx);

                        row()
                            .w_full()
                            .mt(px(dy.max(0.)))
                            .opacity(alpha)
                            .p(px(13.))
                            .gap(px(14.))
                            .rounded(px(16.))
                            .bg(rgb(WHITE).opacity(0.97))
                            .border_1()
                            .border_color(rgb(if cand_selected || cand_in_plan {
                                GOLD
                            } else {
                                LINE
                            }))
                            .shadow(card_shadow())
                            // Left: Locked Original (NOT selectable)
                            .child(
                                row()
                                    .id(format!("dup-orig-{slot}-{orig_idx}"))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .p(px(11.))
                                    .gap(px(10.))
                                    .rounded(px(12.))
                                    .bg(rgb(0xf4fbf8))
                                    .border_1()
                                    .border_color(rgb(if focus == orig_idx {
                                        GREEN
                                    } else {
                                        0xd4ede4
                                    }))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        if *hovered && this.state.focus_idx() != orig_idx {
                                            this.state.set_focus(orig_idx);
                                            cx.notify();
                                        }
                                    }))
                                    .child(self.item_visual(orig.visual, 32.))
                                    .child(
                                        col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(
                                                row()
                                                    .gap(px(6.))
                                                    .child(
                                                        semibold(orig.name, 13., INK)
                                                            .whitespace_nowrap()
                                                            .truncate(),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.))
                                                            .py(px(1.5))
                                                            .rounded_full()
                                                            .bg(rgb(SOFT_GREEN))
                                                            .child(
                                                                semibold(
                                                                    "原件 · 锁定保留",
                                                                    10.,
                                                                    GREEN,
                                                                )
                                                                .whitespace_nowrap(),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                label(
                                                    format!("{} · {}", orig.dir, orig.modified),
                                                    11.,
                                                    MUTED,
                                                )
                                                .whitespace_nowrap()
                                                .truncate(),
                                            ),
                                    )
                                    .child(
                                        semibold(orig.size_text, 13.5, GREEN)
                                            .whitespace_nowrap(),
                                    ),
                            )
                            // Center: Anodized SHA-256 Optical Match Bridge
                            .child(
                                col()
                                    .w(px(124.))
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(4.))
                                    .child(
                                        row()
                                            .w_full()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h(px(2.))
                                                    .bg(rgb(GREEN).opacity(0.65)),
                                            )
                                            .child(
                                                row()
                                                    .px(px(8.))
                                                    .py(px(3.5))
                                                    .gap(px(4.))
                                                    .rounded(px(6.))
                                                    .bg(rgb(INK))
                                                    .child(
                                                        div()
                                                            .size(px(5.5))
                                                            .rounded_full()
                                                            .bg(rgb(GOLD)),
                                                    )
                                                    .child(
                                                        mono_bold("SHA-256", 9.5, WHITE)
                                                            .whitespace_nowrap(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h(px(2.))
                                                    .bg(rgb(if cand_selected {
                                                        GOLD
                                                    } else {
                                                        0xc8c5bc
                                                    })),
                                            ),
                                    )
                                    .child(
                                        mono(format!("GRP·{:02} · 100%", g_pos + 1), 9.5, MUTED)
                                            .whitespace_nowrap(),
                                    ),
                            )
                            // Right: Selectable Duplicate Copy
                            .child(
                                row()
                                    .id(format!("dup-select-{slot}-{cand_idx}"))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .cursor_pointer()
                                    .p(px(11.))
                                    .gap(px(10.))
                                    .rounded(px(12.))
                                    .bg(rgb(if cand_selected { 0xfff4ee } else { 0xfaf9f7 }))
                                    .border_1()
                                    .border_color(rgb(if cand_selected {
                                        GOLD
                                    } else if focus == cand_idx {
                                        GOLD_BORDER
                                    } else {
                                        LINE
                                    }))
                                    .hover(|s| s.border_color(rgb(GOLD)))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        if *hovered && this.state.focus_idx() != cand_idx {
                                            this.state.set_focus(cand_idx);
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.toggle_explicit_select(cand_idx);
                                        this.sync_plan_counter_anim();
                                        cx.notify();
                                    }))
                                    .child(self.item_visual(cand.visual, 32.))
                                    .child(
                                        col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(
                                                semibold(cand.name, 13., INK)
                                                    .whitespace_nowrap()
                                                    .truncate(),
                                            )
                                            .child(
                                                label(
                                                    format!("{} · {}", cand.dir, cand.modified),
                                                    11.,
                                                    MUTED,
                                                )
                                                .whitespace_nowrap()
                                                .truncate(),
                                            ),
                                    )
                                    .child(
                                        row()
                                            .gap(px(5.))
                                            .px(px(11.))
                                            .h(px(30.))
                                            .rounded_full()
                                            .bg(rgb(if cand_selected { GOLD } else { WHITE }))
                                            .border_1()
                                            .border_color(rgb(if cand_selected {
                                                GOLD
                                            } else {
                                                GOLD_BORDER
                                            }))
                                            .when(cand_selected, |r| {
                                                r.child(icon(IconName::Check, 13., WHITE))
                                            })
                                            .child(
                                                semibold(
                                                    if cand_in_plan {
                                                        "已在计划"
                                                    } else if cand_selected {
                                                        "已选此副本"
                                                    } else {
                                                        "选择此副本"
                                                    },
                                                    11.5,
                                                    if cand_selected { WHITE } else { GOLD_TEXT },
                                                )
                                                .whitespace_nowrap(),
                                            ),
                                    ),
                            )
                    })),
            )
    }

    /// Layout 3: AI Large Folder Summary — Real folder names + generic folder icons +
    /// content composition bar + path/size/basis; defaults to untouched, user decides!
    fn render_large_folders_body(
        &self,
        slot: usize,
        spec: &BatchSpec,
        focus: usize,
        enter_t: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let render_card = |item_idx: usize, pos: usize, cx: &mut Context<Self>| -> Stateful<Div> {
            let item = &spec.items[item_idx];
            let selected = self.state.is_explicit_selected(slot, item_idx);
            let in_plan = self.state.is_in_plan(slot, item_idx);
            let st = ((enter_t - pos as f32 * 0.06) / 0.72).clamp(0., 1.);
            let dy = (1. - ease_out_quint(st)) * 18.;

            col()
                .id(format!("folder-card-{slot}-{item_idx}"))
                .flex_1()
                .min_w(px(0.))
                .cursor_pointer()
                .mt(px(dy.max(0.)))
                .opacity(smoothstep(st))
                .rounded(px(14.))
                .overflow_hidden()
                .bg(rgb(if selected { 0xfff8f4 } else { WHITE }).opacity(0.98))
                .border_1()
                .border_color(rgb(if selected {
                    GOLD
                } else if focus == item_idx {
                    INK
                } else {
                    0xdedbd4
                }))
                .shadow(if focus == item_idx || selected {
                    hero_card_shadow()
                } else {
                    instrument_shadow()
                })
                .hover(|s| s.border_color(rgb(GOLD)))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered && this.state.focus_idx() != item_idx {
                        this.state.set_focus(item_idx);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.set_focus(item_idx);
                    cx.notify();
                }))
                // Top X-ray hardware accent strip
                .child(
                    div()
                        .w_full()
                        .h(px(if selected { 3.5 } else { 2.5 }))
                        .bg(rgb(if selected { GOLD } else { 0xd0cdc6 })),
                )
                .child(
                    col()
                        .flex_1()
                        .p(px(14.))
                        .gap(px(8.))
                        // Top row: Telemetry code + Generic folder icon + Real folder name + Oversized Mono Size
                        .child(
                            row()
                                .gap(px(10.))
                                .items_center()
                                .child(self.folder_glyph(34., selected))
                                .child(
                                    col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.))
                                        .child(
                                            row()
                                                .gap(px(6.))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .px(px(5.5))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgb(if selected {
                                                            GOLD
                                                        } else {
                                                            0xf0eee8
                                                        }))
                                                        .child(
                                                            mono_bold(
                                                                format!("XRAY·{:02}", item_idx + 1),
                                                                9.5,
                                                                if selected { WHITE } else { MUTED },
                                                            )
                                                            .whitespace_nowrap(),
                                                        ),
                                                )
                                                .child(
                                                    bold(item.name, 14.5)
                                                        .whitespace_nowrap()
                                                        .truncate(),
                                                ),
                                        )
                                        .child(
                                            mono(item.dir, 10.2, MUTED)
                                                .whitespace_nowrap()
                                                .truncate(),
                                        ),
                                )
                                .child(
                                    col()
                                        .items_end()
                                        .child(
                                            mono_bold(
                                                item.size_text,
                                                19.5,
                                                if selected { GOLD } else { INK },
                                            )
                                            .whitespace_nowrap(),
                                        )
                                        .child(
                                            mono(item.modified, 10., MUTED).whitespace_nowrap(),
                                        ),
                                ),
                        )
                        // Precision X-Ray Content Composition segmented bar + Mono legend
                        .child(
                            col()
                                .gap(px(5.))
                                .p(px(8.))
                                .rounded(px(8.))
                                .bg(rgb(0xf7f5f0))
                                .border_1()
                                .border_color(rgb(0xebe8e0))
                                .child(
                                    row()
                                        .w_full()
                                        .h(px(9.))
                                        .rounded(px(3.))
                                        .overflow_hidden()
                                        .bg(rgb(0xe8e5dd))
                                        .gap(px(2.))
                                        .children(item.composition.iter().map(|slice| {
                                            div()
                                                .h_full()
                                                .w(relative(slice.percent as f32 / 100.0))
                                                .bg(rgb(slice.color))
                                        })),
                                )
                                .child(
                                    row().gap(px(10.)).flex_wrap().children(
                                        item.composition.iter().map(|slice| {
                                            row()
                                                .gap(px(4.))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .size(px(7.))
                                                        .rounded(px(2.))
                                                        .bg(rgb(slice.color)),
                                                )
                                                .child(
                                                    mono(
                                                        format!("{} {}%", slice.label, slice.percent),
                                                        10.2,
                                                        0x454440,
                                                    )
                                                    .whitespace_nowrap(),
                                                )
                                        }),
                                    ),
                                ),
                        )
                        // AI analysis basis
                        .child(
                            label(item.reason, 11.6, 0x454440)
                                .line_height(px(16.5))
                                .flex_1(),
                        )
                        // Bottom explicit decision bar (defaults to untouched!)
                        .child(
                            row()
                                .pt(px(5.))
                                .justify_between()
                                .items_center()
                                .border_t_1()
                                .border_color(rgb(0xf0ede6))
                                .child(
                                    semibold(
                                        if in_plan {
                                            "已纳入待确认计划"
                                        } else if selected {
                                            "已选中 · 点下方按钮加入计划"
                                        } else {
                                            item.badge
                                        },
                                        11.,
                                        if selected || in_plan {
                                            GOLD_TEXT
                                        } else {
                                            MUTED
                                        },
                                    )
                                    .whitespace_nowrap(),
                                )
                                .child(
                                    row()
                                        .id(format!("folder-select-{slot}-{item_idx}"))
                                        .cursor_pointer()
                                        .gap(px(5.))
                                        .px(px(11.))
                                        .h(px(27.))
                                        .rounded(px(7.))
                                        .bg(rgb(if selected { GOLD } else { 0xf3f1eb }))
                                        .border_1()
                                        .border_color(rgb(if selected { GOLD } else { 0xdcd9d1 }))
                                        .hover(|s| s.border_color(rgb(GOLD)))
                                        .when(selected, |r| {
                                            r.child(icon(IconName::Check, 12., WHITE))
                                        })
                                        .child(
                                            semibold(
                                                if selected {
                                                    "改回不动"
                                                } else {
                                                    "选入待确认"
                                                },
                                                11.2,
                                                if selected { WHITE } else { INK },
                                            )
                                            .whitespace_nowrap(),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.toggle_explicit_select(item_idx);
                                            this.sync_plan_counter_anim();
                                            cx.stop_propagation();
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
        };

        col()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon(IconName::Folder, 14., INK))
                            .child(semibold(
                                "大文件夹构成摘要 · 全部使用真实名称与通用图标，默认不动",
                                13.,
                                INK,
                            )),
                    )
                    .child(label(
                        "仅当你手动点「选入待确认」并确认后才会加入计划",
                        11.5,
                        MUTED,
                    )),
            )
            .child(
                col()
                    .flex_1()
                    .gap(px(12.))
                    .child(
                        row()
                            .flex_1()
                            .w_full()
                            .items_stretch()
                            .gap(px(12.))
                            .child(render_card(0, 0, cx))
                            .child(render_card(1, 1, cx)),
                    )
                    .child(
                        row()
                            .flex_1()
                            .w_full()
                            .items_stretch()
                            .gap(px(12.))
                            .child(render_card(2, 2, cx))
                            .child(render_card(3, 3, cx)),
                    ),
            )
    }

    /// Anodized Precision Telemetry Inspector Strip (fixed 50px height so controls never jump).
    fn focused_item_detail_bar(
        &self,
        slot: usize,
        item_idx: usize,
        item: &BatchItemSpec,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_user_kept = self.state.is_user_kept(slot, item_idx);
        let is_explicit_sel = self.state.is_explicit_selected(slot, item_idx);

        row()
            .w_full()
            .h(px(50.))
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(px(11.))
            .bg(rgb(WHITE).opacity(0.96))
            .border_1()
            .border_color(rgb(0xdcd9d0))
            .child(div().w(px(4.)).h_full().flex_shrink_0().bg(rgb(INK)))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .px(px(14.))
                    .gap(px(11.))
                    .items_center()
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(rgb(0xf0eee8))
                            .child(mono_bold("INSPECT", 9.5, INK).whitespace_nowrap()),
                    )
                    .child(self.item_visual(item.visual, 22.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .items_center()
                                    .child(
                                        semibold(item.name, 12.2, INK)
                                            .whitespace_nowrap()
                                            .truncate(),
                                    )
                                    .child(
                                        mono(item.dir, 10.5, MUTED)
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_nowrap()
                                            .truncate(),
                                    ),
                            )
                            .child(
                                label(
                                    format!("{} · 修改于 {}", item.evidence_detail, item.modified),
                                    11.,
                                    0x52514c,
                                )
                                .whitespace_nowrap()
                                .truncate(),
                            ),
                    ),
            )
            .child(
                div().pr(px(12.)).child(match item.role {
                    ItemRole::Recommended => row()
                        .id(format!("detail-toggle-keep-{slot}-{item_idx}"))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .gap(px(5.))
                        .px(px(11.))
                        .h(px(28.))
                        .rounded(px(7.))
                        .bg(rgb(if is_user_kept { GOLD_SOFT } else { 0xf3f1eb }))
                        .border_1()
                        .border_color(rgb(if is_user_kept { GOLD_BORDER } else { 0xdcd9d1 }))
                        .hover(|s| s.border_color(rgb(GOLD)))
                        .child(icon(
                            if is_user_kept {
                                IconName::RotateCcw
                            } else {
                                IconName::ShieldCheck
                            },
                            12.5,
                            if is_user_kept { GOLD_TEXT } else { INK },
                        ))
                        .child(
                            semibold(
                                if is_user_kept {
                                    "恢复建议"
                                } else {
                                    "保留此项"
                                },
                                11.5,
                                if is_user_kept { GOLD_TEXT } else { INK },
                            )
                            .whitespace_nowrap(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.toggle_item_keep(item_idx);
                            this.sync_plan_counter_anim();
                            cx.notify();
                        })),
                    ItemRole::DuplicateCandidate | ItemRole::ManualFolder => row()
                        .id(format!("detail-toggle-exp-{slot}-{item_idx}"))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .gap(px(5.))
                        .px(px(11.))
                        .h(px(28.))
                        .rounded(px(7.))
                        .bg(rgb(if is_explicit_sel { GOLD } else { 0xf3f1eb }))
                        .border_1()
                        .border_color(rgb(if is_explicit_sel { GOLD } else { 0xdcd9d1 }))
                        .child(
                            semibold(
                                if is_explicit_sel {
                                    "取消选入"
                                } else {
                                    "选入计划"
                                },
                                11.5,
                                if is_explicit_sel { WHITE } else { INK },
                            )
                            .whitespace_nowrap(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.toggle_explicit_select(item_idx);
                            this.sync_plan_counter_anim();
                            cx.notify();
                        })),
                    ItemRole::SafetyException | ItemRole::DuplicateProtected => row()
                        .id(format!("detail-locked-{slot}-{item_idx}"))
                        .flex_shrink_0()
                        .gap(px(5.))
                        .px(px(10.))
                        .h(px(26.))
                        .rounded(px(6.))
                        .bg(rgb(SOFT_GREEN))
                        .child(icon(IconName::ShieldCheck, 12.5, GREEN))
                        .child(
                            semibold("安全保留 · 不可随批采纳", 11., GREEN).whitespace_nowrap(),
                        ),
                }),
            )
    }

    /// Teenage-Engineering 5-Step Hardware Sequencer Navigation Rail.
    fn bottom_batch_nav(&self, cx: &mut Context<Self>) -> Div {
        let cur_slot = self.state.current_slot;
        row()
            .w_full()
            .h(px(50.))
            .flex_shrink_0()
            .p(px(6.))
            .gap(px(6.))
            .rounded(px(12.))
            .bg(rgb(0xefede7).opacity(0.96))
            .border_1()
            .border_color(rgb(0xdcd9d0))
            .children((0..self.state.batch_count()).map(|slot| {
                let spec = self.state.batch_at(slot);
                let active = slot == cur_slot;
                let decision = self.state.batch_decision[slot];
                let (_, planned_mb) = self.state.plan_in_slot(slot);
                let (_, actionable_mb) = self.state.actionable_in_slot(slot);

                let status_text = match decision {
                    BatchDecision::Adopted => {
                        format!("+{}", DemoState::format_mb(planned_mb))
                    }
                    BatchDecision::Executed => "DONE".into(),
                    BatchDecision::Kept => "KEPT".into(),
                    BatchDecision::Deferred => "LATER".into(),
                    BatchDecision::Pending => {
                        if spec.requires_explicit_selection() {
                            if spec.mode == BatchMode::DuplicateCompare {
                                "COMPARE".into()
                            } else {
                                "MANUAL".into()
                            }
                        } else {
                            DemoState::format_mb(actionable_mb)
                        }
                    }
                };

                let key_bg = if active {
                    CHARCOAL_PILL
                } else if decision == BatchDecision::Adopted {
                    0xfff4ee
                } else if matches!(decision, BatchDecision::Kept | BatchDecision::Executed) {
                    SOFT_GREEN
                } else {
                    WHITE
                };

                let led_col = if active {
                    GOLD
                } else if decision == BatchDecision::Adopted {
                    GOLD
                } else if matches!(decision, BatchDecision::Kept | BatchDecision::Executed) {
                    GREEN
                } else {
                    0xdad7cf
                };

                col()
                    .id(format!("nav-batch-{slot}"))
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .cursor_pointer()
                    .overflow_hidden()
                    .rounded(px(8.))
                    .bg(rgb(key_bg))
                    .border_1()
                    .border_color(rgb(if active {
                        INK
                    } else if decision == BatchDecision::Adopted {
                        GOLD_BORDER
                    } else {
                        0xe0ddd4
                    }))
                    .hover(|s| {
                        if active {
                            s
                        } else {
                            s.border_color(rgb(GOLD))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let from = this.state.current_slot;
                        if let Some(anim) = &mut this.adopt_anim {
                            anim.auto_advance = false;
                        }
                        this.state.select_slot(slot);
                        this.record_batch_switch(from, slot);
                        cx.notify();
                    }))
                    // Top LED step indicator bar (glowing #FF4D00 on active step!)
                    .child(div().w_full().h(px(2.5)).bg(rgb(led_col)))
                    .child(
                        row()
                            .flex_1()
                            .px(px(10.))
                            .gap(px(7.))
                            .items_center()
                            .child(
                                mono_bold(
                                    format!("{:02}", slot + 1),
                                    11.,
                                    if active {
                                        GOLD_BRIGHT
                                    } else if decision == BatchDecision::Adopted {
                                        GOLD_TEXT
                                    } else if matches!(
                                        decision,
                                        BatchDecision::Kept | BatchDecision::Executed
                                    ) {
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
                                    12.2,
                                    if active { WHITE } else { INK },
                                )
                                .whitespace_nowrap()
                                .truncate(),
                            )
                            .child(div().flex_1())
                            .child(
                                mono_bold(
                                    status_text,
                                    10.5,
                                    if active {
                                        GOLD_BRIGHT
                                    } else if decision == BatchDecision::Adopted {
                                        GOLD_TEXT
                                    } else if matches!(
                                        decision,
                                        BatchDecision::Kept | BatchDecision::Executed
                                    ) {
                                        GREEN
                                    } else {
                                        MUTED
                                    },
                                )
                                .whitespace_nowrap(),
                            ),
                    )
            }))
    }

    fn ai_batches_workspace(
        &self,
        _w: f32,
        _h: f32,
        morph_t: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Div {
        let slot = self.state.current_slot;
        let spec = self.state.batch();
        let focus = self.state.focus_idx();
        let focus_item = &spec.items[focus];
        let decision = self.state.batch_decision[slot];
        let (act_count, act_mb) = self.state.actionable_in_slot(slot);
        let (slot_plan_count, slot_plan_mb) = self.state.plan_in_slot(slot);
        let (total_plan_count, _) = self.state.plan_totals();
        let shown_plan_mb = self.displayed_plan_mb();
        let exc_count = self.state.exception_indices(slot).len();
        let kept_count = self.state.user_kept_indices(slot).len();

        let is_morphing = morph_t.is_some();
        let enter_raw = morph_t
            .map(|mt| ((mt - 0.22) / 0.78).clamp(0., 1.))
            .unwrap_or(1.0);
        let switch_anim = if is_morphing {
            None
        } else {
            self.batch_switch_progress()
        };
        let (content_enter_t, slide_dir) = if let Some((a, t)) = switch_anim {
            (t, a.dir)
        } else {
            (enter_raw, 1.0)
        };

        let adopt_flight = self.adopt_anim.map(|a| {
            (
                (a.started_at.elapsed().as_secs_f32() / ADOPT_FLIGHT_SECS).clamp(0., 1.),
                a.card_count,
            )
        });
        let chrome_alpha = smoothstep(enter_raw);
        let (badge_bg, badge_fg) = Self::risk_badge_colors(spec.risk_tier, spec.confidence);

        let batch_summary_right = match spec.mode {
            BatchMode::DuplicateCompare => "每组锁定 1 份原件".into(),
            BatchMode::LargeFolderSummary => {
                format!("默认不动 {} 项", spec.items.len().saturating_sub(act_count))
            }
            _ => format!("不动 {} 项", exc_count + kept_count),
        };

        // Primary CTA text & enabled state
        let is_already_adopted = decision == BatchDecision::Adopted && slot_plan_count > 0;
        let can_adopt = act_count > 0;
        let primary_label = if is_already_adopted {
            format!(
                "已加入计划 · {}",
                DemoState::format_mb(slot_plan_mb)
            )
        } else if spec.requires_explicit_selection() {
            if can_adopt {
                format!("加入待确认计划 · {}", DemoState::format_mb(act_mb))
            } else if spec.mode == BatchMode::DuplicateCompare {
                "请先逐组选择副本".into()
            } else {
                "请先手动选择文件夹".into()
            }
        } else if can_adopt {
            format!("采纳建议 · {}", DemoState::format_mb(act_mb))
        } else {
            "本批已全部保留".into()
        };

        let scan_beam = if content_enter_t < 0.99 {
            Some(content_enter_t)
        } else {
            None
        };
        let slot_total_mb: f32 = spec
            .items
            .iter()
            .map(|it| it.size_mb as f32)
            .sum::<f32>()
            .max(1.0);
        let reclaim_led_count = ((act_mb as f32 / slot_total_mb) * 14.0).round() as usize;

        div()
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            // Precision architectural horizon, vernier ruler, optical X-ray scan beam & adopt flight
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        canvas_art::paint_ai_stage_overlay(
                            window,
                            bounds,
                            scan_beam,
                            adopt_flight.map(|(t, _)| t),
                            adopt_flight.map(|(_, c)| c).unwrap_or(0),
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            // Main non-overlapping flex stage
            .child(
                col()
                    .relative()
                    .size_full()
                    .px(px(28.))
                    .pt(px(14.))
                    .pb(px(14.))
                    .gap(px(11.))
                    .opacity(chrome_alpha)
                    // ROW A: Braun Precision Instrument Telemetry Header
                    .child(
                        row()
                            .w_full()
                            .flex_shrink_0()
                            .justify_between()
                            .items_center()
                            .gap(px(16.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(5.))
                                    .child(
                                        row()
                                            .gap(px(9.))
                                            .items_center()
                                            .child(
                                                row()
                                                    .gap(px(5.))
                                                    .px(px(8.))
                                                    .py(px(3.))
                                                    .rounded(px(6.))
                                                    .bg(rgb(INK))
                                                    .child(
                                                        div()
                                                            .size(px(6.))
                                                            .rounded_full()
                                                            .bg(rgb(GOLD)),
                                                    )
                                                    .child(
                                                        mono_bold(
                                                            format!(
                                                                "{:02} / {:02}",
                                                                slot + 1,
                                                                self.state.batch_count()
                                                            ),
                                                            10.5,
                                                            WHITE,
                                                        )
                                                        .whitespace_nowrap(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.))
                                                    .py(px(2.5))
                                                    .rounded(px(5.))
                                                    .bg(rgb(badge_bg))
                                                    .child(
                                                        semibold(
                                                            match spec.mode {
                                                                BatchMode::CacheByApp => {
                                                                    "低风险 · 可再生 · 较高把握"
                                                                }
                                                                BatchMode::VerifiedResidue => {
                                                                    "双证据核实 · 较高把握"
                                                                }
                                                                BatchMode::InstallerMatch => {
                                                                    "版本比对 · 建议核实"
                                                                }
                                                                BatchMode::DuplicateCompare => {
                                                                    "逐组比对 · 手动选择"
                                                                }
                                                                BatchMode::LargeFolderSummary => {
                                                                    "人工判断 · 默认不动"
                                                                }
                                                            },
                                                            11.,
                                                            badge_fg,
                                                        )
                                                        .whitespace_nowrap(),
                                                    ),
                                            )
                                            .child(
                                                bold(spec.headline, 18.5)
                                                    .whitespace_nowrap()
                                                    .truncate(),
                                            ),
                                    )
                                    .child(
                                        row()
                                            .gap(px(8.))
                                            .items_center()
                                            .child(
                                                div()
                                                    .w(px(2.5))
                                                    .h(px(14.))
                                                    .rounded(px(1.))
                                                    .bg(rgb(GOLD)),
                                            )
                                            .child(
                                                label(spec.basis, 12., MUTED)
                                                    .flex_1()
                                                    .min_w_0()
                                                    .whitespace_nowrap()
                                                    .truncate(),
                                            ),
                                    ),
                            )
                            // Right: Oversized Hero Mono Telemetry Gauge + 14-Segment Physical LED Bar
                            .child(
                                row()
                                    .flex_shrink_0()
                                    .px(px(14.))
                                    .py(px(7.))
                                    .gap(px(14.))
                                    .items_center()
                                    .rounded(px(11.))
                                    .bg(rgb(WHITE).opacity(0.96))
                                    .border_1()
                                    .border_color(rgb(0xdcd9d0))
                                    .shadow(instrument_shadow())
                                    .child(
                                        col()
                                            .gap(px(3.))
                                            .child(
                                                row()
                                                    .gap(px(8.))
                                                    .items_baseline()
                                                    .child(
                                                        mono_bold(
                                                            if act_mb > 0 {
                                                                DemoState::format_mb(act_mb)
                                                            } else {
                                                                "0 B".into()
                                                            },
                                                            21.,
                                                            if act_count > 0 { GOLD } else { MUTED },
                                                        )
                                                        .whitespace_nowrap(),
                                                    )
                                                    .child(
                                                        mono(
                                                            format!("{act_count} ITEMS"),
                                                            10.,
                                                            MUTED,
                                                        )
                                                        .whitespace_nowrap(),
                                                    ),
                                            )
                                            // 14-segment Braun physical capacity LED bar
                                            .child(
                                                row().gap(px(2.5)).children((0..14).map(|seg| {
                                                    div()
                                                        .w(px(7.5))
                                                        .h(px(4.))
                                                        .rounded(px(1.))
                                                        .bg(rgb(if seg < reclaim_led_count {
                                                            GOLD
                                                        } else {
                                                            0xeae8e1
                                                        }))
                                                })),
                                            ),
                                    )
                                    .child(div().w(px(1.)).h(px(30.)).bg(rgb(LINE)))
                                    .child(
                                        col()
                                            .gap(px(2.))
                                            .child(
                                                mono_bold("PROTECTED", 9.5, GREEN)
                                                    .whitespace_nowrap(),
                                            )
                                            .child(
                                                semibold(batch_summary_right, 11.5, INK)
                                                    .whitespace_nowrap(),
                                            ),
                                    ),
                            ),
                    )
                    // ROW B: Tailored Content Stage (flex_1)
                    .child(match spec.mode {
                        BatchMode::CacheByApp
                        | BatchMode::VerifiedResidue
                        | BatchMode::InstallerMatch => self.render_recommended_batch_body(
                            slot,
                            spec,
                            focus,
                            content_enter_t,
                            slide_dir,
                            cx,
                        ),
                        BatchMode::DuplicateCompare => self.render_duplicate_compare_body(
                            slot,
                            spec,
                            focus,
                            content_enter_t,
                            cx,
                        ),
                        BatchMode::LargeFolderSummary => self.render_large_folders_body(
                            slot,
                            spec,
                            focus,
                            content_enter_t,
                            cx,
                        ),
                    })
                    // ROW C: Inline Focused-Item Detail Strip (fixed 52px height)
                    .child(self.focused_item_detail_bar(slot, focus, focus_item, cx))
                    // ROW D: Rock-Solid Fixed Action Bar (center 3 primary buttons NEVER shift!)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(48.))
                            .flex_shrink_0()
                            .child(
                                row()
                                    .size_full()
                                    .justify_center()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(
                                        row()
                                            .id("btn-keep-batch")
                                            .cursor_pointer()
                                            .gap(px(6.))
                                            .px(px(18.))
                                            .h(px(42.))
                                            .rounded_full()
                                            .bg(rgb(WHITE).opacity(0.96))
                                            .border_1()
                                            .border_color(rgb(if decision == BatchDecision::Kept {
                                                GREEN
                                            } else {
                                                LINE
                                            }))
                                            .shadow(pill_shadow())
                                            .hover(|s| s.border_color(rgb(GREEN)))
                                            .child(icon(
                                                IconName::ShieldCheck,
                                                15.,
                                                if decision == BatchDecision::Kept {
                                                    GREEN
                                                } else {
                                                    INK
                                                },
                                            ))
                                            .child(
                                                semibold(
                                                    if decision == BatchDecision::Kept {
                                                        "已保留本批"
                                                    } else {
                                                        "保留本批"
                                                    },
                                                    13.5,
                                                    if decision == BatchDecision::Kept {
                                                        GREEN
                                                    } else {
                                                        INK
                                                    },
                                                )
                                                .whitespace_nowrap(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let from = this.state.current_slot;
                                                if let Some(anim) = &mut this.adopt_anim {
                                                    anim.auto_advance = false;
                                                }
                                                let next = this.state.keep_current_batch();
                                                this.sync_plan_counter_anim();
                                                if let Some(to) = next {
                                                    this.record_batch_switch(from, to);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    // Primary CTA: Tactile Teenage-Engineering Hardware Keycap (never deletes immediately)
                                    .child(
                                        row()
                                            .id("btn-adopt-batch")
                                            .when(can_adopt && !is_already_adopted, |d| {
                                                d.cursor_pointer()
                                            })
                                            .gap(px(8.))
                                            .px(px(26.))
                                            .h(px(44.))
                                            .rounded(px(11.))
                                            .bg(rgb(if is_already_adopted {
                                                SOFT_GREEN
                                            } else if can_adopt {
                                                GOLD
                                            } else {
                                                0xebe9e3
                                            }))
                                            .border_1()
                                            .border_color(rgb(if is_already_adopted {
                                                GREEN
                                            } else if can_adopt {
                                                0xff6b2b
                                            } else {
                                                0xdcd9d0
                                            }))
                                            .when(can_adopt && !is_already_adopted, |d| {
                                                d.shadow(keycap_shadow())
                                                    .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                            })
                                            .child(icon(
                                                if is_already_adopted {
                                                    IconName::CircleCheckBig
                                                } else if can_adopt {
                                                    IconName::Check
                                                } else {
                                                    IconName::Info
                                                },
                                                16.,
                                                if is_already_adopted {
                                                    GREEN
                                                } else if can_adopt {
                                                    WHITE
                                                } else {
                                                    MUTED
                                                },
                                            ))
                                            .child(
                                                semibold(
                                                    primary_label,
                                                    14.5,
                                                    if is_already_adopted {
                                                        GREEN
                                                    } else if can_adopt {
                                                        WHITE
                                                    } else {
                                                        MUTED
                                                    },
                                                )
                                                .font_weight(FontWeight::BOLD)
                                                .whitespace_nowrap(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let from = this.state.current_slot;
                                                if let Some((count, _mb)) =
                                                    this.state.adopt_current_batch()
                                                {
                                                    this.sync_plan_counter_anim();
                                                    this.adopt_anim = Some(AdoptAnim {
                                                        started_at: Clock::now(),
                                                        card_count: count,
                                                        from_slot: from,
                                                        auto_advance: true,
                                                        advanced: false,
                                                    });
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        row()
                                            .id("btn-defer-batch")
                                            .cursor_pointer()
                                            .gap(px(6.))
                                            .px(px(18.))
                                            .h(px(42.))
                                            .rounded_full()
                                            .bg(rgb(WHITE).opacity(0.95))
                                            .border_1()
                                            .border_color(rgb(LINE))
                                            .shadow(pill_shadow())
                                            .hover(|s| s.border_color(rgb(GOLD)))
                                            .child(
                                                semibold("稍后再看", 13.5, INK)
                                                    .whitespace_nowrap(),
                                            )
                                            .child(icon(IconName::ArrowRight, 14., MUTED))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let from = this.state.current_slot;
                                                if let Some(anim) = &mut this.adopt_anim {
                                                    anim.auto_advance = false;
                                                }
                                                if let Some(to) = this.state.defer_current_batch()
                                                {
                                                    this.record_batch_switch(from, to);
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                            // Left-anchored undo pill when current batch is already Adopted (never shifts center buttons!)
                            .when(is_already_adopted, |bar| {
                                bar.child(
                                    row()
                                        .id("btn-undo-batch")
                                        .absolute()
                                        .left_0()
                                        .top(px(3.))
                                        .cursor_pointer()
                                        .gap(px(5.))
                                        .px(px(14.))
                                        .h(px(42.))
                                        .rounded_full()
                                        .bg(rgb(WHITE))
                                        .border_1()
                                        .border_color(rgb(GOLD_BORDER))
                                        .hover(|s| s.bg(rgb(GOLD_SOFT)))
                                        .child(icon(IconName::Undo2, 14., GOLD_TEXT))
                                        .child(
                                            semibold("撤销本批计划", 12.5, GOLD_TEXT)
                                                .whitespace_nowrap(),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.undo_batch_decision(slot);
                                            this.sync_plan_counter_anim();
                                            cx.notify();
                                        })),
                                )
                            })
                            // Right-anchored Plan Review pill when plan_count > 0 (never shifts center buttons!)
                            .when(total_plan_count > 0, |bar| {
                                bar.child(
                                    row()
                                        .id("btn-open-plan")
                                        .absolute()
                                        .right_0()
                                        .top(px(3.))
                                        .cursor_pointer()
                                        .gap(px(6.))
                                        .px(px(16.))
                                        .h(px(42.))
                                        .rounded_full()
                                        .bg(rgb(CHARCOAL_PILL))
                                        .shadow(pill_shadow())
                                        .hover(|s| s.bg(rgb(0x2d2c2a)))
                                        .child(icon(IconName::FileCheck, 14., GOLD_BRIGHT))
                                        .child(
                                            semibold(
                                                format!(
                                                    "待确认计划 ({total_plan_count} 项 · {})",
                                                    DemoState::format_mb(shown_plan_mb)
                                                ),
                                                12.5,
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
                    // ROW E: Compact Persistent Bottom Batch Navigation (1..5)
                    .child(self.bottom_batch_nav(cx)),
            )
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
        if let Some(anim) = self.batch_switch {
            if anim.started_at.elapsed().as_secs_f32() >= BATCH_SWITCH_SECS {
                self.batch_switch = None;
            } else {
                window.request_animation_frame();
            }
        }
        if let Some(mut anim) = self.adopt_anim {
            let elapsed = anim.started_at.elapsed().as_secs_f32();
            if !anim.advanced && anim.auto_advance && elapsed >= ADOPT_ADVANCE_AT {
                anim.advanced = true;
                if let Some(next) = self.state.advance_to_next_undecided(anim.from_slot) {
                    self.record_batch_switch(anim.from_slot, next);
                }
            }
            if elapsed >= ADOPT_FLIGHT_SECS {
                self.adopt_anim = None;
            } else {
                self.adopt_anim = Some(anim);
                window.request_animation_frame();
            }
        }
        if self.plan_mb_changed_at.elapsed().as_secs_f32() < 0.68 {
            window.request_animation_frame();
        }
        if self.mft_intro() < 1. || self.tab_intro() < 1. {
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
                                .when(morph_t > 0.22, |stack| {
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
