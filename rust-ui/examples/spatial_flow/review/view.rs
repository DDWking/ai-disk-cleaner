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
    agent::{ABSORB_ANIM_SECS, AiBehavior, AiMood, FloatingAi, THINK_ANIM_SECS},
    canvas_art::{self, AiDialGeometry, DepartingSector, DialSectorDraw, HoverIntent, RingGeometry},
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
const REWIND_SLICE_SECS: f32 = 0.34;
const RECHARGE_SECS: f32 = 0.58;
const EMPTY_HOLD_SECS: f32 = 0.62;
const DIAL_ROT_SECS: f32 = 0.44;
const RADAR_SLICE_SECS: f32 = 0.50;
const CLEARED_PULSE_SECS: f32 = 0.58;
const MASTER_DONE_PULSE_SECS: f32 = 0.85;
const CARD_MB_SECS: f32 = 0.30;
const WHEEL_DEBOUNCE_SECS: f32 = 0.14;
const SHEEN_SECS: f32 = 0.56;
const GUARD_AUTO_PROTECT_SECS: f32 = 0.54;
const HESITATION_SECS: f32 = 3.2;
const TAB_SLIDE_SECS: f32 = 0.34;

#[derive(Clone, Copy)]
struct UiTheme {
    dark: bool,
    surface: u32,
    surface_muted: u32,
    surface_sub: u32,
    ink: u32,
    muted: u32,
    line: u32,
    pill_bg: u32,
}

impl UiTheme {
    fn light() -> Self {
        Self {
            dark: false,
            surface: WHITE,
            surface_muted: 0xf4f3ef,
            surface_sub: 0xf3f2ee,
            ink: INK,
            muted: MUTED,
            line: 0xe3e0d8,
            pill_bg: 0xf4f2ec,
        }
    }
}

#[derive(Clone, Copy)]
struct AdoptAnim {
    started_at: Clock,
    card_count: usize,
}

#[derive(Clone, Copy)]
struct DragSpin {
    last_angle_deg: f32,
    last_at: Clock,
    total_moved_deg: f32,
}

pub(super) struct ReviewDemo {
    state: DemoState,
    focus_handle: FocusHandle,
    logo: Arc<Image>,
    icons: Vec<Arc<Image>>,
    opened_at: Clock,
    from_splash: bool,
    tab_switched_at: Clock,
    adopt_anim: Option<AdoptAnim>,
    plan_mb_from: f32,
    plan_mb_to: f32,
    plan_mb_changed_at: Clock,
    // v10 + v11 Living Mechanical Dial Ring animations & interactive controls
    dial_rot_from: f32,
    dial_rot_to: f32,
    dial_rot_at: Clock,
    drag_spin: Option<DragSpin>,
    coast_vel: f32,
    coast_last_at: Clock,
    hover_intent: HoverIntent,
    hovered_sector: Option<usize>,
    hovered_sector_since: Clock,
    mouse_light_deg: f32,
    last_viewport: (f32, f32),
    // v12 Living AI Partner + AIMRAN Hover Micro-Interactions
    tab_pill_from: f32,
    tab_pill_at: Clock,
    hovered_mft_card: Option<usize>,
    hovered_seq_slot: Option<usize>,
    mft_cta_sheen_at: Option<Clock>,
    clean_btn_sheen_at: Option<Clock>,
    adopt_all_sheen_at: Option<Clock>,
    master_cta_sheen_at: Option<Clock>,
    card_cursor_local: Option<(f32, f32)>,
    guard_scan_pending: Option<(usize, Clock)>,
    consecutive_cleans_in_slot: usize,
    last_user_action_at: Clock,
    ai_whisper_note: Option<(String, bool, Clock)>,
    // v13 + v14 + v15 Sovereign Floating AI Spirit Entity (Belly Vault + Spit-Back + Ask-Orb Q&A)
    ai_agent: FloatingAi,
    orb_hovered: bool,
    orb_vault_open: bool,
    ask_orb_open: bool,
    ask_orb_selected: Option<(usize, Clock)>,
    vault_release_sheen_at: Option<Clock>,
    hovered_list_row: Option<(usize, usize)>,
    // v16 Plan C: Living Fluid Card Wall + Roaming Spirit Orb + Machine-Gun Chain Swallow!
    hovered_wall_card: Option<usize>,
    wall_inspected_item: Option<usize>,
    chain_swallow_queue: Vec<(usize, usize)>,
    chain_swallow_last_at: Clock,
    blade_pop_at: Clock,
    card_swap_at: Clock,
    card_mb_from: f32,
    card_mb_to: f32,
    card_mb_at: Clock,
    departing_sector: Option<(f32, f32, bool, Clock)>,
    rewinding_sector: Option<(f32, f32, bool, Clock)>,
    ring_recharge_at: Clock,
    radar_slice_at: Clock,
    cleared_pulse_at: Option<Clock>,
    master_done_pulse_at: Option<Clock>,
    auto_recharge_pending: Option<(usize, Clock)>,
    last_wheel_at: Clock,
}

impl Focusable for ReviewDemo {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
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
    pub(super) fn new(initial: OverviewStage, from_splash: bool, cx: &mut Context<Self>) -> Self {
        let now = Clock::now();
        let settled = now - std::time::Duration::from_secs(5);
        let state = DemoState::new(initial);
        let init_slot = state.current_slot;
        let init_item = state.focus_idx();
        let init_mb = state
            .batch_at(init_slot)
            .items
            .get(init_item)
            .map(|it| it.size_mb as f32)
            .unwrap_or(0.);
        let mut demo = Self {
            state,
            focus_handle: cx.focus_handle(),
            logo: image(LOGO),
            icons: FILES.iter().map(|f| image(f.icon)).collect(),
            opened_at: now,
            from_splash,
            tab_switched_at: now,
            adopt_anim: None,
            plan_mb_from: 0.,
            plan_mb_to: 0.,
            plan_mb_changed_at: now,
            dial_rot_from: 0.,
            dial_rot_to: 0.,
            dial_rot_at: settled,
            drag_spin: None,
            coast_vel: 0.0,
            coast_last_at: settled,
            hover_intent: HoverIntent::None,
            hovered_sector: None,
            hovered_sector_since: settled,
            mouse_light_deg: -45.0,
            last_viewport: (1448., 790.),
            tab_pill_from: 0.0,
            tab_pill_at: settled,
            hovered_mft_card: None,
            hovered_seq_slot: None,
            mft_cta_sheen_at: None,
            clean_btn_sheen_at: None,
            adopt_all_sheen_at: None,
            master_cta_sheen_at: None,
            card_cursor_local: None,
            guard_scan_pending: (initial == OverviewStage::AiBatches).then_some((init_slot, now)),
            consecutive_cleans_in_slot: 0,
            last_user_action_at: now,
            ai_whisper_note: None,
            ai_agent: FloatingAi::new((724., 390.), initial == OverviewStage::AiBatches),
            orb_hovered: false,
            orb_vault_open: false,
            ask_orb_open: false,
            ask_orb_selected: None,
            vault_release_sheen_at: None,
            hovered_list_row: None,
            hovered_wall_card: None,
            wall_inspected_item: None,
            chain_swallow_queue: Vec::new(),
            chain_swallow_last_at: settled,
            blade_pop_at: settled,
            card_swap_at: settled,
            card_mb_from: init_mb,
            card_mb_to: init_mb,
            card_mb_at: settled,
            departing_sector: None,
            rewinding_sector: None,
            ring_recharge_at: settled,
            radar_slice_at: settled,
            cleared_pulse_at: None,
            master_done_pulse_at: None,
            auto_recharge_pending: None,
            last_wheel_at: settled,
        };
        let rot = demo.target_dial_rotation_for(init_slot, init_item);
        demo.dial_rot_from = rot;
        demo.dial_rot_to = rot;
        if initial == OverviewStage::AiBatches {
            demo.trigger_guard_or_dock(init_slot);
        }
        demo
    }

    fn theme(&self) -> UiTheme {
        UiTheme::light()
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

    fn current_dial_rotation(&self) -> f32 {
        let t = (self.dial_rot_at.elapsed().as_secs_f32() / DIAL_ROT_SECS).clamp(0., 1.);
        self.dial_rot_from + (self.dial_rot_to - self.dial_rot_from) * ease_out_quint(t)
    }

    fn target_dial_rotation_for(&self, slot: usize, item_idx: usize) -> f32 {
        if let Some((a0, a1)) = self.sector_span_for(slot, item_idx) {
            -((a0 + a1) * 0.5)
        } else {
            0.0
        }
    }

    fn spin_dial_to(&mut self, slot: usize, item_idx: usize, snap: bool) {
        let target = self.target_dial_rotation_for(slot, item_idx);
        let now = Clock::now();
        if snap {
            self.dial_rot_from = target - 30.0;
            self.dial_rot_to = target;
        } else {
            let cur = self.current_dial_rotation();
            let mut delta = ((target - cur + 540.0).rem_euclid(360.0)) - 180.0;
            // Subtle mechanical bias so consecutive items cleanly advance into 3 o'clock
            if delta.abs() < 0.01 {
                delta = 0.0;
            }
            self.dial_rot_from = cur;
            self.dial_rot_to = cur + delta;
        }
        self.dial_rot_at = now;
    }

    fn displayed_card_mb(&self, actual_mb: u32) -> u32 {
        let t = (self.card_mb_at.elapsed().as_secs_f32() / CARD_MB_SECS).clamp(0., 1.);
        if t >= 0.999 {
            return actual_mb;
        }
        let cur = self.card_mb_from + (self.card_mb_to - self.card_mb_from) * ease_out_cubic(t);
        cur.round().max(1.) as u32
    }

    fn sync_card_mb_anim(&mut self, next_mb: u32) {
        let cur_shown = self.displayed_card_mb(self.card_mb_to.round().max(1.) as u32) as f32;
        self.card_mb_from = cur_shown;
        self.card_mb_to = next_mb as f32;
        self.card_mb_at = Clock::now();
        self.reset_ask_orb();
    }

    fn trigger_ring_recharge(&mut self) {
        let now = Clock::now();
        let slot = self.state.current_slot;
        let rem = self.state.ring_remaining_indices(slot);
        let next_focus = if rem.contains(&self.state.focus_idx()) {
            Some(self.state.focus_idx())
        } else {
            rem.first().copied()
        };
        if let Some(item_idx) = next_focus {
            self.spin_dial_to(slot, item_idx, true);
            let mb = self.state.batch_at(slot).items[item_idx].size_mb;
            self.sync_card_mb_anim(mb);
        }
        self.drag_spin = None;
        self.coast_vel = 0.0;
        self.hover_intent = HoverIntent::None;
        self.hovered_sector = None;
        self.ring_recharge_at = now;
        self.radar_slice_at = now;
        self.blade_pop_at = now;
        self.card_swap_at = now;
        self.departing_sector = None;
        self.rewinding_sector = None;
        self.cleared_pulse_at = None;
        self.auto_recharge_pending = None;
        self.hovered_wall_card = None;
        self.wall_inspected_item = None;
        self.chain_swallow_queue.clear();
        self.consecutive_cleans_in_slot = 0;
        self.last_user_action_at = now;
        self.ai_whisper_note = None;
        self.guard_scan_pending = None;
        self.trigger_guard_or_dock(slot);
    }

    /// Compute the window-space outer-rim point of a specific sector on the Centered Dial Ring.
    fn sector_window_pos(&self, slot: usize, item_idx: usize) -> Option<(f32, f32)> {
        let (vw, body_h) = self.last_viewport;
        let geom = AiDialGeometry::for_bounds(Bounds::new(Point::default(), size(px(vw), px(body_h))));
        let (a0, a1) = self.sector_span_for(slot, item_idx)?;
        let mid_deg = (a0 + a1) * 0.5 + self.current_dial_rotation();
        let (s, c) = mid_deg.to_radians().sin_cos();
        let r = geom.outer_r + 18.0;
        Some((
            f32::from(geom.center.x) + r * c,
            54.0 + f32::from(geom.center.y) + r * s,
        ))
    }

    /// Launch Live Guard Intercept if this batch has an unresolved SafetyException;
    /// otherwise dock smoothly beside the 3 o'clock protruding blade!
    fn trigger_guard_or_dock(&mut self, slot: usize) {
        let exc_idx = self
            .state
            .batch_at(slot)
            .items
            .iter()
            .enumerate()
            .find(|&(idx, it)| {
                it.role == super::state::ItemRole::SafetyException
                    && !self.state.is_ring_item_resolved(slot, idx)
            })
            .map(|(idx, _)| idx);

        if let Some(idx) = exc_idx
            && let Some(pos) = self.sector_window_pos(slot, idx)
        {
            self.ai_agent.begin_guard_intercept(slot, pos);
        } else {
            self.ai_agent.dock_on_dial(AiMood::BrandOrange);
        }
    }

    fn list_checked_totals(&self) -> (usize, u32) {
        let mut count = 0usize;
        let mut mb = 0u32;
        for (i, &checked) in self.state.list_checked.iter().enumerate() {
            if checked {
                count += 1;
                let s = LIST_ENTRIES[i].size_text.trim();
                let parsed = if let Some(gb) = s.strip_suffix("GB") {
                    gb.trim().parse::<f32>().unwrap_or(0.5) * 1000.0
                } else if let Some(m) = s.strip_suffix("MB") {
                    m.trim().parse::<f32>().unwrap_or(200.0)
                } else {
                    200.0
                };
                mb += parsed.round() as u32;
            }
        }
        (count, mb)
    }

    fn reset_ask_orb(&mut self) {
        self.ask_orb_open = false;
        self.ask_orb_selected = None;
    }

    /// Tailored in-card one-click Q&A for「✦ 问问灵核」— zero cluttered chat sidebar!
    fn ask_orb_qa(spec: &BatchSpec, item: &BatchItemSpec) -> [(&'static str, String); 2] {
        match spec.mode {
            BatchMode::CacheByApp => [
                (
                    "删了会影响软件登录吗？",
                    format!(
                        "不会。{} 仅存可自动重建的下载/渲染缓存，账号登录态与书签配置不在该路径中。",
                        item.name
                    ),
                ),
                (
                    "为什么判断可安全重建？",
                    format!("依据：{}；下次启动软件按需自动拉取，不影响正常使用。", item.evidence_detail),
                ),
            ],
            BatchMode::VerifiedResidue => [
                (
                    "确定原软件已卸载了吗？",
                    format!("已通过双证据交叉核实：{}。", item.evidence_detail),
                ),
                (
                    "里面有没有我的聊天/存档？",
                    format!("仅选中 {} 下的纯离线缓存分片，含个人配置的目录已由灵核自动拦下。", item.app_or_group),
                ),
            ],
            BatchMode::InstallerMatch => [
                (
                    "删掉后还能重装软件吗？",
                    format!("可以。{} 只是历史安装引导包，本机已安装更新版本，需要时官网随时可重新下载。", item.name),
                ),
                (
                    "怎么确认本机已有新版？",
                    format!("版本比对结果：{}（{}）。", item.subtitle, item.evidence_detail),
                ),
            ],
            BatchMode::DuplicateCompare => [
                (
                    "原件真的不会被误删吗？",
                    "绝对不会。灵核已通过 SHA-256 锁定一份原件为绿色保护态，这里仅处理重复副本。".into(),
                ),
                (
                    "两份内容百分百一样吗？",
                    format!("是的，内容哈希校验 100% 一致；此副本位于 {}，清理后可安全释放 {}。", item.dir, item.size_text),
                ),
            ],
            BatchMode::LargeFolderSummary => [
                (
                    "里面主要是什么文件？",
                    format!("结构透视已完成：{}；最后修改于 {}。", item.evidence_detail, item.modified),
                ),
                (
                    "不确定该怎么处理？",
                    "灵核绝不替你预选大文件夹；如果拿不准，建议直接按 ← 先保留，回头随时还能再审。".into(),
                ),
            ],
        }
    }

    /// Drive the Sovereign Floating AI Spirit Entity's autonomous choreography & absorption vault every frame.
    fn advance_floating_ai(&mut self, vw: f32, vh: f32) {
        let body_h = (vh - 54.).max(620.);
        let now = Clock::now();
        let (plan_count, _) = self.state.plan_totals();
        let (list_count, list_mb) = self.list_checked_totals();
        self.ai_agent
            .sync_absorbed(plan_count + list_count, self.displayed_plan_mb() + list_mb);

        match self.state.tab {
            TopTab::ListView => {
                if let AiBehavior::AbsorbGulp { started, .. } = self.ai_agent.behavior {
                    self.ai_agent.target_bloom = 0.0;
                    self.ai_agent.mood = AiMood::AbsorbingGold;
                    if started.elapsed().as_secs_f32() >= ABSORB_ANIM_SECS {
                        self.ai_agent.behavior = AiBehavior::ListCompanion {
                            row_idx: self.hovered_list_row.map(|(idx, _)| idx),
                        };
                        self.ai_agent.mood = AiMood::BrandOrange;
                    }
                } else {
                    if !matches!(self.ai_agent.behavior, AiBehavior::ListCompanion { .. }) {
                        self.ai_agent.behavior = AiBehavior::ListCompanion {
                            row_idx: self.hovered_list_row.map(|(idx, _)| idx),
                        };
                        self.ai_agent.mood = AiMood::BrandOrange;
                    }
                    if let Some((entry_idx, vis_row)) = self.hovered_list_row {
                        let row_y = (205.0 + vis_row as f32 * 56.0).clamp(160.0, vh - 120.0);
                        self.ai_agent.behavior = AiBehavior::ListCompanion {
                            row_idx: Some(entry_idx),
                        };
                        self.ai_agent.set_target(
                            (vw - 388.0).max(520.0),
                            row_y,
                            Some((vw - 418.0, row_y)),
                        );
                        self.ai_agent.target_bloom = 1.0;
                    } else {
                        let t = self.ai_agent.born_at.elapsed().as_secs_f32();
                        let drift_x = vw - 76.0 + (t * 0.7).cos() * 14.0;
                        let drift_y = 210.0 + (t * 1.1).sin() * 26.0;
                        self.ai_agent.set_target(drift_x, drift_y, None);
                        self.ai_agent.target_bloom = 0.0;
                        self.ai_agent.mood = AiMood::CuriousAmber;
                    }
                }
            }
            TopTab::Overview => match self.state.stage {
                OverviewStage::MftRing => {
                    let card_margin_x = (vw * 0.042).clamp(24., 64.);
                    let card_w = (vw * 0.255).clamp(248., 354.);
                    let geom = RingGeometry::for_bounds(Bounds::new(
                        Point::default(),
                        size(px(vw), px(body_h)),
                    ));
                    let ring_cx = f32::from(geom.center.x);
                    let ring_cy = 54.0 + f32::from(geom.center.y);
                    let dock_y = (ring_cy + geom.outer_r + 62.).min(vh - 78.);

                    match self.ai_agent.behavior {
                        AiBehavior::MftPatrol { step, started } => {
                            let elapsed = started.elapsed().as_secs_f32();
                            if step == 0 {
                                // Visit Users\AppData first!
                                let tx = card_margin_x + card_w + 22.0;
                                let ty = 54.0 + body_h * 0.22;
                                self.ai_agent.set_target(tx, ty, Some((tx - 24., ty)));
                                self.ai_agent.target_bloom = 0.0;
                                self.ai_agent.mood = AiMood::BrandOrange;
                                self.state.selected_mft_dir = 0;
                                if elapsed > 0.85 {
                                    self.ai_agent.scan_pulse_at = Some(now);
                                    self.ai_agent.behavior = AiBehavior::MftPatrol {
                                        step: 1,
                                        started: now,
                                    };
                                }
                            } else if step == 1 {
                                // Hop over to inspect ProgramData / Downloads side!
                                let tx = vw - card_margin_x - card_w - 22.0;
                                let ty = 54.0 + body_h * 0.23;
                                self.ai_agent.set_target(tx, ty, Some((tx + 24., ty)));
                                self.ai_agent.target_bloom = 0.0;
                                self.state.selected_mft_dir = 3;
                                if elapsed > 0.80 {
                                    self.ai_agent.scan_pulse_at = Some(now);
                                    self.state.selected_mft_dir = 0;
                                    self.ai_agent.behavior = AiBehavior::MftPatrol {
                                        step: 2,
                                        started: now,
                                    };
                                }
                            } else {
                                // Dock gracefully beneath the MFT Ring & bloom the primary actions!
                                let tx = ring_cx - 208.0;
                                self.ai_agent.set_target(tx, dock_y, Some((ring_cx, ring_cy + geom.outer_r + 6.)));
                                self.ai_agent.target_bloom = 1.0;
                                self.ai_agent.mood = AiMood::BrandOrange;
                            }
                        }
                        AiBehavior::MftFreeRoam { focused_dir } => {
                            if let Some(d_idx) = focused_dir {
                                let is_left = d_idx < 3;
                                let ys = if is_left {
                                    [body_h * 0.215, body_h * 0.455, body_h * 0.655]
                                } else {
                                    [body_h * 0.215, body_h * 0.440, body_h * 0.650]
                                };
                                let ty = 54.0 + ys[d_idx % 3];
                                let (tx, anchor_x) = if is_left {
                                    (card_margin_x + card_w + 26.0, card_margin_x + card_w + 4.0)
                                } else {
                                    (vw - card_margin_x - card_w - 26.0, vw - card_margin_x - card_w - 4.0)
                                };
                                self.ai_agent.set_target(tx, ty, Some((anchor_x, ty)));
                                self.ai_agent.target_bloom = 1.0;
                                self.ai_agent.mood = AiMood::CuriousAmber;
                            } else {
                                let t = self.ai_agent.born_at.elapsed().as_secs_f32();
                                let tx = ring_cx + (t * 0.65).cos() * (geom.outer_r + 56.0);
                                let ty = ring_cy + (t * 0.65).sin() * (geom.outer_r + 36.0);
                                self.ai_agent.set_target(tx, ty, None);
                                self.ai_agent.target_bloom = 0.0;
                                self.ai_agent.mood = AiMood::CuriousAmber;
                            }
                        }
                        _ => {
                            self.ai_agent.behavior = AiBehavior::MftPatrol {
                                step: 2,
                                started: now,
                            };
                        }
                    }
                }
                OverviewStage::Analyzing => {
                    // Orbit briskly around the extracting MFT Ring as a streaking comet!
                    let geom = RingGeometry::for_bounds(Bounds::new(
                        Point::default(),
                        size(px(vw), px(body_h)),
                    ));
                    let p = self.state.analyze_scan_progress();
                    let deg = -90.0 + p * 360.0;
                    let (s, c) = deg.to_radians().sin_cos();
                    let r = geom.outer_r + 22.0;
                    let tx = f32::from(geom.center.x) + r * c;
                    let ty = 54.0 + f32::from(geom.center.y) + r * s;
                    self.ai_agent.set_target(tx, ty, None);
                    self.ai_agent.target_bloom = 0.0;
                    self.ai_agent.mood = AiMood::BrandOrange;
                }
                OverviewStage::AiBatches => {
                    let slot = self.state.current_slot;
                    let geom = AiDialGeometry::for_bounds(Bounds::new(
                        Point::default(),
                        size(px(vw), px(body_h)),
                    ));
                    let cx_f = f32::from(geom.center.x);
                    let cy_f = 54.0 + f32::from(geom.center.y);
                    let dock_x = geom.card_left - 22.0;
                    let dock_y = cy_f;
                    let reticle_x = cx_f + geom.outer_r + geom.protrude_extra + 14.0;

                    match self.ai_agent.behavior {
                        AiBehavior::GuardIntercept {
                            slot: g_slot,
                            sector_x,
                            sector_y,
                            arrived_at,
                        } => {
                            if g_slot != slot {
                                self.ai_agent.dock_on_dial(AiMood::BrandOrange);
                            } else {
                                self.ai_agent
                                    .set_target(sector_x, sector_y, Some((sector_x, sector_y)));
                                self.ai_agent.target_bloom = 0.0;
                                self.ai_agent.mood = AiMood::ShieldEmerald;
                                match arrived_at {
                                    None if self.ai_agent.distance_to_target() < 26.0 => {
                                        self.ai_agent.scan_pulse_at = Some(now);
                                        self.ai_agent.behavior = AiBehavior::GuardIntercept {
                                            slot: g_slot,
                                            sector_x,
                                            sector_y,
                                            arrived_at: Some(now),
                                        };
                                    }
                                    Some(t0) if t0.elapsed().as_secs_f32() >= 0.38 => {
                                        let cur_rot = self.current_dial_rotation();
                                        let first_span = self
                                            .state
                                            .batch_at(g_slot)
                                            .items
                                            .iter()
                                            .enumerate()
                                            .find(|(_, it)| {
                                                it.role == super::state::ItemRole::SafetyException
                                            })
                                            .and_then(|(idx, _)| self.sector_span_for(g_slot, idx));
                                        let parked = self.state.auto_protect_batch_exceptions(g_slot);
                                        if !parked.is_empty() {
                                            if let Some((a0, a1)) = first_span {
                                                self.departing_sector = Some((
                                                    a0 + cur_rot,
                                                    a1 + cur_rot,
                                                    false,
                                                    now,
                                                ));
                                            }
                                            let msg = if parked.len() == 1 {
                                                format!(
                                                    "刚才我飞过去把「{}」锁进翠绿护盾了，其余都是高置信度建议",
                                                    parked[0].1
                                                )
                                            } else {
                                                format!(
                                                    "刚才已主动飞过去拦下 {} 项个人数据移入护盾，只留无主残留给你审",
                                                    parked.len()
                                                )
                                            };
                                            self.ai_whisper_note = Some((msg, true, now));
                                        }
                                        self.ai_agent.dock_on_dial(AiMood::BrandOrange);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        AiBehavior::AbsorbGulp { started, .. } => {
                            // Park in the golden channel between Radar Dial & Card Wall while swallowing!
                            self.ai_agent.set_target(dock_x, dock_y, None);
                            self.ai_agent.target_bloom = 0.0;
                            self.ai_agent.mood = AiMood::AbsorbingGold;
                            if started.elapsed().as_secs_f32() >= ABSORB_ANIM_SECS {
                                self.ai_agent.dock_on_dial(AiMood::BrandOrange);
                            }
                        }
                        _ => {
                            let ring_items = self.state.ring_item_indices(slot);
                            let remaining = self.state.ring_remaining_indices(slot);
                            if !self.orb_vault_open
                                && self.chain_swallow_queue.is_empty()
                                && let Some(hov_idx) = self.hovered_wall_card
                                && let Some(pos_in_batch) =
                                    ring_items.iter().position(|&r| r == hov_idx)
                            {
                                // Plan C Roaming Spirit Orb: physically glides right to the hovered wall card!
                                let (rx, ry, rw, _rh) =
                                    self.wall_card_rect(pos_in_batch, geom, body_h);
                                let target_x = (rx + rw - 16.0).min(vw - 32.0);
                                let target_y = (ry + 12.0).max(74.0);
                                self.ai_agent.set_target(
                                    target_x,
                                    target_y,
                                    Some((rx + rw * 0.5, ry + 16.0)),
                                );
                                self.ai_agent.target_bloom = 0.0;
                                self.ai_agent.mood = AiMood::BrandOrange;
                            } else {
                                let tether = (!remaining.is_empty()).then_some((reticle_x, cy_f));
                                self.ai_agent.set_target(dock_x, dock_y, tether);
                                self.ai_agent.target_bloom = 1.0;
                                if self.ai_agent.mood == AiMood::AbsorbingGold
                                    || self.ai_agent.mood == AiMood::CuriousAmber
                                {
                                    self.ai_agent.mood = AiMood::BrandOrange;
                                }
                            }
                        }
                    }
                }
                OverviewStage::MasterRelease => {
                    // Two-Phase v15 Ceremony:
                    // Phase 1 (0.00..0.30): Spirit Orb glides to DEAD CENTER (cx, cy) & bursts into the 360° ring!
                    // Phase 2 (0.30..1.00): Spirit Orb becomes the 360° Master Sweeper Blade!
                    let p = self.state.master_release_progress();
                    let cx_f = vw * 0.5;
                    let cy_f = 54.0 + body_h * 0.43;
                    let out_r = (body_h * 0.30).min(vw * 0.175).clamp(162., 224.);
                    if !self.state.master_release_done {
                        if p < 0.30 {
                            self.ai_agent.set_target(cx_f, cy_f, None);
                            self.ai_agent.target_bloom = 0.0;
                            self.ai_agent.mood = AiMood::AbsorbingGold;
                        } else {
                            let sweep_p = smoothstep(((p - 0.30) / 0.70).clamp(0., 1.));
                            let deg = -90.0 + sweep_p * 360.0;
                            let (s, c) = deg.to_radians().sin_cos();
                            self.ai_agent.set_target(
                                cx_f + (out_r + 22.) * c,
                                cy_f + (out_r + 22.) * s,
                                None,
                            );
                            self.ai_agent.target_bloom = 0.0;
                            self.ai_agent.mood = AiMood::AbsorbingGold;
                        }
                    } else {
                        self.ai_agent.set_target(cx_f, cy_f - out_r - 24.0, None);
                        self.ai_agent.target_bloom = 0.0;
                        self.ai_agent.mood = AiMood::ShieldEmerald;
                    }
                }
            },
        }

        self.ai_agent.step(None);
    }

    fn sheen_progress(started: Option<Clock>) -> f32 {
        started
            .map(|t0| (t0.elapsed().as_secs_f32() / SHEEN_SECS).clamp(0., 1.))
            .unwrap_or(0.)
    }

    /// Context-aware Living AI Partner voice: reads live guarding, fast clean streaks,
    /// keep choices, undo rewinds, and hesitation pauses to speak up proactively!
    fn current_ai_whisper(&self, slot: usize, active_item_idx: Option<usize>) -> (String, bool, bool) {
        let spec = self.state.batch_at(slot);
        let (rem_adopt_count, rem_adopt_mb) = self.state.ring_remaining_adoptable(slot);

        // 1. Fresh reactive note (auto-protected shield, keep acknowledgement, undo confirm)
        if let Some((ref msg, is_green, started)) = self.ai_whisper_note {
            if started.elapsed().as_secs_f32() < 5.5 {
                return (msg.clone(), is_green, false);
            }
        }

        // 2. Fast Clean Streak -> proactively offer one-click whole-ring pack!
        if self.consecutive_cleans_in_slot >= 2
            && rem_adopt_count >= 2
            && !spec.requires_explicit_selection()
        {
            return (
                format!(
                    "看你这批同类项都很认可，剩下 {rem_adopt_count} 项也是同类（{}），点下方即可一并打包",
                    DemoState::format_mb(rem_adopt_mb)
                ),
                false,
                true,
            );
        }

        // 3. Hesitation Sensing (>= 3.2s pause on an item -> offer tailored tie-breaker tip!)
        if let Some(idx) = active_item_idx
            && self.last_user_action_at.elapsed().as_secs_f32() >= HESITATION_SECS
        {
            let tip = match spec.mode {
                BatchMode::LargeFolderSummary => {
                    "目录长期未改动，拿不准可先按 ← 保留，随时还能回头看"
                }
                BatchMode::DuplicateCompare => {
                    "原件已绿锁保护，这份副本在下载目录里，清理不会影响原件使用"
                }
                BatchMode::InstallerMatch => {
                    "本机已有更新版本在运行，旧安装包删掉后随时可从官网重下"
                }
                _ => "可以直接拖拽/滚轮先看其他扇区，或者随时按 Z 时光倒流撤销",
            };
            let _ = idx;
            return (tip.into(), false, false);
        }

        // 4. Default proactive opening brief for each batch
        let brief = match spec.mode {
            BatchMode::CacheByApp => {
                "这批缓存均可由软件自动重建，已按体积从大到小排好，你点头我再收进计划"
            }
            BatchMode::VerifiedResidue => {
                "已双证据核实原程序卸载状态，只留下可安全清理的无主缓存目录"
            }
            BatchMode::InstallerMatch => {
                "已比对本机已装软件版本，旧版安装引导包已为你标出版本落差"
            }
            BatchMode::DuplicateCompare => {
                "已用 SHA-256 锁定每组原件并排除出清理范围，你只需决定副本去留"
            }
            BatchMode::LargeFolderSummary => {
                "大体积个人目录我绝不替你预选，已做完内容结构透视供你亲自拍板"
            }
        };
        (brief.into(), false, false)
    }

    /// Find which remaining unresolved sector is currently closest to 3 o'clock (`0°`)
    /// for a given bezel rotation angle `rot_deg`.
    fn nearest_remaining_at_3_oclock(&self, slot: usize, rot_deg: f32) -> Option<usize> {
        let spec = self.state.batch_at(slot);
        let ring_items = self.state.ring_item_indices(slot);
        let sizes: Vec<u32> = ring_items.iter().map(|&idx| spec.items[idx].size_mb).collect();
        let spans = canvas_art::compute_dial_sectors(&sizes);
        let mut best: Option<(f32, usize)> = None;
        for (pos, &item_idx) in ring_items.iter().enumerate() {
            if self.state.is_ring_item_resolved(slot, item_idx) {
                continue;
            }
            let mid = (spans[pos].0 + spans[pos].1) * 0.5 + rot_deg;
            let dist = ((mid + 180.0).rem_euclid(360.0) - 180.0).abs();
            if best.map(|(bd, _)| dist < bd).unwrap_or(true) {
                best = Some((dist, item_idx));
            }
        }
        best.map(|(_, idx)| idx)
    }

    /// Sync focus while hand-spinning or coasting; plays a crisp ratchet tick on detent change!
    fn sync_focus_during_spin(&mut self, rot_deg: f32) {
        let slot = self.state.current_slot;
        if let Some(nearest) = self.nearest_remaining_at_3_oclock(slot, rot_deg)
            && nearest != self.state.focus_idx()
        {
            self.state.set_focus(nearest);
            let mb = self.state.batch_at(slot).items[nearest].size_mb;
            self.sync_card_mb_anim(mb);
            self.card_swap_at = Clock::now();
        }
    }

    /// Exact window-space rect of card `pos_in_batch` inside the 2-column Fluid Card Wall.
    fn wall_card_rect(
        &self,
        pos_in_batch: usize,
        geom: AiDialGeometry,
        _body_h: f32,
    ) -> (f32, f32, f32, f32) {
        let gap = 12.0_f32;
        let col_w = ((geom.card_w - gap) * 0.5).max(220.0);
        let row_h = 166.0_f32;
        let header_offset = if self.wall_inspected_item.is_some() {
            246.0_f32
        } else {
            106.0_f32
        };
        let col = (pos_in_batch % 2) as f32;
        let row = (pos_in_batch / 2) as f32;
        let x = geom.card_left + col * (col_w + gap);
        let y = 54.0 + 18.0 + header_offset + row * (row_h + gap);
        (x, y, col_w, row_h)
    }

    /// Swallow one specific card from the Fluid Card Wall directly into the Spirit Orb!
    fn action_clean_wall_item(&mut self, slot: usize, item_idx: usize, pos_in_batch: usize) {
        let cur_rot = self.current_dial_rotation();
        let span = self.sector_span_for(slot, item_idx);
        let (vw, body_h) = self.last_viewport;
        let geom = AiDialGeometry::for_bounds(Bounds::new(Point::default(), size(px(vw), px(body_h))));
        let card_rect = self.wall_card_rect(pos_in_batch, geom, body_h);
        let sector_origin = (
            f32::from(geom.center.x) + geom.outer_r + geom.protrude_extra * 0.5,
            54.0 + f32::from(geom.center.y),
        );
        if let Some((_mb, batch_done)) = self.state.decide_ring_item_clean(item_idx) {
            let now = Clock::now();
            self.drag_spin = None;
            self.coast_vel = 0.0;
            self.hover_intent = HoverIntent::None;
            self.sync_plan_counter_anim();
            if let Some((a0, a1)) = span {
                self.departing_sector = Some((a0 + cur_rot, a1 + cur_rot, true, now));
            }
            if self.wall_inspected_item == Some(item_idx) {
                self.wall_inspected_item = None;
                self.reset_ask_orb();
            }
            self.orb_vault_open = false;
            self.ai_agent.begin_absorb(card_rect, sector_origin, 1);
            self.blade_pop_at = now;
            self.card_swap_at = now;
            self.consecutive_cleans_in_slot += 1;
            self.last_user_action_at = now;
            if batch_done {
                self.cleared_pulse_at = Some(now);
            } else {
                let next_idx = self.state.focus_idx();
                self.spin_dial_to(slot, next_idx, false);
                let next_mb = self.state.batch_at(slot).items[next_idx].size_mb;
                self.sync_card_mb_anim(next_mb);
            }
        }
    }

    /// Launch staggered machine-gun Chain Swallow: every eligible card in the batch
    /// flies one-by-one into the Spirit Orb while the left Radar Dial peels out in rhythm!
    fn begin_chain_swallow(&mut self, slot: usize) {
        let spec = self.state.batch_at(slot);
        if spec.requires_explicit_selection() {
            return;
        }
        let ring_items = self.state.ring_item_indices(slot);
        let mut queue = Vec::new();
        for (pos, &item_idx) in ring_items.iter().enumerate() {
            let it = &spec.items[item_idx];
            if !self.state.is_ring_item_resolved(slot, item_idx)
                && it.role == super::state::ItemRole::Recommended
                && !it.role.is_protected()
            {
                queue.push((item_idx, pos));
            }
        }
        if queue.is_empty() {
            return;
        }
        // Trigger first card immediately, rest cascade every 150ms!
        let (first_idx, first_pos) = queue.remove(0);
        self.chain_swallow_queue = queue;
        self.chain_swallow_last_at = Clock::now();
        self.hovered_wall_card = None;
        self.action_clean_wall_item(slot, first_idx, first_pos);
    }

    /// Shared Clean action (used by button click AND keyboard `→`/`Enter`/`Space`).
    /// v14: Instead of tossing to a topbar pill, the Floating AI Orb SWALLOWS the approved card & sector!
    fn action_clean_item(&mut self, slot: usize, item_idx: usize) {
        let pos = self
            .state
            .ring_item_indices(slot)
            .iter()
            .position(|&r| r == item_idx)
            .unwrap_or(0);
        self.action_clean_wall_item(slot, item_idx, pos);
    }

    /// Shared Keep action (used by button click AND keyboard `←`/`Backspace`).
    fn action_keep_item(&mut self, slot: usize, item_idx: usize) {
        let cur_rot = self.current_dial_rotation();
        let span = self.sector_span_for(slot, item_idx);
        let item_name = self.state.batch_at(slot).items[item_idx].name;
        if let Some(batch_done) = self.state.decide_ring_item_keep(item_idx) {
            let now = Clock::now();
            self.drag_spin = None;
            self.coast_vel = 0.0;
            self.hover_intent = HoverIntent::None;
            if let Some((a0, a1)) = span {
                self.departing_sector = Some((a0 + cur_rot, a1 + cur_rot, false, now));
            }
            self.ai_agent.mood = AiMood::ShieldEmerald;
            self.ai_agent.scan_pulse_at = Some(now);
            self.ai_agent.bloom = self.ai_agent.bloom.min(0.45);
            self.reset_ask_orb();
            self.orb_vault_open = false;
            self.blade_pop_at = now;
            self.card_swap_at = now;
            self.consecutive_cleans_in_slot = 0;
            self.last_user_action_at = now;
            self.ai_whisper_note = Some((
                format!("收到，已为你留好「{item_name}」——同类目录后续优先保守处理"),
                true,
                now,
            ));
            if batch_done {
                self.cleared_pulse_at = Some(now);
                self.auto_recharge_pending = Some((slot, now));
            } else {
                let next_idx = self.state.focus_idx();
                self.spin_dial_to(slot, next_idx, false);
                let next_mb = self.state.batch_at(slot).items[next_idx].size_mb;
                self.sync_card_mb_anim(next_mb);
            }
        }
    }

    /// Shared Time-Rewind Undo (`Z` / button): flies the last decided sector back into its chamber!
    fn action_undo_last(&mut self) {
        if let Some(entry) = self.state.undo_last_ring_action() {
            let now = Clock::now();
            let item_name = self.state.batch_at(entry.slot).items[entry.item_idx].name;
            self.drag_spin = None;
            self.coast_vel = 0.0;
            self.auto_recharge_pending = None;
            self.cleared_pulse_at = None;
            self.consecutive_cleans_in_slot = 0;
            self.last_user_action_at = now;
            self.ai_whisper_note = Some((
                format!("已把「{item_name}」时光倒流放回表盘，你可以重新决定"),
                false,
                now,
            ));
            self.sync_plan_counter_anim();
            self.spin_dial_to(entry.slot, entry.item_idx, false);
            let target_rot = self.target_dial_rotation_for(entry.slot, entry.item_idx);
            if let Some((a0, a1)) = self.sector_span_for(entry.slot, entry.item_idx) {
                self.rewinding_sector = Some((a0 + target_rot, a1 + target_rot, entry.was_clean, now));
            }
            self.ai_agent.dock_on_dial(AiMood::BrandOrange);
            self.ai_agent.scan_pulse_at = Some(now);
            let mb = self.state.batch_at(entry.slot).items[entry.item_idx].size_mb;
            self.sync_card_mb_anim(mb);
            self.blade_pop_at = now;
            self.card_swap_at = now;
        }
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
        let th = self.theme();
        let is_overview = self.state.tab == TopTab::Overview;
        let is_ai_ready = self.state.ai_ready;
        let is_analyzing = self.state.stage == OverviewStage::Analyzing;
        let morph_t = if is_analyzing {
            self.state.analyze_exit_progress()
        } else {
            0.0
        };
        let _ = (
            self.state.plan_totals(),
            self.displayed_plan_mb(),
            self.plan_pulse_strength(),
        );

        let bar_t = (self.mft_intro() / 0.48).clamp(0., 1.);
        let bar_content_alpha = smoothstep(bar_t);
        let bar_slide_y = (1. - ease_out_quint(bar_t)) * -5.;
        let is_maximized = window.is_maximized();
        let show_ai_sparkle = is_ai_ready || morph_t > 0.28;
        let active_tab_bg = if th.dark { GOLD } else { CHARCOAL_PILL };

        row()
            .id("custom-titlebar")
            .relative()
            .w_full()
            .h(px(54.))
            .flex_shrink_0()
            .bg(rgb(th.surface).opacity(0.95))
            .border_b_1()
            .border_color(rgb(th.line))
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
                                    .child(
                                        label("大扫货", 16.5, th.ink)
                                            .font_weight(FontWeight::BOLD)
                                            .whitespace_nowrap(),
                                    ),
                            )
                            .child(div().w(px(1.)).h(px(18.)).bg(rgb(th.line)).flex_shrink_0())
                            .child(
                                row()
                                    .gap(px(6.))
                                    .flex_shrink_0()
                                    .child(icon(IconName::HardDrive, 15., th.muted))
                                    .child(
                                        semibold(
                                            format!("本地磁盘 (C:) · {:.0} GB", DRIVE_TOTAL_GB),
                                            12.5,
                                            th.ink,
                                        )
                                        .whitespace_nowrap(),
                                    ),
                            ),
                    )
                    // Interactive segment 1 (HTCLIENT): STRICTLY 2-VIEW SWITCHER with AIMRAN Spring-Sliding Pill!
                    .child({
                        let tab_target = if is_overview { 0.0_f32 } else { 1.0_f32 };
                        let slide_t =
                            (self.tab_pill_at.elapsed().as_secs_f32() / TAB_SLIDE_SECS).clamp(0., 1.);
                        // Soft spring-overshoot ease for tactile hop!
                        let u = slide_t - 1.0;
                        let spring = 1.0 + 2.15 * u * u * u + 1.15 * u * u;
                        let pill_pos = (self.tab_pill_from + (tab_target - self.tab_pill_from) * spring)
                            .clamp(-0.04, 1.04);
                        let seg_w = 96.0_f32;
                        let pill_left = 3.0 + pill_pos * (seg_w + 2.0);
                        row()
                            .relative()
                            .ml(px(4.))
                            .gap(px(2.))
                            .p(px(3.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(th.pill_bg))
                            .border_1()
                            .border_color(rgb(th.line))
                            // Sliding spring pill behind the two tabs
                            .child(
                                div()
                                    .absolute()
                                    .left(px(pill_left))
                                    .top(px(3.))
                                    .w(px(seg_w))
                                    .h(px(28.))
                                    .rounded_full()
                                    .bg(rgb(active_tab_bg))
                                    .shadow(pill_shadow()),
                            )
                            .child(
                                row()
                                    .id("top-tab-overview")
                                    .relative()
                                    .cursor_pointer()
                                    .w(px(seg_w))
                                    .justify_center()
                                    .gap(px(5.))
                                    .h(px(28.))
                                    .rounded_full()
                                    .when(show_ai_sparkle, |r| {
                                        r.child(icon(
                                            IconName::Sparkles,
                                            12.5,
                                            if is_overview {
                                                if th.dark { WHITE } else { GOLD_BRIGHT }
                                            } else {
                                                GOLD_TEXT
                                            },
                                        ))
                                    })
                                    .child(
                                        semibold(
                                            "空间概览",
                                            12.5,
                                            if is_overview { WHITE } else { th.muted },
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.state.tab != TopTab::Overview {
                                            this.tab_pill_from = 1.0;
                                            this.tab_pill_at = Clock::now();
                                            this.state.tab = TopTab::Overview;
                                            this.tab_switched_at = Clock::now();
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                row()
                                    .id("top-tab-list")
                                    .relative()
                                    .cursor_pointer()
                                    .w(px(seg_w))
                                    .justify_center()
                                    .gap(px(5.))
                                    .h(px(28.))
                                    .rounded_full()
                                    .child(
                                        semibold(
                                            "列表视图",
                                            12.5,
                                            if !is_overview { WHITE } else { th.muted },
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.state.tab != TopTab::ListView {
                                            this.tab_pill_from = 0.0;
                                            this.tab_pill_at = Clock::now();
                                            this.state.tab = TopTab::ListView;
                                            this.state.modal = ModalView::None;
                                            this.tab_switched_at = Clock::now();
                                            cx.notify();
                                        }
                                    })),
                            )
                    })
                    // v14: No redundant topbar plan pill! The Floating AI Spirit Orb itself IS the living absorbed vault.
                    // Drag segment 2: contextual status + flexible drag spacer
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
                                        .bg(rgb(if th.dark { 0x2a1a13 } else { GOLD_SOFT }).opacity(0.92))
                                        .border_1()
                                        .border_color(rgb(if th.dark { GOLD } else { GOLD_BORDER }))
                                        .child(icon(IconName::CircleCheckBig, 15., GOLD))
                                        .child(
                                            semibold(
                                                "MFT 扫描完成 · 1.2 秒 · 128.4 万项",
                                                12.5,
                                                th.ink,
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
                            .when(is_ai_ready && is_overview && self.state.stage == OverviewStage::AiBatches, |bar| {
                                bar.child(
                                    label(
                                        format!(
                                            "第 {} / {} 批 · 按可信度从高到低",
                                            self.state.current_slot + 1,
                                            self.state.batch_count()
                                        ),
                                        12.,
                                        th.muted,
                                    )
                                    .whitespace_nowrap(),
                                )
                            })
                            .child(div().flex_1()),
                    )
                    // Interactive segment 2 (HTCLIENT): Undo (Z) + History + Settings
                    .child(
                        row()
                            .gap(px(4.))
                            .pr(px(10.))
                            .flex_shrink_0()
                            .when(!self.state.undo_stack.is_empty() && self.state.stage == OverviewStage::AiBatches, |r| {
                                r.child(
                                    row()
                                        .id("top-undo-btn")
                                        .cursor_pointer()
                                        .gap(px(5.))
                                        .px(px(10.))
                                        .h(px(28.))
                                        .mr(px(4.))
                                        .rounded_full()
                                        .bg(rgb(th.pill_bg))
                                        .border_1()
                                        .border_color(rgb(th.line))
                                        .hover(|s| s.border_color(rgb(GOLD)))
                                        .child(icon(IconName::Undo2, 13., GOLD_BRIGHT))
                                        .child(mono_bold("Z 撤销", 11., th.ink).whitespace_nowrap())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.action_undo_last();
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                row()
                                    .id("top-history-btn")
                                    .cursor_pointer()
                                    .justify_center()
                                    .size(px(32.))
                                    .rounded(px(8.))
                                    .hover(|s| s.bg(rgb(th.pill_bg)))
                                    .child(icon(IconName::Clock, 17., th.ink))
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
                                    .hover(|s| s.bg(rgb(th.pill_bg)))
                                    .child(icon(IconName::Settings, 17., th.ink))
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
                            .text_color(rgb(th.ink))
                            .hover(|s| s.bg(rgb(th.pill_bg)))
                            .active(|s| s.bg(rgb(th.line)))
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
                            .text_color(rgb(th.ink))
                            .hover(|s| s.bg(rgb(th.pill_bg)))
                            .active(|s| s.bg(rgb(th.line)))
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
                            .text_color(rgb(th.ink))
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
        let th = self.theme();
        let dir = &MFT_DIRS[idx];
        let inspected = self.state.analyze_inspect_dir() == Some(idx);
        let hovered = self.hovered_mft_card == Some(idx);
        let selected = self.state.selected_mft_dir == idx || inspected;
        let fill_ratio = (dir.percent / 45.0).clamp(0.08, 1.0);
        let id = format!("mft-card-{idx}");
        let lift_y = if hovered || inspected { -4.0_f32 } else { 0.0 };

        col()
            .id(id)
            .w(px(width))
            .mt(px(lift_y))
            .cursor_pointer()
            .overflow_hidden()
            .rounded(px(16.))
            .bg(rgb(if inspected {
                if th.dark { 0x2b1b14 } else { 0xfff6f1 }
            } else {
                th.surface
            })
            .opacity(0.97))
            .border_1()
            .border_color(rgb(if inspected || hovered {
                GOLD_BRIGHT
            } else if selected {
                GOLD
            } else {
                th.line
            }))
            .shadow(if inspected || hovered {
                hero_card_shadow()
            } else {
                card_shadow()
            })
            .on_hover(cx.listener(move |this, is_hov, _, cx| {
                if *is_hov {
                    this.hovered_mft_card = Some(idx);
                    if this.state.stage == OverviewStage::MftRing {
                        this.state.selected_mft_dir = idx;
                        if matches!(this.ai_agent.behavior, AiBehavior::MftFreeRoam { .. }) {
                            this.ai_agent.behavior = AiBehavior::MftFreeRoam {
                                focused_dir: Some(idx),
                            };
                        }
                    }
                } else if this.hovered_mft_card == Some(idx) {
                    this.hovered_mft_card = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.state.stage == OverviewStage::Analyzing {
                    return;
                }
                if this.state.selected_mft_dir == idx {
                    this.state.list_category = MFT_DIRS[idx].list_category;
                    this.tab_pill_from = 0.0;
                    this.tab_pill_at = Clock::now();
                    this.state.tab = TopTab::ListView;
                    this.tab_switched_at = Clock::now();
                } else {
                    this.state.selected_mft_dir = idx;
                }
                cx.notify();
            }))
            // AIMRAN hover top illuminated light beam
            .child(
                div()
                    .w_full()
                    .h(px(if hovered || inspected { 3.0 } else { 0.0 }))
                    .bg(rgb(GOLD)),
            )
            .child(
                col()
                    .w_full()
                    .px(px(18.))
                    .py(px(14.))
                    .gap(px(9.))
                    .child(
                        row()
                            .gap(px(12.))
                            .items_start()
                            .child(div().pt(px(2.)).child(self.folder_glyph(34., selected || hovered)))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        row()
                                            .gap(px(8.))
                                            .child(
                                                label(dir.title, 15.5, th.ink)
                                                    .font_weight(FontWeight::BOLD)
                                                    .whitespace_nowrap()
                                                    .truncate(),
                                            )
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
                                    .child(
                                        label(dir.path, 12., th.muted)
                                            .whitespace_nowrap()
                                            .truncate(),
                                    )
                                    .child(
                                        div()
                                            .mt(px(4.))
                                            .child(
                                                mono_bold(dir.size_text, 19., th.ink)
                                                    .whitespace_nowrap(),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .pt(px(22.))
                                    .pl(px(if hovered { 4. } else { 0. }))
                                    .child(icon(
                                        IconName::ChevronRight,
                                        16.,
                                        if hovered { GOLD_BRIGHT } else { 0x9ca3af },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(5.5))
                            .rounded_full()
                            .bg(rgb(if th.dark { 0x262a33 } else { 0xf0eee8 }))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(fill_ratio))
                                    .rounded_full()
                                    .bg(rgb(if selected || hovered { GOLD } else { dir.bar_color })),
                            ),
                    )
                    .when_some(dir.summary_line, |card, summary| {
                        card.child(
                            label(summary, 11.5, th.muted)
                                .whitespace_nowrap()
                                .truncate(),
                        )
                    }),
            )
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

        // Plan A (v13): Zero static bottom CTA! All MFT actions bloom directly from the Sovereign Floating AI Spirit Orb.
        let _ = (cta_top, cta_pos, cta_alpha);
        stage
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
                            .children(rows.into_iter().enumerate().map(|(vis_pos, idx)| {
                                let entry = &LIST_ENTRIES[idx];
                                let checked = self.state.list_checked[idx];
                                let in_ai_plan = ai_done && self.state.is_list_entry_in_plan(entry);
                                let is_ai_target =
                                    self.hovered_list_row.map(|(i, _)| i) == Some(idx);
                                row()
                                    .id(format!("list-entry-{idx}"))
                                    .cursor_pointer()
                                    .min_h(px(56.))
                                    .px(px(20.))
                                    .py(px(8.))
                                    .gap(px(12.))
                                    .border_b_1()
                                    .border_color(rgb(0xf2f1ed))
                                    .bg(rgb(if checked {
                                        0xfff5f0
                                    } else if is_ai_target {
                                        0xfaf7f2
                                    } else {
                                        WHITE
                                    }))
                                    .hover(|s| s.bg(rgb(0xfaf7f2)))
                                    .on_hover(cx.listener(move |this, is_hov, _, cx| {
                                        if *is_hov {
                                            this.hovered_list_row = Some((idx, vis_pos));
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.hovered_list_row = Some((idx, vis_pos));
                                        let will_feed = !this.state.list_checked[idx];
                                        this.state.list_checked[idx] = will_feed;
                                        if will_feed {
                                            let (vw, body_h) = this.last_viewport;
                                            let row_y = (205.0 + vis_pos as f32 * 56.0)
                                                .clamp(160.0, body_h - 66.0);
                                            this.ai_agent.begin_absorb(
                                                (280.0, row_y - 24.0, (vw - 680.0).max(260.0), 48.0),
                                                (290.0, row_y),
                                                1,
                                            );
                                        }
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
    /// Plan C (v16) Panorama Bottom Batch Bar:
    /// Full untruncated Chinese batch name + item count & GB + slim proportional capacity bar
    /// so the user sees the entire disk's cleanup panorama at a single glance!
    fn bottom_batch_nav(&self, cx: &mut Context<Self>) -> Div {
        let cur_slot = self.state.current_slot;
        let max_batch_mb = (0..self.state.batch_count())
            .map(|s| {
                self.state
                    .batch_at(s)
                    .items
                    .iter()
                    .map(|it| it.size_mb)
                    .sum::<u32>()
            })
            .max()
            .unwrap_or(1)
            .max(1);

        row()
            .w_full()
            .h(px(56.))
            .flex_shrink_0()
            .gap(px(10.))
            .children((0..self.state.batch_count()).map(|slot| {
                let spec = self.state.batch_at(slot);
                let active = slot == cur_slot;
                let decision = self.state.batch_decision[slot];
                let remaining = self.state.ring_remaining_indices(slot).len();
                let total = self.state.ring_item_indices(slot).len();
                let batch_mb: u32 = spec.items.iter().map(|it| it.size_mb).sum();
                let (_, planned_mb) = self.state.plan_in_slot(slot);
                let bar_ratio = (batch_mb as f32 / max_batch_mb as f32).clamp(0.12, 1.0);

                let sub_text: String = if decision == BatchDecision::Executed {
                    format!("{total}项 · 已模拟释放")
                } else if planned_mb > 0 && remaining == 0 {
                    format!("已吸纳 {}", DemoState::format_mb(planned_mb))
                } else if planned_mb > 0 {
                    format!(
                        "余 {remaining}/{total}项 · +{}",
                        DemoState::format_mb(planned_mb)
                    )
                } else if remaining == 0 && total > 0 {
                    format!("{total}项 · 已全部保留")
                } else {
                    format!("{total}项 · {}", DemoState::format_mb(batch_mb))
                };

                let th = self.theme();
                let seq_hovered = self.hovered_seq_slot == Some(slot);
                let key_bg = if active {
                    CHARCOAL_PILL
                } else if planned_mb > 0 {
                    0xfff6f1
                } else if remaining == 0 {
                    SOFT_GREEN
                } else {
                    th.surface
                };

                col()
                    .id(format!("nav-batch-{slot}"))
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .mt(px(if seq_hovered && !active { -4. } else { 0. }))
                    .cursor_pointer()
                    .overflow_hidden()
                    .rounded(px(12.))
                    .bg(rgb(key_bg).opacity(if active { 0.99 } else { 0.96 }))
                    .border_1()
                    .border_color(rgb(if active {
                        INK
                    } else if seq_hovered {
                        GOLD_BRIGHT
                    } else if planned_mb > 0 {
                        GOLD_BORDER
                    } else if remaining == 0 {
                        0xb7ead6
                    } else {
                        th.line
                    }))
                    .shadow(if active || seq_hovered {
                        hero_card_shadow()
                    } else {
                        instrument_shadow()
                    })
                    .on_hover(cx.listener(move |this, is_hov, _, cx| {
                        if *is_hov {
                            this.hovered_seq_slot = Some(slot);
                        } else if this.hovered_seq_slot == Some(slot) {
                            this.hovered_seq_slot = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.current_slot != slot {
                            this.state.select_slot(slot);
                            this.trigger_ring_recharge();
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(if active {
                                3.0
                            } else if seq_hovered {
                                2.0
                            } else {
                                0.0
                            }))
                            .bg(rgb(GOLD)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .w_full()
                            .px(px(12.))
                            .py(px(6.))
                            .justify_center()
                            .gap(px(3.))
                            .child(
                                row()
                                    .w_full()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(6.5))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(if active {
                                                GOLD_BRIGHT
                                            } else if planned_mb > 0 {
                                                GOLD
                                            } else if remaining == 0 && total > 0 {
                                                GREEN
                                            } else {
                                                0xc9c6be
                                            })),
                                    )
                                    .child(
                                        mono_bold(
                                            format!("{:02}", slot + 1),
                                            11.,
                                            if active {
                                                GOLD_BRIGHT
                                            } else if planned_mb > 0 {
                                                GOLD_TEXT
                                            } else if remaining == 0 {
                                                GREEN
                                            } else {
                                                th.muted
                                            },
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .child(
                                        semibold(
                                            spec.short_name,
                                            12.5,
                                            if active { WHITE } else { th.ink },
                                        )
                                        .whitespace_nowrap(),
                                    ),
                            )
                            .child(
                                row()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        mono(
                                            sub_text,
                                            10.5,
                                            if active {
                                                if planned_mb > 0 {
                                                    GOLD_BRIGHT
                                                } else {
                                                    0xd0cec6
                                                }
                                            } else if planned_mb > 0 {
                                                GOLD_TEXT
                                            } else if remaining == 0 {
                                                GREEN
                                            } else {
                                                th.muted
                                            },
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .child(
                                        div()
                                            .w(px(34.))
                                            .h(px(3.5))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(if active { 0x323338 } else { 0xebe9e2 }))
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(bar_ratio))
                                                    .rounded_full()
                                                    .bg(rgb(if remaining == 0 && planned_mb == 0 {
                                                        GREEN
                                                    } else if active || planned_mb > 0 {
                                                        GOLD
                                                    } else {
                                                        0x9ca3af
                                                    })),
                                            ),
                                    ),
                            ),
                    )
            }))
    }

    /// Right-side Precision Decision Card anchored to the 3 o'clock mechanical lock.
    #[allow(dead_code)]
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
        let th = self.theme();
        let item = &spec.items[item_idx];
        let is_protected = item.role.is_protected();
        let (dot_col, badge_text) = Self::dial_status_badge(spec, item);
        let share = (item.size_mb as f32 / batch_total_mb.max(1.0)).clamp(0.08, 1.0);
        let lit_leds = ((share * 12.0).round() as usize).clamp(2, 12);
        let swap_t = (self.card_swap_at.elapsed().as_secs_f32() / CARD_SWAP_SECS).clamp(0., 1.);
        let swap_alpha = smoothstep(swap_t);
        let swap_dy = (1. - ease_out_quint(swap_t)) * 10.;

        let top_bar_col = if is_protected { GREEN } else { GOLD };
        let spotlight_cursor = self.card_cursor_local;
        let spot_col = if is_protected { GREEN } else { GOLD_BRIGHT };
        let dark_mode = th.dark;
        let clean_sheen_t = Self::sheen_progress(self.clean_btn_sheen_at);
        let clean_hovered = self.hover_intent == HoverIntent::Clean;

        let mut card = col()
            .relative()
            .w_full()
            .mt(px(swap_dy))
            .opacity(swap_alpha)
            .overflow_hidden()
            .rounded(px(18.))
            .bg(rgb(th.surface).opacity(0.99))
            .border_1()
            .border_color(rgb(if spotlight_cursor.is_some() {
                if is_protected { GREEN } else { GOLD_BORDER }
            } else {
                th.line
            }))
            .shadow(hero_card_shadow())
            // AIMRAN Cursor-Following Radial Spotlight across the card surface!
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        canvas_art::paint_card_spotlight(
                            window,
                            bounds,
                            spotlight_cursor,
                            spot_col,
                            dark_mode,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            // Crisp 3.5px brand-orange (or emerald-protected) top accent rail
            .child(div().relative().w_full().h(px(3.5)).bg(rgb(top_bar_col)));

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
                            th.muted,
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
                        label(item.name, 20., th.ink)
                            .font_weight(FontWeight::BOLD)
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate(),
                    ),
            )
            // Row 3: Crisp Cascadia Mono real path
            .child(
                mono(item.dir, 12.2, if th.dark { 0x9b9ca6 } else { 0x4b4a45 })
                    .w_full()
                    .whitespace_nowrap()
                    .truncate(),
            )
            // Row 4: MASSIVE Rolling Mechanical Capacity Readout + 12-Segment Orange LED Scale Bar
            .child(
                col()
                    .gap(px(9.))
                    .child(
                        mono_bold(
                            DemoState::format_mb(self.displayed_card_mb(item.size_mb)),
                            32.,
                            th.ink,
                        )
                        .whitespace_nowrap(),
                    )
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
                                    } else if th.dark {
                                        0x262a33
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
                        .bg(rgb(th.surface_sub))
                        .border_1()
                        .border_color(rgb(th.line))
                        .items_center()
                        .child(mono(left_ver, 11.5, th.muted).whitespace_nowrap())
                        .child(div().flex_1().h(px(1.5)).bg(rgb(GOLD).opacity(0.75)))
                        .child(icon(IconName::ArrowRight, 12., GOLD))
                        .child(
                            row()
                                .gap(px(5.))
                                .px(px(9.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(rgb(if th.dark { 0x0d0e11 } else { INK }))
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
                            .bg(rgb(if th.dark { 0x152721 } else { 0xf3faf7 }))
                            .border_1()
                            .border_color(rgb(if th.dark { 0x225c49 } else { 0xd2ebe0 }))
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
                                            .bg(rgb(if th.dark { 0x0d0e11 } else { INK }))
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
                                    if th.dark { 0x89d6bc } else { 0x355c4d },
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
                        .bg(rgb(th.surface_sub))
                        .border_1()
                        .border_color(rgb(th.line))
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
                                        mono(
                                            format!("{} {}%", s.label, s.percent),
                                            10.5,
                                            if th.dark { 0xbdbcb6 } else { 0x454440 },
                                        )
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
                                .bg(rgb(if th.dark { 0x0d0e11 } else { INK }))
                                .child(div().size(px(5.5)).rounded_full().bg(rgb(GOLD)))
                                .child(mono_bold("UNLINKED", 10., WHITE).whitespace_nowrap()),
                        )
                        .children(item.evidence_tags.iter().map(|tag| {
                            row()
                                .gap(px(4.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(5.))
                                .bg(rgb(if th.dark { 0x152721 } else { SOFT_GREEN }))
                                .child(icon(IconName::ShieldCheck, 11.5, GREEN))
                                .child(semibold(*tag, 11., GREEN).whitespace_nowrap())
                        })),
                );
            }
            _ => {}
        }

        // Row 5: Clean Warm-Gray (or Dark Titanium) AI Evidence Box + v15「✦ 问问灵核」One-Click Q&A!
        let qa_pairs = Self::ask_orb_qa(spec, item);
        let ask_open = self.ask_orb_open;
        let ask_sel = self.ask_orb_selected;
        body = body.child(
            col()
                .w_full()
                .px(px(14.))
                .py(px(11.))
                .gap(px(6.))
                .rounded(px(11.))
                .bg(rgb(if is_protected {
                    if th.dark { 0x152721 } else { 0xf2faf6 }
                } else {
                    th.surface_sub
                }))
                .child(
                    label(item.reason, 12.8, if th.dark { 0xe5e4de } else { 0x2f2e2b })
                        .line_height(px(19.5)),
                )
                .child(
                    row()
                        .justify_between()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            label(
                                format!("{} · 修改于 {}", item.evidence_detail, item.modified),
                                11.,
                                th.muted,
                            )
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate(),
                        )
                        .child(
                            row()
                                .id("card-ask-orb-toggle")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .gap(px(4.))
                                .px(px(8.))
                                .py(px(2.5))
                                .rounded_full()
                                .bg(rgb(if ask_open {
                                    GOLD
                                } else if th.dark {
                                    0x2b1b14
                                } else {
                                    GOLD_SOFT
                                }))
                                .border_1()
                                .border_color(rgb(if ask_open { GOLD } else { GOLD_BORDER }))
                                .hover(|s| s.border_color(rgb(GOLD)))
                                .child(icon(
                                    IconName::Sparkles,
                                    11.,
                                    if ask_open { WHITE } else { GOLD_BRIGHT },
                                ))
                                .child(
                                    semibold(
                                        if ask_open { "收起追问" } else { "问问灵核" },
                                        10.8,
                                        if ask_open {
                                            WHITE
                                        } else if th.dark {
                                            GOLD_BRIGHT
                                        } else {
                                            GOLD_TEXT
                                        },
                                    )
                                    .whitespace_nowrap(),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ask_orb_open = !this.ask_orb_open;
                                    if !this.ask_orb_open {
                                        this.ask_orb_selected = None;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .when(ask_open, |c| {
                    c.child(
                        col()
                            .pt(px(4.))
                            .gap(px(6.))
                            .border_t_1()
                            .border_color(rgb(th.line))
                            .child(row().gap(px(6.)).flex_wrap().children(
                                qa_pairs.iter().enumerate().map(|(qi, (q_text, _))| {
                                    let active_q = ask_sel.map(|(i, _)| i) == Some(qi);
                                    row()
                                        .id(format!("ask-orb-q-{qi}"))
                                        .cursor_pointer()
                                        .px(px(9.))
                                        .py(px(4.))
                                        .rounded_full()
                                        .bg(rgb(if active_q {
                                            GOLD
                                        } else {
                                            th.surface
                                        }))
                                        .border_1()
                                        .border_color(rgb(if active_q { GOLD } else { th.line }))
                                        .hover(|s| s.border_color(rgb(GOLD)))
                                        .child(
                                            semibold(
                                                *q_text,
                                                11.,
                                                if active_q { WHITE } else { th.ink },
                                            )
                                            .whitespace_nowrap(),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ask_orb_selected = Some((qi, Clock::now()));
                                            this.ai_agent.begin_thinking();
                                            cx.notify();
                                        }))
                                }),
                            ))
                            .when_some(ask_sel, |col_a, (qi, asked_at)| {
                                let ready = asked_at.elapsed().as_secs_f32() >= THINK_ANIM_SECS;
                                col_a.child(
                                    row()
                                        .w_full()
                                        .items_start()
                                        .gap(px(6.))
                                        .px(px(10.))
                                        .py(px(7.))
                                        .rounded(px(8.))
                                        .bg(rgb(if th.dark { 0x261a14 } else { 0xfff6f1 }))
                                        .border_1()
                                        .border_color(rgb(if th.dark { 0x6b2f16 } else { GOLD_BORDER }))
                                        .child(
                                            div()
                                                .pt(px(2.))
                                                .child(icon(IconName::Sparkles, 12., GOLD_BRIGHT)),
                                        )
                                        .child(
                                            label(
                                                if ready {
                                                    qa_pairs[qi].1.clone()
                                                } else {
                                                    "灵核正在核对目录依据...".into()
                                                },
                                                11.5,
                                                th.ink,
                                            )
                                            .flex_1()
                                            .min_w_0()
                                            .line_height(px(16.5)),
                                        ),
                                )
                            }),
                    )
                }),
        );

        // Row 6: Tactile Hardware Decision Keys (Hover Pre-Cock + Keycap Legends!)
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
                        .on_hover(cx.listener(|this, hovered, _, cx| {
                            this.hover_intent = if *hovered {
                                HoverIntent::Keep
                            } else {
                                HoverIntent::None
                            };
                            cx.notify();
                        }))
                        .child(icon(IconName::ShieldCheck, 16., WHITE))
                        .child(
                            semibold("确认保留此项（AI 已保护）", 14.2, WHITE)
                                .font_weight(FontWeight::BOLD)
                                .whitespace_nowrap(),
                        )
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(4.))
                                .bg(rgb(0x000000).opacity(0.22))
                                .child(mono_bold("← / Enter", 10., WHITE).whitespace_nowrap()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_keep_item(slot, item_idx);
                            cx.notify();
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
                        .w(px(148.))
                        .h(px(46.))
                        .cursor_pointer()
                        .justify_center()
                        .gap(px(6.))
                        .rounded(px(11.))
                        .bg(rgb(th.surface_muted))
                        .border_1()
                        .border_color(rgb(th.line))
                        .hover(|s| {
                            s.bg(rgb(if th.dark { 0x152721 } else { SOFT_GREEN }))
                                .border_color(rgb(GREEN))
                        })
                        .on_hover(cx.listener(|this, hovered, _, cx| {
                            this.hover_intent = if *hovered {
                                HoverIntent::Keep
                            } else {
                                HoverIntent::None
                            };
                            cx.notify();
                        }))
                        .child(
                            div()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(rgb(if th.dark { 0x2d313b } else { 0xe5e3dc }))
                                .child(mono_bold("←", 10., th.muted)),
                        )
                        .child(semibold("保留此项", 14., th.ink).whitespace_nowrap())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_keep_item(slot, item_idx);
                            cx.notify();
                        })),
                )
                .child(
                    row()
                        .id("dial-btn-clean")
                        .relative()
                        .overflow_hidden()
                        .flex_1()
                        .h(px(46.))
                        .mt(px(if clean_hovered { -2. } else { 0. }))
                        .cursor_pointer()
                        .justify_center()
                        .gap(px(7.))
                        .rounded(px(11.))
                        .bg(rgb(GOLD))
                        .border_1()
                        .border_color(rgb(0xff6b2b))
                        .shadow(keycap_shadow())
                        .hover(|s| s.bg(rgb(GOLD_HOVER)))
                        .on_hover(cx.listener(|this, hovered, _, cx| {
                            this.hover_intent = if *hovered {
                                HoverIntent::Clean
                            } else {
                                HoverIntent::None
                            };
                            this.clean_btn_sheen_at = if *hovered { Some(Clock::now()) } else { None };
                            cx.notify();
                        }))
                        // AIMRAN Diagonal Metallic Sheen Sweep on hover!
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    canvas_art::paint_button_sheen(window, bounds, clean_sheen_t);
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(
                            semibold(format!("加入清理 · {}", item.size_text), 14.2, WHITE)
                                .font_weight(FontWeight::BOLD)
                                .whitespace_nowrap(),
                        )
                        .child(
                            div()
                                .ml(px(if clean_hovered { 4. } else { 0. }))
                                .px(px(5.5))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(rgb(0x000000).opacity(0.22))
                                .child(mono_bold("→", 10., WHITE)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_clean_item(slot, item_idx);
                            cx.notify();
                        })),
                )
        };

        card = card.child(body.child(actions));
        card
    }

    /// Scene 2 (v10): Rotating Mechanical Batch Dial Ring (fixed 3 o'clock lock, recessed empty chambers,
    /// 0.48s radar slice, wheel scroll) + Optical Inspection Deck (right) + Hardware LED Sequencer.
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
        let done_ratio = consumed_count as f32 / total_items as f32;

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

        let dial_rot = if let Some(mt) = morph_t {
            let target = active_item_idx
                .map(|idx| self.target_dial_rotation_for(slot, idx))
                .unwrap_or(0.0);
            target - (1.0 - smoothstep(((mt - 0.48) / 0.52).clamp(0., 1.))) * 38.0
        } else {
            self.current_dial_rotation()
        };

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
        let radar_t = if let Some(mt) = morph_t {
            (mt > 0.52).then_some(((mt - 0.52) / 0.48).clamp(0., 1.))
        } else {
            let e = self.radar_slice_at.elapsed().as_secs_f32();
            (e < RADAR_SLICE_SECS).then_some((e / RADAR_SLICE_SECS).clamp(0., 1.))
        };
        let cleared_pulse_t = self.cleared_pulse_at.and_then(|t0| {
            let e = t0.elapsed().as_secs_f32();
            (e < CLEARED_PULSE_SECS).then_some((e / CLEARED_PULSE_SECS).clamp(0., 1.))
        });
        let signal_phase = (self.opened_at.elapsed().as_secs_f32() * 0.62).fract();

        let hov_lift_t = ease_out_cubic(
            (self.hovered_sector_since.elapsed().as_secs_f32() / 0.18).clamp(0., 1.),
        );
        let sectors_draw: Vec<DialSectorDraw> = ring_items
            .iter()
            .enumerate()
            .map(|(pos, &item_idx)| DialSectorDraw {
                a0: spans[pos].0,
                a1: spans[pos].1,
                resolved: self.state.is_ring_item_resolved(slot, item_idx),
                cleaned: self.state.is_ring_item_in_plan(slot, item_idx),
                focused: active_item_idx == Some(item_idx),
                hover_lift: if self.hovered_sector == Some(item_idx)
                    && active_item_idx != Some(item_idx)
                {
                    hov_lift_t
                } else {
                    0.0
                },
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
        let rewinding = self.rewinding_sector.map(|(a0, a1, cleaned, started)| {
            DepartingSector {
                a0,
                a1,
                t: (started.elapsed().as_secs_f32() / REWIND_SLICE_SECS).clamp(0., 1.),
                cleaned,
            }
        });
        let adopt_flight = self.adopt_anim.map(|a| {
            (
                (a.started_at.elapsed().as_secs_f32() / ADOPT_FLIGHT_SECS).clamp(0., 1.),
                a.card_count,
            )
        });

        let th = self.theme();
        let geom = AiDialGeometry::for_bounds(Bounds::new(Point::default(), size(px(w), px(h))));
        let cx_f = f32::from(geom.center.x);
        let cy_f = f32::from(geom.center.y);
        let (rem_adopt_count, rem_adopt_mb) = self.state.ring_remaining_adoptable(slot);
        let (total_plan_count, _) = self.state.plan_totals();
        let shown_plan_mb = self.displayed_plan_mb();
        let (slot_plan_count, slot_plan_mb) = self.state.plan_in_slot(slot);
        let dark_mode = false;
        let hover_intent = self.hover_intent;
        let light_deg = self.mouse_light_deg;
        let breath_phase = (self.opened_at.elapsed().as_secs_f32() * 0.36).fract();
        let beam_phase = (self.opened_at.elapsed().as_secs_f32() * 0.24).fract();

        let mut root = div()
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            // Hand-spin drag start inside the mechanical dial annulus!
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.state.modal != ModalView::None {
                        return;
                    }
                    let (vw, bh) = this.last_viewport;
                    let g = AiDialGeometry::for_bounds(Bounds::new(
                        Point::default(),
                        size(px(vw), px(bh)),
                    ));
                    let dx = f32::from(ev.position.x) - f32::from(g.center.x);
                    let dy = (f32::from(ev.position.y) - 54.0) - f32::from(g.center.y);
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist >= g.inner_r * 0.85 && dist <= g.outer_r + g.protrude_extra + 24.0 {
                        let cur = this.current_dial_rotation();
                        this.dial_rot_from = cur;
                        this.dial_rot_to = cur;
                        this.coast_vel = 0.0;
                        this.drag_spin = Some(DragSpin {
                            last_angle_deg: dy.atan2(dx).to_degrees(),
                            last_at: Clock::now(),
                            total_moved_deg: 0.0,
                        });
                        cx.notify();
                    }
                }),
            )
            // 1:1 Hand-spin tracking + Hover sector pre-lift + Cursor metallic specular glint!
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.state.modal != ModalView::None {
                    return;
                }
                let (vw, bh) = this.last_viewport;
                let g =
                    AiDialGeometry::for_bounds(Bounds::new(Point::default(), size(px(vw), px(bh))));
                let dx = f32::from(ev.position.x) - f32::from(g.center.x);
                let dy = (f32::from(ev.position.y) - 54.0) - f32::from(g.center.y);
                let deg = dy.atan2(dx).to_degrees();
                this.mouse_light_deg = deg;

                if let Some(mut drag) = this.drag_spin {
                    let now = Clock::now();
                    let dt = now.duration_since(drag.last_at).as_secs_f32().max(0.004);
                    let delta = ((deg - drag.last_angle_deg + 540.0).rem_euclid(360.0)) - 180.0;
                    let next_rot = this.dial_rot_to + delta;
                    this.dial_rot_from = next_rot;
                    this.dial_rot_to = next_rot;
                    drag.last_angle_deg = deg;
                    drag.last_at = now;
                    drag.total_moved_deg += delta.abs();
                    this.drag_spin = Some(drag);
                    let inst_vel = (delta / dt).clamp(-560.0, 560.0);
                    this.coast_vel = this.coast_vel * 0.45 + inst_vel * 0.55;
                    this.coast_last_at = now;
                    this.sync_focus_during_spin(next_rot);
                    cx.notify();
                } else {
                    let dist = (dx * dx + dy * dy).sqrt();
                    let prev_hov = this.hovered_sector;
                    let mut next_hov = None;
                    if dist >= g.inner_r && dist <= g.outer_r + 14.0 {
                        let slot = this.state.current_slot;
                        let rot = this.current_dial_rotation();
                        let local_deg = ((deg - rot + 90.0).rem_euclid(360.0)) - 90.0;
                        let spec = this.state.batch_at(slot);
                        let ring_items = this.state.ring_item_indices(slot);
                        let sizes: Vec<u32> =
                            ring_items.iter().map(|&idx| spec.items[idx].size_mb).collect();
                        let spans = canvas_art::compute_dial_sectors(&sizes);
                        for (pos, &item_idx) in ring_items.iter().enumerate() {
                            if !this.state.is_ring_item_resolved(slot, item_idx)
                                && local_deg >= spans[pos].0
                                && local_deg <= spans[pos].1
                            {
                                next_hov = Some(item_idx);
                                break;
                            }
                        }
                    }
                    if next_hov != prev_hov {
                        this.hovered_sector = next_hov;
                        this.hovered_sector_since = Clock::now();
                        cx.notify();
                    }
                    // Track cursor inside the Right Decision Card for AIMRAN Radial Spotlight!
                    let card_top_ref = (f32::from(g.center.y) - 182.).clamp(52., (bh - 454.).max(52.));
                    let mx = f32::from(ev.position.x);
                    let my = f32::from(ev.position.y) - 54.0;
                    let inside_card = mx >= g.card_left - 20.0
                        && mx <= g.card_left + g.card_w + 20.0
                        && my >= card_top_ref - 10.0
                        && my <= card_top_ref + 430.0;
                    let next_spot = inside_card.then_some((mx - g.card_left, my - card_top_ref));
                    if next_spot != this.card_cursor_local {
                        this.card_cursor_local = next_spot;
                        cx.notify();
                    }
                }
            }))
            // Release hand-spin -> inertial momentum coast -> magnetic snap into 3 o'clock!
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(drag) = this.drag_spin.take() {
                        if drag.total_moved_deg > 4.0 {
                            if this.coast_vel.abs() < 32.0 {
                                this.coast_vel = 0.0;
                                let slot = this.state.current_slot;
                                let rot = this.current_dial_rotation();
                                if let Some(nearest) =
                                    this.nearest_remaining_at_3_oclock(slot, rot)
                                {
                                    this.state.set_focus(nearest);
                                    this.spin_dial_to(slot, nearest, false);
                                    let mb = this.state.batch_at(slot).items[nearest].size_mb;
                                    this.sync_card_mb_anim(mb);
                                    this.blade_pop_at = Clock::now();
                                }
                            } else {
                                this.coast_last_at = Clock::now();
                            }
                        } else {
                            this.coast_vel = 0.0;
                        }
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                if this.state.modal != ModalView::None {
                    return;
                }
                let dy = match ev.delta {
                    ScrollDelta::Pixels(pt) => f32::from(pt.y),
                    ScrollDelta::Lines(pt) => pt.y * 24.0,
                };
                if dy.abs() > 1.0 && this.last_wheel_at.elapsed().as_secs_f32() >= WHEEL_DEBOUNCE_SECS
                {
                    let step = if dy < 0.0 { 1 } else { -1 };
                    if let Some(next_idx) = this.state.step_ring_focus(step) {
                        let now = Clock::now();
                        let slot = this.state.current_slot;
                        let next_mb = this.state.batch_at(slot).items[next_idx].size_mb;
                        this.last_wheel_at = now;
                        this.coast_vel = 0.0;
                        this.spin_dial_to(slot, next_idx, false);
                        this.sync_card_mb_anim(next_mb);
                        this.blade_pop_at = now;
                        this.card_swap_at = now;
                        cx.notify();
                    }
                }
            }));

        // 1. Living Mechanical Dial Ring Canvas (3 o'clock lock, recessed empty wells, radar slice, pulse, dark titanium)
        let sectors_for_paint = sectors_draw.clone();
        root = root.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    canvas_art::paint_ai_dial_stage(
                        window,
                        bounds,
                        &sectors_for_paint,
                        dial_rot,
                        blade_pop_t,
                        recharge_t,
                        ring_alpha,
                        conn_draw,
                        radar_t,
                        cleared_pulse_t,
                        signal_phase,
                        done_ratio,
                        dark_mode,
                        hover_intent,
                        light_deg,
                        breath_phase,
                        departing,
                        rewinding,
                        adopt_flight.map(|(t, _)| t),
                        adopt_flight.map(|(_, c)| c).unwrap_or(0),
                    );
                },
            )
            .absolute()
            .size_full(),
        );

        // 2. Clickable Rotating Sector Number Badges (01..05) orbiting with the dial bezel!
        if morph_t.is_none() && recharge_t > 0.65 {
            let label_alpha = smoothstep(((recharge_t - 0.65) / 0.35).clamp(0., 1.));
            for (pos, &item_idx) in ring_items.iter().enumerate() {
                if self.state.is_ring_item_resolved(slot, item_idx) {
                    continue;
                }
                let is_foc = active_item_idx == Some(item_idx);
                let (a0, a1) = spans[pos];
                let mid_deg = (a0 + a1) * 0.5 + dial_rot;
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
                                this.coast_vel = 0.0;
                                this.state.set_focus(item_idx);
                                this.spin_dial_to(slot, item_idx, false);
                                let mb = this.state.batch_at(slot).items[item_idx].size_mb;
                                this.sync_card_mb_anim(mb);
                                this.blade_pop_at = now;
                                this.card_swap_at = now;
                                cx.notify();
                            }
                        }))
                        .child(
                            mono_bold(
                                format!("{:02}", pos + 1),
                                13.,
                                if is_foc { WHITE } else { 0xfaf9f7 },
                            )
                            .opacity(if is_foc { 0.96 } else { 0.85 })
                            .whitespace_nowrap(),
                        ),
                );
            }
        }

        // 2b. Live C: Drive Weight-Relief Pressure Bar + Tactile Control Legend right under the bezel!
        if morph_t.is_none() {
            let plan_gb = shown_plan_mb as f32 / 1000.0;
            let new_free_gb = (DRIVE_FREE_GB + plan_gb).min(DRIVE_TOTAL_GB);
            let used_after_ratio = ((DRIVE_USED_GB - plan_gb).max(0.0) / DRIVE_TOTAL_GB).clamp(0.05, 0.95);
            let reclaim_ratio = (plan_gb / DRIVE_TOTAL_GB).clamp(0.0, 0.90);
            let bar_w = 348.0_f32;
            let bar_top = (cy_f + geom.outer_r + 36.).min(h - 144.);

            root = root.child(
                col()
                    .absolute()
                    .left(px(cx_f - bar_w * 0.5))
                    .top(px(bar_top))
                    .w(px(bar_w))
                    .gap(px(6.))
                    .child(
                        col()
                            .w_full()
                            .px(px(14.))
                            .py(px(10.))
                            .gap(px(6.))
                            .rounded(px(12.))
                            .bg(rgb(th.surface).opacity(0.92))
                            .border_1()
                            .border_color(rgb(th.line))
                            .child(
                                row()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        row()
                                            .gap(px(6.))
                                            .child(icon(IconName::HardDrive, 12.5, GOLD_BRIGHT))
                                            .child(
                                                mono_bold("C: 实时减负", 11., th.ink)
                                                    .whitespace_nowrap(),
                                            ),
                                    )
                                    .child(
                                        mono_bold(
                                            if shown_plan_mb > 0 {
                                                format!(
                                                    "可用 {:.1} → {:.1} GB (+{})",
                                                    DRIVE_FREE_GB,
                                                    new_free_gb,
                                                    DemoState::format_mb(shown_plan_mb)
                                                )
                                            } else {
                                                format!(
                                                    "已用 {:.1} GB · 可用 {:.1} GB",
                                                    DRIVE_USED_GB, DRIVE_FREE_GB
                                                )
                                            },
                                            10.8,
                                            if shown_plan_mb > 0 { GOLD_BRIGHT } else { th.muted },
                                        )
                                        .whitespace_nowrap(),
                                    ),
                            )
                            .child(
                                row()
                                    .w_full()
                                    .h(px(7.))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .bg(rgb(if th.dark { 0x262a33 } else { 0xebe9e3 }))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(used_after_ratio))
                                            .bg(rgb(if th.dark { 0x565c6b } else { 0x3b3e44 })),
                                    )
                                    .when(reclaim_ratio > 0.001, |r| {
                                        r.child(
                                            div()
                                                .h_full()
                                                .w(relative(reclaim_ratio.max(0.025)))
                                                .bg(rgb(GOLD_BRIGHT)),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .justify_center()
                            .opacity(0.76)
                            .child(
                                mono(
                                    "拖拽/滚轮转表盘 · ←保留  →清理  Z撤销",
                                    10.4,
                                    th.muted,
                                )
                                .whitespace_nowrap(),
                            ),
                    ),
            );
        }

        // 3. Sculpted Center Dial Face Readout (with live rolling capacity!)
        let center_box = geom.inner_r * 1.76;
        let center_content: Div = if let Some(item_idx) = active_item_idx {
            let item = &spec.items[item_idx];
            let shown_mb = self.displayed_card_mb(item.size_mb);
            let top_caption = if consumed_count == 0 {
                format!(
                    "BATCH {:02} / {:02} · {}",
                    slot + 1,
                    self.state.batch_count(),
                    spec.short_name
                )
            } else {
                format!(
                    "BATCH {:02} / {:02} · 剩余 {} / {} 项",
                    slot + 1,
                    self.state.batch_count(),
                    remaining.len(),
                    total_items
                )
            };

            col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .child(mono(top_caption, 11.2, th.muted).whitespace_nowrap())
                .child(
                    mono_bold(DemoState::format_mb(shown_mb), 33., th.ink)
                        .whitespace_nowrap(),
                )
                .when(consumed_count == 0, |c| {
                    c.child(
                        label(
                            format!("3 点钟卡位 · 第 {} / {} 项", active_pos + 1, total_items),
                            12.5,
                            th.muted,
                        )
                        .whitespace_nowrap(),
                    )
                })
                .when(consumed_count > 0, |c| {
                    c.child(
                        label(
                            if remaining.len() == 1 {
                                format!("已退膛 {consumed_count} 项 · 最后 1 项清零")
                            } else {
                                format!("已退膛 {consumed_count} / {total_items} 项")
                            },
                            11.8,
                            th.muted,
                        )
                        .whitespace_nowrap(),
                    )
                })
        } else {
            // Ring completely emptied! Celebratory cleared dial state
            col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(icon(IconName::CircleCheckBig, 28., GREEN))
                .child(label("本批已清零", 18.5, th.ink).font_weight(FontWeight::BOLD))
                .child(
                    mono_bold(
                        if slot_plan_count > 0 {
                            format!("+{}", DemoState::format_mb(slot_plan_mb))
                        } else {
                            "全部安全保留".into()
                        },
                        14.,
                        if slot_plan_count > 0 { GOLD_BRIGHT } else { GREEN },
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

        // 4. Plan C (v16) Right 64% Stage — Living 2-Column Fluid Card Wall!
        //    Every item in the batch is visible simultaneously (zero blind boxes, zero keyhole flipping),
        //    synced 1:1 with the left Compact Radar Dial & Roaming Floating AI Spirit Orb!
        let (whisper_text, whisper_green, _streak_hot) =
            self.current_ai_whisper(slot, active_item_idx);
        let whisper_col = if whisper_green { GREEN } else { GOLD };
        let adopt_sheen_t = Self::sheen_progress(self.adopt_all_sheen_at);
        let master_sheen_t = Self::sheen_progress(self.master_cta_sheen_at);
        let wall_h = (h - 102.).max(380.);
        let batch_sum_mb: u32 = sizes.iter().copied().sum();
        let next_slot = self.state.next_undecided_slot(slot);
        let wall_col_gap = 12.0_f32;
        let wall_col_w = ((geom.card_w - wall_col_gap) * 0.5).max(220.0);

        let mut wall_panel = col()
            .w(px(geom.card_w))
            .h(px(wall_h))
            .gap(px(10.))
            // Top Batch Panorama Header + Instant Chain-Swallow & Quick-Keep-All Bar
            .child(
                col()
                    .relative()
                    .w_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .px(px(16.))
                    .py(px(12.))
                    .gap(px(8.))
                    .rounded(px(16.))
                    .bg(rgb(WHITE).opacity(0.97))
                    .border_1()
                    .border_color(rgb(if whisper_green { 0xb7ead6 } else { GOLD_BORDER }))
                    .shadow(instrument_shadow())
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                canvas_art::paint_border_beam(
                                    window,
                                    bounds,
                                    beam_phase,
                                    16.0,
                                    whisper_col,
                                    0.82,
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(
                        row()
                            .relative()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .items_center()
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgb(CHARCOAL_PILL))
                                            .child(mono_bold(
                                                format!("BATCH {:02}", slot + 1),
                                                10.5,
                                                GOLD_BRIGHT,
                                            )),
                                    )
                                    .child(bold(spec.short_name, 16.5))
                                    .child(
                                        div()
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .bg(rgb(0xf4f2ec))
                                            .child(mono_bold(
                                                format!(
                                                    "共 {} 项 · {}",
                                                    total_items,
                                                    DemoState::format_mb(batch_sum_mb)
                                                ),
                                                11.,
                                                INK,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .bg(rgb(if spec.requires_explicit_selection() {
                                                0xf4f2ec
                                            } else {
                                                GOLD_SOFT
                                            }))
                                            .child(semibold(
                                                spec.risk_tier.label(),
                                                10.5,
                                                if spec.requires_explicit_selection() {
                                                    MUTED
                                                } else {
                                                    GOLD_TEXT
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                row()
                                    .gap(px(8.))
                                    .items_center()
                                    .when(!remaining.is_empty(), |r| {
                                        r.child(
                                            row()
                                                .id("wall-btn-keep-all")
                                                .cursor_pointer()
                                                .h(px(32.))
                                                .px(px(11.))
                                                .rounded(px(9.))
                                                .bg(rgb(0xf4f2ec))
                                                .border_1()
                                                .border_color(rgb(LINE))
                                                .hover(|s| s.border_color(rgb(GREEN)))
                                                .child(
                                                    semibold("本批全保留", 11.8, INK)
                                                        .whitespace_nowrap(),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let kept =
                                                        this.state.keep_all_remaining_ring_batch();
                                                    if kept > 0 {
                                                        let now = Clock::now();
                                                        this.cleared_pulse_at = Some(now);
                                                        this.ai_agent.mood = AiMood::ShieldEmerald;
                                                        this.ai_agent.scan_pulse_at = Some(now);
                                                        this.ai_whisper_note = Some((
                                                            format!(
                                                                "已将本批剩余 {kept} 项全部安全保留，随时可点「重选」恢复"
                                                            ),
                                                            true,
                                                            now,
                                                        ));
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                    })
                                    .when(rem_adopt_count >= 2, |r| {
                                        r.child(
                                            row()
                                                .id("wall-btn-chain-swallow")
                                                .relative()
                                                .overflow_hidden()
                                                .cursor_pointer()
                                                .h(px(32.))
                                                .px(px(13.))
                                                .gap(px(6.))
                                                .rounded(px(9.))
                                                .bg(rgb(GOLD))
                                                .shadow(keycap_shadow())
                                                .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                                .on_hover(cx.listener(|this, is_hov, _, cx| {
                                                    this.adopt_all_sheen_at = if *is_hov {
                                                        Some(Clock::now())
                                                    } else {
                                                        None
                                                    };
                                                    cx.notify();
                                                }))
                                                .child(
                                                    canvas(
                                                        |_, _, _| (),
                                                        move |bounds, _, window, _| {
                                                            canvas_art::paint_button_sheen(
                                                                window,
                                                                bounds,
                                                                adopt_sheen_t,
                                                            );
                                                        },
                                                    )
                                                    .absolute()
                                                    .size_full(),
                                                )
                                                .child(icon(IconName::Sparkles, 13.5, WHITE))
                                                .child(
                                                    semibold(
                                                        format!(
                                                            "灵核连环吸纳 ({rem_adopt_count}项 · {})",
                                                            DemoState::format_mb(rem_adopt_mb)
                                                        ),
                                                        11.8,
                                                        WHITE,
                                                    )
                                                    .whitespace_nowrap(),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.begin_chain_swallow(slot);
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        row()
                            .relative()
                            .w_full()
                            .gap(px(7.))
                            .items_center()
                            .child(icon(
                                if whisper_green {
                                    IconName::ShieldCheck
                                } else {
                                    IconName::Sparkles
                                },
                                13.5,
                                if whisper_green { GREEN } else { GOLD_BRIGHT },
                            ))
                            .child(
                                label(whisper_text, 11.8, MUTED)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            ),
                    ),
            );

        // Optional Batch-Cleared Celebratory Strip right above the settled grid
        if remaining.is_empty() {
            wall_panel = wall_panel.child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(16.))
                    .py(px(12.))
                    .gap(px(12.))
                    .items_center()
                    .rounded(px(14.))
                    .bg(rgb(if next_slot.is_none() && total_plan_count > 0 {
                        0xfff6f1
                    } else {
                        SOFT_GREEN
                    }))
                    .border_1()
                    .border_color(rgb(if next_slot.is_none() && total_plan_count > 0 {
                        GOLD
                    } else {
                        0xa7e3cb
                    }))
                    .child(icon(IconName::CircleCheckBig, 20., GREEN))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(bold(
                                if next_slot.is_none() && total_plan_count > 0 {
                                    format!(
                                        "全部 5 批整理完毕 · 已吸纳 {total_plan_count} 项（{}）",
                                        DemoState::format_mb(shown_plan_mb)
                                    )
                                } else {
                                    format!(
                                        "{} · 本圈已清零（吸纳 {} 项 · {}）",
                                        spec.short_name,
                                        slot_plan_count,
                                        DemoState::format_mb(slot_plan_mb)
                                    )
                                },
                                13.5,
                            ))
                            .child(label(
                                "下方任意卡片仍可点「吐出 / 重选」随时反悔，完全由你掌控。",
                                11.2,
                                MUTED,
                            )),
                    )
                    .when_some(next_slot, |r, ns| {
                        r.child(
                            row()
                                .id("wall-btn-next-batch")
                                .cursor_pointer()
                                .h(px(34.))
                                .px(px(14.))
                                .rounded(px(10.))
                                .bg(rgb(GOLD))
                                .shadow(keycap_shadow())
                                .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                .child(
                                    semibold(
                                        format!("下一批 · {} →", self.state.batch_at(ns).short_name),
                                        12.5,
                                        WHITE,
                                    )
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
                                .id("wall-btn-master-release")
                                .relative()
                                .overflow_hidden()
                                .cursor_pointer()
                                .h(px(36.))
                                .px(px(16.))
                                .gap(px(6.))
                                .rounded(px(10.))
                                .bg(rgb(GOLD))
                                .shadow(keycap_shadow())
                                .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                .on_hover(cx.listener(|this, is_hov, _, cx| {
                                    this.master_cta_sheen_at =
                                        if *is_hov { Some(Clock::now()) } else { None };
                                    cx.notify();
                                }))
                                .child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, _, window, _| {
                                            canvas_art::paint_button_sheen(
                                                window,
                                                bounds,
                                                master_sheen_t,
                                            );
                                        },
                                    )
                                    .absolute()
                                    .size_full(),
                                )
                                .child(icon(IconName::Sparkles, 14., WHITE))
                                .child(
                                    semibold(
                                        format!(
                                            "启动中央能量环释放 +{} →",
                                            DemoState::format_mb(shown_plan_mb)
                                        ),
                                        12.5,
                                        WHITE,
                                    )
                                    .whitespace_nowrap(),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.state.start_master_release() {
                                        this.master_done_pulse_at = None;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }

        // Optional Inline Expanded Deep Evidence + 「问问灵核」 Drawer for an inspected card!
        if let Some(insp_idx) = self.wall_inspected_item
            && let Some(insp_item) = spec.items.get(insp_idx)
        {
            let qa_pairs = Self::ask_orb_qa(spec, insp_item);
            let sel_qa = self.ask_orb_selected.map(|(qi, _)| qi);
            wall_panel = wall_panel.child(
                col()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(16.))
                    .py(px(12.))
                    .gap(px(8.))
                    .rounded(px(14.))
                    .bg(rgb(0xfffaf6))
                    .border_1()
                    .border_color(rgb(GOLD_BORDER))
                    .shadow(instrument_shadow())
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                row()
                                    .gap(px(8.))
                                    .items_center()
                                    .child(icon(IconName::Sparkles, 14., GOLD))
                                    .child(bold(format!("灵核深度研判 · {}", insp_item.name), 13.5))
                                    .child(mono(insp_item.dir, 11., MUTED).truncate()),
                            )
                            .child(
                                div()
                                    .id("wall-inspect-close")
                                    .cursor_pointer()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(rgb(0xf4f2ec))
                                    .child(label("收起 ×", 11., MUTED))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.wall_inspected_item = None;
                                        this.reset_ask_orb();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(label(
                        format!("{}  {}", insp_item.reason, insp_item.evidence_detail),
                        12.,
                        INK,
                    ))
                    .child(
                        row()
                            .w_full()
                            .gap(px(8.))
                            .children(qa_pairs.iter().enumerate().map(|(qi, (q, _))| {
                                let active_q = sel_qa == Some(qi);
                                row()
                                    .id(format!("wall-qa-{qi}"))
                                    .cursor_pointer()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded_full()
                                    .bg(rgb(if active_q { GOLD } else { WHITE }))
                                    .border_1()
                                    .border_color(rgb(if active_q { GOLD } else { GOLD_BORDER }))
                                    .child(semibold(
                                        *q,
                                        11.2,
                                        if active_q { WHITE } else { GOLD_TEXT },
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ask_orb_selected = Some((qi, Clock::now()));
                                        this.ai_agent.begin_thinking();
                                        cx.notify();
                                    }))
                            })),
                    )
                    .when_some(sel_qa, |c, qi| {
                        c.child(
                            div()
                                .w_full()
                                .px(px(11.))
                                .py(px(8.))
                                .rounded(px(10.))
                                .bg(rgb(WHITE))
                                .border_1()
                                .border_color(rgb(LINE))
                                .child(label(qa_pairs[qi].1.clone(), 11.8, INK)),
                        )
                    }),
            );
        }

        // 2-Column Living Fluid Card Wall Grid (ALL items of this batch visible at once!)
        let rows_count = (ring_items.len() + 1) / 2;
        let mut grid_col = col()
            .id("fluid-card-wall-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .gap(px(wall_col_gap))
            .pr(px(4.));

        for r in 0..rows_count {
            let mut row_div = row().w_full().gap(px(wall_col_gap)).items_stretch();
            for c_idx in 0..2 {
                let pos = r * 2 + c_idx;
                let Some(&item_idx) = ring_items.get(pos) else {
                    row_div = row_div.child(div().w(px(wall_col_w)));
                    continue;
                };
                let item = &spec.items[item_idx];
                let resolved = self.state.is_ring_item_resolved(slot, item_idx);
                let in_plan = self.state.is_ring_item_in_plan(slot, item_idx);
                let protected = item.role.is_protected();
                let is_hov = self.hovered_wall_card == Some(item_idx)
                    || self.hovered_sector == Some(item_idx);
                let is_focused = active_item_idx == Some(item_idx) && !resolved;
                let (badge_col, badge_txt) = Self::dial_status_badge(spec, item);
                let share = (item.size_mb as f32 / batch_total_mb).clamp(0.06, 1.0);
                let raw_b = self.state.raw_batch_at(slot);

                let card_bg = if in_plan {
                    0xfff8f4
                } else if resolved {
                    0xf4fbf7
                } else {
                    WHITE
                };
                let border_col = if is_hov && !resolved {
                    GOLD
                } else if in_plan {
                    GOLD_BORDER
                } else if resolved || protected {
                    0xb7ead6
                } else if is_focused {
                    GOLD_BORDER
                } else {
                    LINE
                };

                let card = col()
                    .id(format!("wall-card-{slot}-{item_idx}"))
                    .relative()
                    .w(px(wall_col_w))
                    .min_h(px(156.))
                    .mt(px(if is_hov && !resolved { -3. } else { 0. }))
                    .overflow_hidden()
                    .rounded(px(16.))
                    .bg(rgb(card_bg).opacity(if resolved { 0.84 } else { 0.98 }))
                    .border_1()
                    .border_color(rgb(border_col))
                    .shadow(if is_hov && !resolved {
                        hero_card_shadow()
                    } else if resolved {
                        vec![]
                    } else {
                        card_shadow()
                    })
                    .on_hover(cx.listener(move |this, hov, _, cx| {
                        if *hov {
                            this.hovered_wall_card = Some(item_idx);
                            if !this.state.is_ring_item_resolved(slot, item_idx) {
                                this.state.set_focus(item_idx);
                                this.spin_dial_to(slot, item_idx, false);
                                this.blade_pop_at = Clock::now();
                            }
                        } else if this.hovered_wall_card == Some(item_idx) {
                            this.hovered_wall_card = None;
                        }
                        cx.notify();
                    }))
                    // Top slim accent bar on hovered/focused card
                    .child(
                        div()
                            .w_full()
                            .h(px(if is_hov && !resolved {
                                3.0
                            } else if in_plan {
                                2.5
                            } else if protected || resolved {
                                2.5
                            } else {
                                0.0
                            }))
                            .bg(rgb(if protected || (resolved && !in_plan) {
                                GREEN
                            } else {
                                GOLD
                            })),
                    )
                    .child(
                        col()
                            .flex_1()
                            .w_full()
                            .p(px(14.))
                            .gap(px(8.))
                            // Row 1: Index + Icon + Name + Huge Size
                            .child(
                                row()
                                    .w_full()
                                    .gap(px(9.))
                                    .items_center()
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgb(if is_hov && !resolved {
                                                GOLD
                                            } else if in_plan {
                                                GOLD_SOFT
                                            } else if resolved || protected {
                                                SOFT_GREEN
                                            } else {
                                                0xf4f2ec
                                            }))
                                            .child(mono_bold(
                                                format!("{:02}", pos + 1),
                                                10.5,
                                                if is_hov && !resolved {
                                                    WHITE
                                                } else if in_plan {
                                                    GOLD_TEXT
                                                } else if resolved || protected {
                                                    GREEN
                                                } else {
                                                    MUTED
                                                },
                                            )),
                                    )
                                    .child(self.item_visual(item.visual, 26.))
                                    .child(
                                        col()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.))
                                            .child(
                                                bold(item.name, 14.)
                                                    .truncate(),
                                            )
                                            .child(
                                                label(item.subtitle, 11., MUTED)
                                                    .truncate(),
                                            ),
                                    )
                                    .child(
                                        col()
                                            .items_end()
                                            .flex_shrink_0()
                                            .gap(px(1.))
                                            .child(
                                                mono_bold(
                                                    item.size_text,
                                                    15.5,
                                                    if in_plan {
                                                        GOLD_TEXT
                                                    } else if resolved {
                                                        MUTED
                                                    } else {
                                                        INK
                                                    },
                                                )
                                                .whitespace_nowrap(),
                                            )
                                            .child(
                                                semibold(badge_txt, 9.8, badge_col)
                                                    .whitespace_nowrap(),
                                            ),
                                    ),
                            )
                            // Row 2: Proportion bar + concise 1-line AI verdict
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(rgb(0xf0eee8))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(share))
                                            .rounded_full()
                                            .bg(rgb(if protected || (resolved && !in_plan) {
                                                GREEN
                                            } else if is_hov || in_plan || is_focused {
                                                GOLD
                                            } else {
                                                0x858a94
                                            })),
                                    ),
                            )
                            .child(
                                label(item.reason, 11.5, if resolved { MUTED } else { INK })
                                    .truncate(),
                            )
                            // Row 3: Action Strip (Clean / Keep / Ask-Orb OR Settled Spit-Back / Restore!)
                            .child(if in_plan {
                                row()
                                    .w_full()
                                    .pt(px(2.))
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        row()
                                            .gap(px(5.))
                                            .items_center()
                                            .child(icon(IconName::CircleCheckBig, 13.5, GOLD))
                                            .child(semibold(
                                                "已吸入灵核腹腔",
                                                11.5,
                                                GOLD_TEXT,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id(format!("wall-spit-{slot}-{item_idx}"))
                                            .cursor_pointer()
                                            .px(px(9.))
                                            .py(px(4.))
                                            .rounded(px(7.))
                                            .bg(rgb(WHITE))
                                            .border_1()
                                            .border_color(rgb(GOLD_BORDER))
                                            .hover(|s| s.border_color(rgb(GOLD)))
                                            .child(semibold("吐出重选", 11., GOLD_TEXT))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let (vw, bh) = this.last_viewport;
                                                let g = AiDialGeometry::for_bounds(Bounds::new(
                                                    Point::default(),
                                                    size(px(vw), px(bh)),
                                                ));
                                                let (tx, ty, tw, th) =
                                                    this.wall_card_rect(pos, g, bh);
                                                this.state.remove_planned_item(raw_b, item_idx);
                                                this.state.restore_ring_item(slot, item_idx);
                                                this.sync_plan_counter_anim();
                                                this.ai_agent
                                                    .begin_spit_back((tx + tw * 0.5, ty + th * 0.5));
                                                this.spin_dial_to(slot, item_idx, false);
                                                cx.notify();
                                            })),
                                    )
                            } else if protected {
                                row()
                                    .w_full()
                                    .pt(px(2.))
                                    .gap(px(6.))
                                    .items_center()
                                    .child(icon(IconName::ShieldCheck, 14., GREEN))
                                    .child(semibold(
                                        "个人数据/原件已自动锁入护盾 · 绝不清理",
                                        11.2,
                                        GREEN,
                                    ))
                            } else if resolved {
                                row()
                                    .w_full()
                                    .pt(px(2.))
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        row()
                                            .gap(px(5.))
                                            .items_center()
                                            .child(icon(IconName::ShieldCheck, 13.5, GREEN))
                                            .child(semibold("已安全保留", 11.5, GREEN)),
                                    )
                                    .child(
                                        div()
                                            .id(format!("wall-restore-{slot}-{item_idx}"))
                                            .cursor_pointer()
                                            .px(px(9.))
                                            .py(px(4.))
                                            .rounded(px(7.))
                                            .bg(rgb(WHITE))
                                            .border_1()
                                            .border_color(rgb(LINE))
                                            .hover(|s| s.border_color(rgb(GOLD)))
                                            .child(label("重选", 11., MUTED))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.state.restore_ring_item(slot, item_idx);
                                                this.spin_dial_to(slot, item_idx, false);
                                                cx.notify();
                                            })),
                                    )
                            } else {
                                row()
                                    .w_full()
                                    .pt(px(2.))
                                    .gap(px(7.))
                                    .items_center()
                                    .child(
                                        row()
                                            .id(format!("wall-keep-{slot}-{item_idx}"))
                                            .cursor_pointer()
                                            .h(px(30.))
                                            .px(px(11.))
                                            .rounded(px(8.))
                                            .bg(rgb(0xf4f2ec))
                                            .border_1()
                                            .border_color(rgb(LINE))
                                            .hover(|s| s.border_color(rgb(GREEN)))
                                            .on_hover(cx.listener(|this, hov, _, cx| {
                                                this.hover_intent = if *hov {
                                                    HoverIntent::Keep
                                                } else {
                                                    HoverIntent::None
                                                };
                                                cx.notify();
                                            }))
                                            .child(semibold("保留", 11.8, INK).whitespace_nowrap())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_keep_item(slot, item_idx);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        row()
                                            .id(format!("wall-clean-{slot}-{item_idx}"))
                                            .flex_1()
                                            .cursor_pointer()
                                            .justify_center()
                                            .h(px(30.))
                                            .px(px(10.))
                                            .rounded(px(8.))
                                            .bg(rgb(GOLD))
                                            .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                            .on_hover(cx.listener(|this, hov, _, cx| {
                                                this.hover_intent = if *hov {
                                                    HoverIntent::Clean
                                                } else {
                                                    HoverIntent::None
                                                };
                                                cx.notify();
                                            }))
                                            .child(
                                                semibold("加入清理 →", 11.8, WHITE)
                                                    .whitespace_nowrap(),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_clean_wall_item(slot, item_idx, pos);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        row()
                                            .id(format!("wall-ask-{slot}-{item_idx}"))
                                            .cursor_pointer()
                                            .h(px(30.))
                                            .px(px(8.))
                                            .gap(px(3.))
                                            .rounded(px(8.))
                                            .bg(rgb(GOLD_SOFT))
                                            .border_1()
                                            .border_color(rgb(GOLD_BORDER))
                                            .hover(|s| s.border_color(rgb(GOLD)))
                                            .child(icon(IconName::Sparkles, 11.5, GOLD))
                                            .child(
                                                semibold("问灵核", 11., GOLD_TEXT)
                                                    .whitespace_nowrap(),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.wall_inspected_item == Some(item_idx) {
                                                    this.wall_inspected_item = None;
                                                } else {
                                                    this.wall_inspected_item = Some(item_idx);
                                                    this.reset_ask_orb();
                                                    this.ai_agent.begin_thinking();
                                                }
                                                cx.notify();
                                            })),
                                    )
                            }),
                    );

                row_div = row_div.child(card);
            }
            grid_col = grid_col.child(row_div);
        }

        wall_panel = wall_panel.child(grid_col);

        let wall_alpha = if self.orb_vault_open {
            0.22
        } else {
            card_alpha
        };
        root = root.child(
            div()
                .absolute()
                .left(px(geom.card_left + card_slide_x))
                .top(px(18.))
                .opacity(wall_alpha)
                .child(wall_panel),
        );

        // 5. Bottom 5-Step Panorama Hardware Sequencer Navigation (pinned cleanly along bottom)
        root = root.child(
            div()
                .absolute()
                .left(px(36.))
                .right(px(36.))
                .bottom(px(16.))
                .opacity(nav_alpha)
                .child(self.bottom_batch_nav(cx)),
        );

        root
    }

    /// Sovereign Floating AI Overlay Layer (v13 Plan A):
    /// Painted across the entire viewport so ONE continuous living Spirit Orb + fluid comet trail
    /// can roam MFT directories, intercept protected dial sectors, carry ejected files up to the
    /// Topbar Plan Vault, glide across tabs into List View, and bloom interactive buttons right off its body!
    fn floating_ai_overlay(&self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Div {
        let th = self.theme();
        let dark_mode = false;
        let orb_pos = (
            self.ai_agent.pos.0,
            self.ai_agent.pos.1 + self.ai_agent.bob_offset_y(),
        );
        let orb_vel = self.ai_agent.vel;
        let trail: Vec<(f32, f32)> = self.ai_agent.trail.iter().copied().collect();
        let tether = self.ai_agent.tether_anchor;
        let bloom = self.ai_agent.bloom;
        let mood = self.ai_agent.mood;
        let phase = (self.opened_at.elapsed().as_secs_f32() * 0.42).fract();
        let beam_phase = (self.opened_at.elapsed().as_secs_f32() * 0.28).fract();
        let scan_pulse = self.ai_agent.scan_pulse_progress();
        let absorbed_count = self.ai_agent.absorbed_count;
        let absorbed_mb = self.ai_agent.absorbed_mb;
        let absorb_fx = self.ai_agent.absorb_state();
        let spit_fx = self.ai_agent.spit_progress();
        let thinking_t = self.ai_agent.thinking_progress();
        let orb_hovered = self.orb_hovered;
        let orb_r = self.ai_agent.visual_radius();

        let mut layer = div().absolute().inset_0().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    canvas_art::paint_floating_ai_entity(
                        window,
                        bounds,
                        orb_pos,
                        orb_vel,
                        &trail,
                        tether,
                        bloom,
                        mood,
                        phase,
                        scan_pulse,
                        absorbed_count,
                        absorbed_mb,
                        absorb_fx,
                        spit_fx,
                        thinking_t,
                        orb_hovered,
                        dark_mode,
                    );
                },
            )
            .absolute()
            .size_full(),
        );

        // v15 Native Clickable Spirit Orb Vault Hotspot + Live Absorbed Capacity Pill!
        // Clicking the Floating Orb directly unfolds its native Floating Belly Vault (ZERO dull white modal!)
        if self.state.modal == ModalView::None
            && self.state.stage != OverviewStage::Analyzing
            && self.state.stage != OverviewStage::MasterRelease
        {
            let hit_side = (orb_r * 2.0 + 18.0).max(46.0);
            layer = layer.child(
                div()
                    .id("floating-ai-orb-vault")
                    .absolute()
                    .left(px(orb_pos.0 - hit_side * 0.5))
                    .top(px(orb_pos.1 - hit_side * 0.5))
                    .size(px(hit_side))
                    .rounded_full()
                    .cursor_pointer()
                    .on_hover(cx.listener(|this, is_hov, _, cx| {
                        this.orb_hovered = *is_hov;
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.state.ai_ready
                            || this.state.plan_totals().0 > 0
                            || this.list_checked_totals().0 > 0
                        {
                            this.orb_vault_open = !this.orb_vault_open;
                            cx.notify();
                        }
                    })),
            );

            // Live micro absorbed-vault counter badge floating gracefully right below the Orb!
            if absorbed_count > 0 && absorb_fx.is_none() {
                let badge_w = if orb_hovered || self.orb_vault_open {
                    158.0_f32
                } else {
                    118.0_f32
                };
                let bx = (orb_pos.0 - badge_w * 0.5).clamp(16., (vw - badge_w - 16.).max(16.));
                let by = (orb_pos.1 + orb_r + 12.0).clamp(62., (vh - 44.).max(62.));
                layer = layer.child(
                    row()
                        .id("floating-ai-orb-badge")
                        .absolute()
                        .left(px(bx))
                        .top(px(by))
                        .w(px(badge_w))
                        .h(px(24.))
                        .cursor_pointer()
                        .justify_center()
                        .items_center()
                        .gap(px(5.))
                        .rounded_full()
                        .bg(rgb(if self.orb_vault_open {
                            GOLD
                        } else if th.dark {
                            0x221712
                        } else {
                            0x161615
                        })
                        .opacity(0.94))
                        .border_1()
                        .border_color(rgb(GOLD))
                        .shadow(pill_shadow())
                        .on_hover(cx.listener(|this, is_hov, _, cx| {
                            this.orb_hovered = *is_hov;
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.orb_vault_open = !this.orb_vault_open;
                            cx.notify();
                        }))
                        .child(
                            mono_bold(
                                if self.orb_vault_open {
                                    "收起灵核腹仓 ×".into()
                                } else if orb_hovered {
                                    format!(
                                        "{absorbed_count}项 · {} · 展开",
                                        DemoState::format_mb(absorbed_mb)
                                    )
                                } else {
                                    format!(
                                        "{absorbed_count}项 · {}",
                                        DemoState::format_mb(absorbed_mb)
                                    )
                                },
                                10.2,
                                WHITE,
                            )
                            .whitespace_nowrap(),
                        ),
                );
            }

            // v15 Native Floating Orb Belly Vault Drawer (blossoms right off the Spirit Orb — zero modal!)
            if self.orb_vault_open {
                let planned = self.state.planned_items();
                let (plan_count, plan_mb) = self.state.plan_totals();
                let vault_w = 432.0_f32;
                let vx = if orb_pos.0 + 26.0 + vault_w < vw - 18.0 {
                    orb_pos.0 + 26.0
                } else {
                    (orb_pos.0 - vault_w - 26.0).clamp(20., (vw - vault_w - 20.).max(20.))
                };
                let vy = (orb_pos.1 - 210.0).clamp(66., (vh - 468.0).max(66.));
                let release_sheen_t = Self::sheen_progress(self.vault_release_sheen_at);

                layer = layer.child(
                    col()
                        .id("floating-orb-belly-vault")
                        .absolute()
                        .left(px(vx))
                        .top(px(vy))
                        .w(px(vault_w))
                        .max_h(px(452.))
                        .overflow_hidden()
                        .p(px(20.))
                        .gap(px(12.))
                        .rounded(px(18.))
                        .bg(rgb(th.surface).opacity(0.97))
                        .border_1()
                        .border_color(rgb(GOLD))
                        .shadow(hero_card_shadow())
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    canvas_art::paint_border_beam(
                                        window, bounds, beam_phase, 18.0, GOLD, 0.92,
                                    );
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(
                            row()
                                .justify_between()
                                .items_center()
                                .child(
                                    row()
                                        .gap(px(8.))
                                        .child(icon(IconName::Sparkles, 18., GOLD_BRIGHT))
                                        .child(
                                            label(
                                                format!(
                                                    "灵核腹中已吸收 · {plan_count} 项 · {}",
                                                    DemoState::format_mb(plan_mb)
                                                ),
                                                15.,
                                                th.ink,
                                            )
                                            .font_weight(FontWeight::BOLD)
                                            .whitespace_nowrap(),
                                        ),
                                )
                                .child(
                                    row()
                                        .id("close-orb-belly")
                                        .cursor_pointer()
                                        .size(px(28.))
                                        .justify_center()
                                        .rounded_full()
                                        .hover(|s| s.bg(rgb(th.surface_muted)))
                                        .child(icon(IconName::X, 15., th.muted))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.orb_vault_open = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(planned.is_empty(), |c| {
                            c.child(
                                col()
                                    .py(px(28.))
                                    .items_center()
                                    .gap(px(6.))
                                    .child(icon(IconName::Sparkles, 26., th.muted))
                                    .child(semibold("灵核腹中目前空空如也", 13.5, th.ink))
                                    .child(label(
                                        "点击「加入清理」把文件卡片喂给灵核，这里就会实时汇总。",
                                        11.8,
                                        th.muted,
                                    )),
                            )
                        })
                        .when(!planned.is_empty(), |c| {
                            c.child(
                                col()
                                    .id("orb-belly-scroll")
                                    .max_h(px(250.))
                                    .overflow_y_scroll()
                                    .gap(px(7.))
                                    .children(planned.into_iter().map(|p| {
                                        let raw_b = p.raw_batch;
                                        let item_idx = p.item_idx;
                                        row()
                                            .w_full()
                                            .px(px(11.))
                                            .py(px(9.))
                                            .gap(px(9.))
                                            .rounded(px(11.))
                                            .bg(rgb(th.surface_sub))
                                            .border_1()
                                            .border_color(rgb(th.line))
                                            .child(self.item_visual(p.item.visual, 24.))
                                            .child(
                                                col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(1.))
                                                    .child(
                                                        semibold(p.item.name, 12.5, th.ink)
                                                            .whitespace_nowrap()
                                                            .truncate(),
                                                    )
                                                    .child(
                                                        label(p.batch_name, 10.5, th.muted)
                                                            .whitespace_nowrap(),
                                                    ),
                                            )
                                            .child(
                                                mono_bold(p.item.size_text, 12., GOLD_BRIGHT)
                                                    .whitespace_nowrap(),
                                            )
                                            .child(
                                                row()
                                                    .id(format!("orb-spit-{raw_b}-{item_idx}"))
                                                    .cursor_pointer()
                                                    .px(px(9.))
                                                    .h(px(26.))
                                                    .rounded_full()
                                                    .bg(rgb(th.surface))
                                                    .border_1()
                                                    .border_color(rgb(th.line))
                                                    .hover(|s| s.border_color(rgb(GOLD)))
                                                    .child(
                                                        semibold("吐出", 11., th.ink)
                                                            .whitespace_nowrap(),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let (vw, bh) = this.last_viewport;
                                                        let g = AiDialGeometry::for_bounds(
                                                            Bounds::new(
                                                                Point::default(),
                                                                size(px(vw), px(bh)),
                                                            ),
                                                        );
                                                        let spit_target = this
                                                            .state
                                                            .batch_order
                                                            .iter()
                                                            .position(|&b| b == raw_b)
                                                            .and_then(|sl| {
                                                                this.sector_window_pos(sl, item_idx)
                                                            })
                                                            .unwrap_or((
                                                                f32::from(g.center.x),
                                                                54.0 + f32::from(g.center.y),
                                                            ));
                                                        this.state
                                                            .remove_planned_item(raw_b, item_idx);
                                                        this.sync_plan_counter_anim();
                                                        this.ai_agent.begin_spit_back(spit_target);
                                                        let cur_slot = this.state.current_slot;
                                                        if this.state.raw_batch_at(cur_slot)
                                                            == raw_b
                                                        {
                                                            let rot = this.current_dial_rotation();
                                                            if let Some((a0, a1)) = this
                                                                .sector_span_for(cur_slot, item_idx)
                                                            {
                                                                this.rewinding_sector = Some((
                                                                    a0 + rot,
                                                                    a1 + rot,
                                                                    true,
                                                                    Clock::now(),
                                                                ));
                                                            }
                                                        }
                                                        if this.state.plan_totals().0 == 0 {
                                                            this.orb_vault_open = false;
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                    })),
                            )
                        })
                        .when(plan_count > 0, |c| {
                            c.child(
                                row()
                                    .id("orb-belly-master-release")
                                    .relative()
                                    .overflow_hidden()
                                    .w_full()
                                    .h(px(44.))
                                    .cursor_pointer()
                                    .justify_center()
                                    .gap(px(7.))
                                    .rounded(px(12.))
                                    .bg(rgb(GOLD))
                                    .shadow(keycap_shadow())
                                    .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                    .on_hover(cx.listener(|this, is_hov, _, cx| {
                                        this.vault_release_sheen_at =
                                            if *is_hov { Some(Clock::now()) } else { None };
                                        cx.notify();
                                    }))
                                    .child(
                                        canvas(
                                            |_, _, _| (),
                                            move |bounds, _, window, _| {
                                                canvas_art::paint_button_sheen(
                                                    window,
                                                    bounds,
                                                    release_sheen_t,
                                                );
                                            },
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                    .child(icon(IconName::Sparkles, 15., WHITE))
                                    .child(
                                        semibold(
                                            format!(
                                                "灵核化环释放 · +{} →",
                                                DemoState::format_mb(plan_mb)
                                            ),
                                            14.,
                                            WHITE,
                                        )
                                        .font_weight(FontWeight::BOLD)
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.orb_vault_open = false;
                                        if this.state.start_master_release() {
                                            this.master_done_pulse_at = None;
                                        }
                                        cx.notify();
                                    })),
                            )
                        }),
                );
            }
        }

        // Blooming Interactive Capsules born directly out of the Floating AI Spirit Orb
        // (MFT Ring Patrol/FreeRoam & List View Companion — hidden while Orb Belly Vault is open!)
        if !self.orb_vault_open && self.state.modal == ModalView::None && bloom > 0.08 {
            let b_alpha = smoothstep(bloom);
            let slide = (1.0 - b_alpha) * -18.0;

            if self.state.tab == TopTab::Overview && self.state.stage == OverviewStage::MftRing {
                let sheen_t = Self::sheen_progress(self.mft_cta_sheen_at);
                let cta_hovered = self.mft_cta_sheen_at.is_some();
                match self.ai_agent.behavior {
                    AiBehavior::MftPatrol { step: 2, .. } => {
                        let cap_w = 452.0_f32;
                        let cap_x = (orb_pos.0 + 24.0 + slide).clamp(24., (vw - cap_w - 24.).max(24.));
                        let cap_y = (orb_pos.1 - 46.0).clamp(64., (vh - 126.).max(64.));
                        layer = layer.child(
                            col()
                                .absolute()
                                .left(px(cap_x))
                                .top(px(cap_y))
                                .w(px(cap_w))
                                .overflow_hidden()
                                .px(px(18.))
                                .py(px(14.))
                                .gap(px(10.))
                                .rounded(px(18.))
                                .bg(rgb(th.surface).opacity(0.96 * b_alpha))
                                .border_1()
                                .border_color(rgb(if th.dark { GOLD } else { GOLD_BORDER }))
                                .shadow(hero_card_shadow())
                                .opacity(b_alpha)
                                .child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, _, window, _| {
                                            canvas_art::paint_border_beam(
                                                window,
                                                bounds,
                                                beam_phase,
                                                18.0,
                                                GOLD,
                                                0.90,
                                            );
                                        },
                                    )
                                    .absolute()
                                    .size_full(),
                                )
                                .child(
                                    row()
                                        .gap(px(8.))
                                        .child(icon(IconName::Sparkles, 15., GOLD_BRIGHT))
                                        .child(
                                            semibold(
                                                "刚巡完一圈 C 盘：发现约 9.8 GB 可安全释放内容",
                                                13.,
                                                th.ink,
                                            )
                                            .whitespace_nowrap(),
                                        ),
                                )
                                .child(
                                    row()
                                        .gap(px(10.))
                                        .child(
                                            row()
                                                .id("float-ai-start-btn")
                                                .relative()
                                                .overflow_hidden()
                                                .flex_1()
                                                .h(px(42.))
                                                .cursor_pointer()
                                                .justify_center()
                                                .gap(px(7.))
                                                .rounded(px(11.))
                                                .bg(rgb(GOLD))
                                                .shadow(keycap_shadow())
                                                .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                                .on_hover(cx.listener(|this, is_hov, _, cx| {
                                                    this.mft_cta_sheen_at =
                                                        if *is_hov { Some(Clock::now()) } else { None };
                                                    cx.notify();
                                                }))
                                                .child(
                                                    canvas(
                                                        |_, _, _| (),
                                                        move |bounds, _, window, _| {
                                                            canvas_art::paint_button_sheen(
                                                                window, bounds, sheen_t,
                                                            );
                                                        },
                                                    )
                                                    .absolute()
                                                    .size_full(),
                                                )
                                                .child(icon(IconName::Sparkles, 15., WHITE))
                                                .child(
                                                    semibold("交给我分批挑给你", 14., WHITE)
                                                        .font_weight(FontWeight::BOLD)
                                                        .whitespace_nowrap(),
                                                )
                                                .child(
                                                    div()
                                                        .pl(px(if cta_hovered { 4. } else { 0. }))
                                                        .child(icon(IconName::ArrowRight, 14., WHITE)),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.state.start_ai_analysis();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            row()
                                                .id("float-ai-roam-btn")
                                                .cursor_pointer()
                                                .px(px(14.))
                                                .h(px(42.))
                                                .justify_center()
                                                .rounded(px(11.))
                                                .bg(rgb(th.surface_muted))
                                                .border_1()
                                                .border_color(rgb(th.line))
                                                .hover(|s| s.border_color(rgb(GOLD)))
                                                .child(
                                                    semibold("先自己逛逛", 13., th.ink)
                                                        .whitespace_nowrap(),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ai_agent.behavior = AiBehavior::MftFreeRoam {
                                                        focused_dir: Some(this.state.selected_mft_dir),
                                                    };
                                                    this.ai_agent.mood = AiMood::CuriousAmber;
                                                    this.ai_agent.bloom = 0.0;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        );
                    }
                    AiBehavior::MftFreeRoam {
                        focused_dir: Some(d_idx),
                    } => {
                        let dir = &MFT_DIRS[d_idx.min(MFT_DIRS.len() - 1)];
                        let is_left = d_idx < 3;
                        let cap_w = 278.0_f32;
                        let cap_x = if is_left {
                            (orb_pos.0 + 22.0 + slide).clamp(24., vw - cap_w - 24.)
                        } else {
                            (orb_pos.0 - cap_w - 22.0 - slide).clamp(24., vw - cap_w - 24.)
                        };
                        let cap_y = (orb_pos.1 - 44.0).clamp(68., vh - 118.);
                        layer = layer.child(
                            col()
                                .absolute()
                                .left(px(cap_x))
                                .top(px(cap_y))
                                .w(px(cap_w))
                                .overflow_hidden()
                                .px(px(14.))
                                .py(px(11.))
                                .gap(px(8.))
                                .rounded(px(14.))
                                .bg(rgb(th.surface).opacity(0.96 * b_alpha))
                                .border_1()
                                .border_color(rgb(GOLD_BORDER))
                                .shadow(hero_card_shadow())
                                .opacity(b_alpha)
                                .child(
                                    row()
                                        .justify_between()
                                        .child(
                                            semibold(dir.title, 12.5, th.ink)
                                                .whitespace_nowrap()
                                                .truncate(),
                                        )
                                        .child(
                                            mono_bold(dir.size_text, 12., GOLD_BRIGHT)
                                                .whitespace_nowrap(),
                                        ),
                                )
                                .child(
                                    row()
                                        .gap(px(8.))
                                        .child(
                                            row()
                                                .id("float-dir-inspect-btn")
                                                .flex_1()
                                                .h(px(32.))
                                                .cursor_pointer()
                                                .justify_center()
                                                .rounded(px(8.))
                                                .bg(rgb(th.surface_muted))
                                                .border_1()
                                                .border_color(rgb(th.line))
                                                .hover(|s| s.border_color(rgb(GOLD)))
                                                .child(
                                                    semibold("列表查看", 11.8, th.ink)
                                                        .whitespace_nowrap(),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.state.list_category =
                                                        MFT_DIRS[d_idx].list_category;
                                                    this.tab_pill_from = 0.0;
                                                    this.tab_pill_at = Clock::now();
                                                    this.state.tab = TopTab::ListView;
                                                    this.tab_switched_at = Clock::now();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            row()
                                                .id("float-dir-ai-btn")
                                                .flex_1()
                                                .h(px(32.))
                                                .cursor_pointer()
                                                .justify_center()
                                                .gap(px(4.))
                                                .rounded(px(8.))
                                                .bg(rgb(GOLD))
                                                .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                                .child(icon(IconName::Sparkles, 12., WHITE))
                                                .child(
                                                    semibold("AI 分批挑", 11.8, WHITE)
                                                        .font_weight(FontWeight::BOLD)
                                                        .whitespace_nowrap(),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.state.start_ai_analysis();
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        );
                    }
                    _ => {}
                }
            } else if self.state.tab == TopTab::ListView {
                if let AiBehavior::ListCompanion {
                    row_idx: Some(entry_idx),
                } = self.ai_agent.behavior
                {
                    let entry = &LIST_ENTRIES[entry_idx.min(LIST_ENTRIES.len() - 1)];
                    let checked = self.state.list_checked[entry_idx];
                    let cap_w = 340.0_f32;
                    let cap_x = (orb_pos.0 + 22.0 + slide).clamp(24., (vw - cap_w - 20.).max(24.));
                    let cap_y = (orb_pos.1 - 38.0).clamp(72., (vh - 100.).max(72.));
                    layer = layer.child(
                        col()
                            .absolute()
                            .left(px(cap_x))
                            .top(px(cap_y))
                            .w(px(cap_w))
                            .overflow_hidden()
                            .px(px(14.))
                            .py(px(10.))
                            .gap(px(7.))
                            .rounded(px(14.))
                            .bg(rgb(th.surface).opacity(0.97 * b_alpha))
                            .border_1()
                            .border_color(rgb(GOLD))
                            .shadow(hero_card_shadow())
                            .opacity(b_alpha)
                            .child(
                                row()
                                    .gap(px(6.))
                                    .justify_between()
                                    .child(
                                        row()
                                            .gap(px(6.))
                                            .flex_1()
                                            .min_w_0()
                                            .child(icon(IconName::Sparkles, 13., GOLD_BRIGHT))
                                            .child(
                                                semibold(entry.name, 12.2, th.ink)
                                                    .whitespace_nowrap()
                                                    .truncate(),
                                            ),
                                    )
                                    .child(
                                        mono_bold(entry.size_text, 11.5, GOLD_BRIGHT)
                                            .whitespace_nowrap(),
                                    ),
                            )
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(
                                        row()
                                            .id("float-list-toggle-btn")
                                            .flex_1()
                                            .h(px(30.))
                                            .cursor_pointer()
                                            .justify_center()
                                            .rounded(px(8.))
                                            .bg(rgb(if checked { GREEN } else { GOLD }))
                                            .child(
                                                semibold(
                                                    if checked {
                                                        "✓ 已喂给灵核（点此吐出）"
                                                    } else {
                                                        "✦ 喂给灵核吸收"
                                                    },
                                                    11.8,
                                                    WHITE,
                                                )
                                                .font_weight(FontWeight::BOLD)
                                                .whitespace_nowrap(),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let will_feed = !this.state.list_checked[entry_idx];
                                                this.state.list_checked[entry_idx] = will_feed;
                                                if will_feed {
                                                    let (vw, bh) = this.last_viewport;
                                                    let vis_row = this
                                                        .hovered_list_row
                                                        .map(|(_, vr)| vr)
                                                        .unwrap_or(0);
                                                    let row_y = (205.0 + vis_row as f32 * 56.0)
                                                        .clamp(160.0, bh - 66.0);
                                                    this.ai_agent.begin_absorb(
                                                        (
                                                            280.0,
                                                            row_y - 24.0,
                                                            (vw - 680.0).max(260.0),
                                                            48.0,
                                                        ),
                                                        (290.0, row_y),
                                                        1,
                                                    );
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        row()
                                            .id("float-list-back-ring")
                                            .h(px(30.))
                                            .px(px(10.))
                                            .cursor_pointer()
                                            .justify_center()
                                            .rounded(px(8.))
                                            .bg(rgb(th.surface_muted))
                                            .border_1()
                                            .border_color(rgb(th.line))
                                            .hover(|s| s.border_color(rgb(GOLD)))
                                            .child(
                                                semibold("回圆环让 AI 审 →", 11.5, th.ink)
                                                    .whitespace_nowrap(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.tab_pill_from = 1.0;
                                                this.tab_pill_at = Clock::now();
                                                this.state.tab = TopTab::Overview;
                                                this.tab_switched_at = Clock::now();
                                                if !this.state.ai_ready {
                                                    this.state.start_ai_analysis();
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    );
                }
            }
        }

        layer
    }

    /// Grand Finale: Full-Stage Centered Master Energy Ring Ceremony!
    /// Closes the single-ring story loop (Launch Logo Blade -> MFT Ring -> Batch Dial -> Master Release).
    fn master_release_workspace(&self, w: f32, h: f32, cx: &mut Context<Self>) -> Div {
        let th = self.theme();
        let dark_mode = false;
        let p = self.state.master_release_progress();
        let done = self.state.master_release_done;
        let total_mb = self.state.master_release_total_mb;
        let total_count = self.state.master_release_count;
        let freed_mb = if done {
            total_mb
        } else {
            (total_mb as f32 * smoothstep(p)).round() as u32
        };
        let freed_gb = freed_mb as f32 / 1000.0;
        let new_free_gb = (DRIVE_FREE_GB + freed_gb).min(DRIVE_TOTAL_GB);
        let used_ratio = ((DRIVE_USED_GB - freed_gb).max(0.0) / DRIVE_TOTAL_GB).clamp(0.05, 0.95);
        let reclaimed_ratio = (freed_gb / DRIVE_TOTAL_GB).clamp(0.0, 0.90);
        let sizes = self.state.master_release_sizes.clone();
        let done_pulse_t = self
            .master_done_pulse_at
            .map(|t0| (t0.elapsed().as_secs_f32() / MASTER_DONE_PULSE_SECS).clamp(0., 1.))
            .unwrap_or(1.0);

        let cx_f = w * 0.5;
        let cy_f = h * 0.43;
        let out_r = (h * 0.30).min(w * 0.175).clamp(162., 224.);
        let in_r = out_r * 0.64;
        let center_box = in_r * 1.80;

        let mut root = div().relative().flex_1().w_full().min_h(px(0.));

        // 1. Centered Master Energy Ring Canvas
        root = root.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    canvas_art::paint_master_release_stage(
                        window,
                        bounds,
                        &sizes,
                        p,
                        done,
                        dark_mode,
                        done_pulse_t,
                    );
                },
            )
            .absolute()
            .size_full(),
        );

        // 2. Center Sculpted Readout inside the Master Ring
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
                .child(if !done {
                    if p < 0.30 {
                        col()
                            .items_center()
                            .gap(px(5.))
                            .child(mono_bold("ORBIT FORGE", 11., GOLD_BRIGHT))
                            .child(
                                label("灵核能量化环中...", 15.5, th.ink)
                                    .font_weight(FontWeight::BOLD)
                                    .whitespace_nowrap(),
                            )
                            .child(
                                mono(
                                    format!("已汇聚 {total_count} 项 · {}", DemoState::format_mb(total_mb)),
                                    11.5,
                                    th.muted,
                                )
                                .whitespace_nowrap(),
                            )
                    } else {
                        let sweep_pct = (((p - 0.30) / 0.70).clamp(0., 1.) * 100.).round();
                        let sweep_freed =
                            (total_mb as f32 * smoothstep(((p - 0.30) / 0.70).clamp(0., 1.))).round()
                                as u32;
                        col()
                            .items_center()
                            .gap(px(5.))
                            .child(mono_bold("MASTER RELEASE", 11., GOLD_BRIGHT))
                            .child(
                                mono_bold(
                                    format!("+{}", DemoState::format_mb(sweep_freed)),
                                    34.,
                                    th.ink,
                                )
                                .whitespace_nowrap(),
                            )
                            .child(
                                label(
                                    format!("大扫货拨片清零中 · {sweep_pct:.0}%"),
                                    12.5,
                                    th.muted,
                                )
                                .whitespace_nowrap(),
                            )
                    }
                } else {
                    col()
                        .items_center()
                        .gap(px(5.))
                        .child(icon(IconName::CircleCheckBig, 28., GREEN))
                        .child(
                            mono_bold(format!("+{}", DemoState::format_mb(total_mb)), 32., GREEN)
                                .whitespace_nowrap(),
                        )
                        .child(
                            label(format!("已模拟减负 {total_count} 项"), 12.5, th.muted)
                                .whitespace_nowrap(),
                        )
                }),
        );

        // 3. Bottom C: Drive Live Growth Bar & Ceremonial Completion Actions
        let panel_w = 520.0_f32;
        let panel_top = (cy_f + out_r + 36.).min(h - 178.);
        root = root.child(
            col()
                .absolute()
                .left(px(cx_f - panel_w * 0.5))
                .top(px(panel_top))
                .w(px(panel_w))
                .items_center()
                .gap(px(16.))
                .child(
                    col()
                        .w_full()
                        .px(px(20.))
                        .py(px(14.))
                        .gap(px(8.))
                        .rounded(px(14.))
                        .bg(rgb(th.surface).opacity(0.95))
                        .border_1()
                        .border_color(rgb(if done { GREEN } else { th.line }))
                        .shadow(hero_card_shadow())
                        .child(
                            row()
                                .justify_between()
                                .items_center()
                                .child(
                                    row()
                                        .gap(px(7.))
                                        .child(icon(
                                            IconName::HardDrive,
                                            14.,
                                            if done { GREEN } else { GOLD_BRIGHT },
                                        ))
                                        .child(
                                            semibold("本地磁盘 (C:) 可用空间变化（离线模拟）", 12.5, th.ink)
                                                .whitespace_nowrap(),
                                        ),
                                )
                                .child(
                                    mono_bold(
                                        format!(
                                            "{:.1} GB → {:.1} GB",
                                            DRIVE_FREE_GB, new_free_gb
                                        ),
                                        12.5,
                                        if done { GREEN } else { GOLD_BRIGHT },
                                    )
                                    .whitespace_nowrap(),
                                ),
                        )
                        .child(
                            row()
                                .w_full()
                                .h(px(10.))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(rgb(if th.dark { 0x262a33 } else { 0xebe9e3 }))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(used_ratio))
                                        .bg(rgb(if th.dark { 0x565c6b } else { 0x3b3e44 })),
                                )
                                .when(reclaimed_ratio > 0.001, |r| {
                                    r.child(
                                        div()
                                            .h_full()
                                            .w(relative(reclaimed_ratio.max(0.025)))
                                            .bg(rgb(if done { GREEN } else { GOLD_BRIGHT })),
                                    )
                                }),
                        ),
                )
                .when(done, |c| {
                    c.child(
                        row()
                            .gap(px(12.))
                            .child(
                                row()
                                    .id("master-history-btn")
                                    .cursor_pointer()
                                    .px(px(20.))
                                    .h(px(42.))
                                    .gap(px(7.))
                                    .rounded_full()
                                    .bg(rgb(th.surface))
                                    .border_1()
                                    .border_color(rgb(th.line))
                                    .hover(|s| s.border_color(rgb(GOLD)))
                                    .child(icon(IconName::Clock, 15., th.ink))
                                    .child(semibold("查看本次操作记录", 13.5, th.ink))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.modal = ModalView::History;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                row()
                                    .id("master-return-btn")
                                    .cursor_pointer()
                                    .px(px(24.))
                                    .h(px(42.))
                                    .gap(px(7.))
                                    .rounded_full()
                                    .bg(rgb(GOLD))
                                    .shadow(keycap_shadow())
                                    .hover(|s| s.bg(rgb(GOLD_HOVER)))
                                    .child(icon(IconName::Sparkles, 15., WHITE))
                                    .child(
                                        semibold("返回机械表盘继续探索", 13.5, WHITE)
                                            .font_weight(FontWeight::BOLD),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.exit_master_release();
                                        this.trigger_ring_recharge();
                                        cx.notify();
                                    })),
                            ),
                    )
                }),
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
                                    .child(icon(IconName::Sparkles, 20., GOLD))
                                    .child(bold(
                                        format!(
                                            "悬浮灵核已吸收 · {plan_count} 项 · {}",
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
                                                    semibold("吐出", 11., MUTED)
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
                                                    if this.state.start_master_release() {
                                                        this.master_done_pulse_at = None;
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            ),
                    )
            }

            ModalView::Cleaning => {
                let p = self.state.clean_progress();
                let freed_mb = (plan_mb as f32 * p).round() as u32;
                col()
                    .w(px(460.))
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
                            .relative()
                            .size(px(164.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, _| {
                                        canvas_art::paint_release_ring(window, bounds, p, false);
                                    },
                                )
                                .absolute()
                                .size_full(),
                            )
                            .child(
                                col()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(mono("RELEASING", 9.5, MUTED))
                                    .child(mono_bold(DemoState::format_mb(freed_mb), 20., INK)),
                            ),
                    )
                    .child(bold("正在执行离线模拟释放...", 17.))
                    .child(label(
                        format!("圆环释放进度 {:.0}% · 仅更新演示记录，绝不改动真实磁盘", p * 100.),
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
                        .relative()
                        .size(px(148.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    canvas_art::paint_release_ring(window, bounds, 1.0, true);
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(
                            col()
                                .items_center()
                                .gap(px(2.))
                                .child(icon(IconName::CircleCheckBig, 22., GREEN))
                                .child(mono_bold(
                                    format!("+{}", DemoState::format_mb(self.state.last_cleaned_mb)),
                                    18.,
                                    GREEN,
                                )),
                        ),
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
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width).max(1080.);
        let vh = f32::from(viewport.height).max(700.);
        let body_h = (vh - 54.).max(620.);
        self.last_viewport = (vw, body_h);
        self.advance_floating_ai(vw, vh);

        // Staggered machine-gun Chain Swallow cascade (every 155ms, next card flies into Spirit Orb!)
        if !self.chain_swallow_queue.is_empty() {
            if self.chain_swallow_last_at.elapsed().as_secs_f32() >= 0.155 {
                let (next_idx, next_pos) = self.chain_swallow_queue.remove(0);
                let slot = self.state.current_slot;
                self.chain_swallow_last_at = Clock::now();
                self.action_clean_wall_item(slot, next_idx, next_pos);
                cx.notify();
            }
            window.request_animation_frame();
        }

        // Inertial coast physics after hand-spinning the dial!
        if self.drag_spin.is_none() && self.coast_vel.abs() > 0.5 {
            let now = Clock::now();
            let dt = now.duration_since(self.coast_last_at).as_secs_f32().clamp(0.001, 0.05);
            self.coast_last_at = now;
            let next_rot = self.dial_rot_to + self.coast_vel * dt;
            self.dial_rot_from = next_rot;
            self.dial_rot_to = next_rot;
            self.coast_vel *= (-6.8 * dt).exp();
            self.sync_focus_during_spin(next_rot);
            if self.coast_vel.abs() < 26.0 {
                self.coast_vel = 0.0;
                let slot = self.state.current_slot;
                if let Some(nearest) = self.nearest_remaining_at_3_oclock(slot, next_rot) {
                    self.state.set_focus(nearest);
                    self.spin_dial_to(slot, nearest, false);
                    let mb = self.state.batch_at(slot).items[nearest].size_mb;
                    self.sync_card_mb_anim(mb);
                    self.blade_pop_at = now;
                }
            }
            window.request_animation_frame();
        }

        if self.state.stage == OverviewStage::Analyzing {
            if self.state.analyze_done() {
                let now = Clock::now();
                self.state.finish_ai_analysis();
                let slot = self.state.current_slot;
                let item_idx = self.state.focus_idx();
                let rot = self.target_dial_rotation_for(slot, item_idx);
                self.dial_rot_from = rot;
                self.dial_rot_to = rot;
                let mb = self.state.batch_at(slot).items[item_idx].size_mb;
                self.card_mb_from = mb as f32;
                self.card_mb_to = mb as f32;
                self.radar_slice_at = now;
                self.last_user_action_at = now;
                self.guard_scan_pending = None;
                self.trigger_guard_or_dock(slot);
                cx.notify();
            } else {
                window.request_animation_frame();
            }
        }
        // Live AI On-Stage Guarding: spots personal-data SafetyExceptions during the initial sweep
        // and actively moves them into the emerald protected chamber with an announcement!
        if let Some((g_slot, started)) = self.guard_scan_pending {
            if self.state.stage == OverviewStage::AiBatches && self.state.current_slot == g_slot {
                if started.elapsed().as_secs_f32() >= GUARD_AUTO_PROTECT_SECS {
                    self.guard_scan_pending = None;
                    let cur_rot = self.current_dial_rotation();
                    let first_span = self
                        .state
                        .batch_at(g_slot)
                        .items
                        .iter()
                        .enumerate()
                        .find(|(_, it)| it.role == super::state::ItemRole::SafetyException)
                        .and_then(|(idx, _)| self.sector_span_for(g_slot, idx));
                    let parked = self.state.auto_protect_batch_exceptions(g_slot);
                    if !parked.is_empty() {
                        let now = Clock::now();
                        if let Some((a0, a1)) = first_span {
                            self.departing_sector =
                                Some((a0 + cur_rot, a1 + cur_rot, false, now));
                        }
                        let msg = if parked.len() == 1 {
                            format!(
                                "已自动拦下「{}」移入安全护盾，其余均为高置信度建议",
                                parked[0].1
                            )
                        } else {
                            format!(
                                "已自动拦下 {} 项个人数据/配置目录移入安全护盾，只留无主残留给你审",
                                parked.len()
                            )
                        };
                        self.ai_whisper_note = Some((msg, true, now));
                        cx.notify();
                    }
                } else {
                    window.request_animation_frame();
                }
            } else {
                self.guard_scan_pending = None;
            }
        }
        if self.state.stage == OverviewStage::MasterRelease {
            if !self.state.master_release_done {
                if self.state.master_release_progress() >= 1.0 {
                    self.state.finish_master_release();
                    self.sync_plan_counter_anim();
                    self.master_done_pulse_at = Some(Clock::now());
                    cx.notify();
                } else {
                    window.request_animation_frame();
                }
            } else if let Some(t0) = self.master_done_pulse_at {
                if t0.elapsed().as_secs_f32() < MASTER_DONE_PULSE_SECS {
                    window.request_animation_frame();
                }
            }
        }
        if let Some((_, _, _, started)) = self.departing_sector {
            if started.elapsed().as_secs_f32() >= DEPART_SLICE_SECS {
                self.departing_sector = None;
            } else {
                window.request_animation_frame();
            }
        }
        if let Some((_, _, _, started)) = self.rewinding_sector {
            if started.elapsed().as_secs_f32() >= REWIND_SLICE_SECS {
                self.rewinding_sector = None;
            } else {
                window.request_animation_frame();
            }
        }
        if let Some(started) = self.cleared_pulse_at {
            if started.elapsed().as_secs_f32() >= CLEARED_PULSE_SECS {
                self.cleared_pulse_at = None;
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
        if self.dial_rot_at.elapsed().as_secs_f32() < DIAL_ROT_SECS
            || self.blade_pop_at.elapsed().as_secs_f32() < BLADE_POP_SECS
            || self.card_swap_at.elapsed().as_secs_f32() < CARD_SWAP_SECS
            || self.card_mb_at.elapsed().as_secs_f32() < CARD_MB_SECS
            || self.ring_recharge_at.elapsed().as_secs_f32() < RECHARGE_SECS
            || self.radar_slice_at.elapsed().as_secs_f32() < RADAR_SLICE_SECS
            || self.tab_pill_at.elapsed().as_secs_f32() < TAB_SLIDE_SECS
            || self.hovered_sector_since.elapsed().as_secs_f32() < 0.22
            || self.mft_cta_sheen_at.map(|t| t.elapsed().as_secs_f32() < SHEEN_SECS).unwrap_or(false)
            || self.clean_btn_sheen_at.map(|t| t.elapsed().as_secs_f32() < SHEEN_SECS).unwrap_or(false)
            || self.adopt_all_sheen_at.map(|t| t.elapsed().as_secs_f32() < SHEEN_SECS).unwrap_or(false)
            || self.master_cta_sheen_at.map(|t| t.elapsed().as_secs_f32() < SHEEN_SECS).unwrap_or(false)
            || self.plan_mb_changed_at.elapsed().as_secs_f32() < 0.68
            || self.mft_intro() < 1.
            || self.tab_intro() < 1.
            || self.state.modal == ModalView::None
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

        let morph_t = if self.state.stage == OverviewStage::Analyzing {
            self.state.analyze_exit_progress()
        } else {
            0.0
        };
        let is_ai_stage = self.state.tab == TopTab::Overview
            && (self.state.stage == OverviewStage::AiBatches
                || self.state.stage == OverviewStage::MasterRelease
                || morph_t > 0.35);
        let dark_mode = false;
        let th = self.theme();

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(th.ink))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                if key == "escape" {
                    if this.orb_vault_open {
                        this.orb_vault_open = false;
                        cx.notify();
                    } else if this.state.modal != ModalView::None
                        && this.state.modal != ModalView::Cleaning
                    {
                        this.state.modal = ModalView::None;
                        cx.notify();
                    } else if this.state.stage == OverviewStage::MasterRelease
                        && this.state.master_release_done
                    {
                        this.state.exit_master_release();
                        this.trigger_ring_recharge();
                        cx.notify();
                    }
                    return;
                }
                if this.state.modal != ModalView::None
                    || this.state.tab != TopTab::Overview
                    || this.state.stage != OverviewStage::AiBatches
                {
                    return;
                }
                match key {
                    "z" | "Z" => {
                        this.action_undo_last();
                        cx.notify();
                    }
                    "up" | "arrowup" => {
                        if let Some(next_idx) = this.state.step_ring_focus(-1) {
                            let now = Clock::now();
                            let slot = this.state.current_slot;
                            let next_mb = this.state.batch_at(slot).items[next_idx].size_mb;
                            this.coast_vel = 0.0;
                            this.spin_dial_to(slot, next_idx, false);
                            this.sync_card_mb_anim(next_mb);
                            this.blade_pop_at = now;
                            this.card_swap_at = now;
                            cx.notify();
                        }
                    }
                    "down" | "arrowdown" => {
                        if let Some(next_idx) = this.state.step_ring_focus(1) {
                            let now = Clock::now();
                            let slot = this.state.current_slot;
                            let next_mb = this.state.batch_at(slot).items[next_idx].size_mb;
                            this.coast_vel = 0.0;
                            this.spin_dial_to(slot, next_idx, false);
                            this.sync_card_mb_anim(next_mb);
                            this.blade_pop_at = now;
                            this.card_swap_at = now;
                            cx.notify();
                        }
                    }
                    "left" | "arrowleft" | "backspace" => {
                        let slot = this.state.current_slot;
                        let rem = this.state.ring_remaining_indices(slot);
                        let item_idx = if rem.contains(&this.state.focus_idx()) {
                            Some(this.state.focus_idx())
                        } else {
                            rem.first().copied()
                        };
                        if let Some(idx) = item_idx {
                            this.action_keep_item(slot, idx);
                            cx.notify();
                        }
                    }
                    "right" | "arrowright" | "enter" | "space" => {
                        let slot = this.state.current_slot;
                        let rem = this.state.ring_remaining_indices(slot);
                        let item_idx = if rem.contains(&this.state.focus_idx()) {
                            Some(this.state.focus_idx())
                        } else {
                            rem.first().copied()
                        };
                        if let Some(idx) = item_idx {
                            if this.state.batch_at(slot).items[idx].role.is_protected() {
                                this.action_keep_item(slot, idx);
                            } else {
                                this.action_clean_item(slot, idx);
                            }
                            cx.notify();
                        }
                    }
                    _ => {}
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        canvas_art::paint_atmosphere_themed(window, bounds, is_ai_stage, dark_mode);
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
                            OverviewStage::MasterRelease => {
                                self.master_release_workspace(vw, body_h, cx)
                            }
                        },
                        TopTab::ListView => self.list_workspace(cx),
                    }),
            )
            .child(self.floating_ai_overlay(vw, vh, cx))
            .when_some(self.modal_overlay(cx), |root, modal| root.child(modal))
    }
}
