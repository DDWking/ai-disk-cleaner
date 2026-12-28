use super::*;
use crate::flow::{ConsentChoice, FlowAction, FlowBar, FlowStage, FlowView};
use crate::proactive::Choice;
#[cfg(test)]
use std::collections::HashSet;

/// Real capacity of the drive containing `root` as `(total, free)`.
/// Kept separate from directory logical sizes everywhere in this view:
/// the paragraph of numbers from a scan is never presented as disk usage.
#[cfg(windows)]
pub(super) fn disk_space(root: &std::path::Path) -> Option<(u64, u64)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
    let [drive, b':', b'\\' | b'/', ..] = root.as_os_str().as_encoded_bytes() else {
        return None;
    };
    if !drive.is_ascii_alphabetic() {
        return None;
    }
    let root = [u16::from(*drive), 58, 92, 0];
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: root is an absolute, terminated drive root; outputs live for the call.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3)
        || unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut available, &mut total, &mut free) } == 0
        || total == 0
    {
        return None;
    }
    Some((total, free.min(total)))
}

#[cfg(not(windows))]
pub(super) fn disk_space(_root: &std::path::Path) -> Option<(u64, u64)> {
    None
}

/// Direct rows of the current page (entries nested deeper belong to
/// findings another page may own; their bytes are already inside the
/// direct folder totals and must not be listed twice).
pub(super) fn direct_indices(page: &Page) -> Vec<usize> {
    let mut direct: Vec<usize> = page
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.path.parent() == Some(page.path.as_path()))
        .map(|(i, _)| i)
        .collect();
    if direct.is_empty() && page.sample() {
        direct = (0..page.entries.len()).collect();
    }
    direct
}

#[cfg(test)]
pub(super) fn largest_direct(page: &Page, limit: usize) -> Vec<usize> {
    let mut direct = direct_indices(page);
    direct.sort_unstable_by(|&a, &b| {
        page.entries[b]
            .size
            .cmp(&page.entries[a].size)
            .then_with(|| page.entries[a].name.cmp(&page.entries[b].name))
    });
    direct.truncate(limit);
    direct
}

/// Outermost complete, selectable rows of one advice tier: `(bytes, count)`.
/// A descendant already owned by a same-tier ancestor is not double-counted.
#[cfg(test)]
pub(super) fn outermost_advice(page: &Page, advice: Advice) -> (u64, usize) {
    let owned: HashSet<&std::path::Path> = page
        .entries
        .iter()
        .filter(|e| e.advice == advice && e.complete)
        .map(|e| e.path.as_path())
        .collect();
    let mut total = 0u64;
    let mut count = 0usize;
    for (i, entry) in page.entries.iter().enumerate() {
        if entry.advice != advice || !entry.complete || page.browse_only(i) {
            continue;
        }
        let covered = entry
            .path
            .ancestors()
            .skip(1)
            .any(|p| owned.contains(p) && p != entry.path.as_path());
        if !covered {
            total = total.saturating_add(entry.size);
            count += 1;
        }
    }
    (total, count)
}

#[allow(dead_code)]
fn percent_text(ratio: f32) -> String {
    format!("{:.1}", ratio.clamp(0., 1.) * 100.)
}

/// Map focus path for the Overview. During guide/compare/plan/takeover the
/// flow view owns the target; in takeover that target is only the manual
/// inspect selection and may be empty, so the old guide block never pops back.
fn overview_focus(flow: &FlowView, tour_focus: Option<PathBuf>) -> Option<PathBuf> {
    match flow.stage {
        FlowStage::Guiding | FlowStage::Compare | FlowStage::Plan | FlowStage::Takeover => {
            flow.target.clone()
        }
        _ => tour_focus,
    }
}

impl Browser {
    pub(super) fn render_overview(
        &mut self,
        offset: motion::Offset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.load_overview_capacity(cx);
        let vw = f32::from(window.viewport_size().width).max(800.);
        let vh = f32::from(window.viewport_size().height).max(500.);
        let compact = vw < 960.;
        let pad = if compact { 18. } else { 30. };
        let flow = self.flow_view();
        let prompt = if matches!(
            flow.stage,
            FlowStage::AwaitingConsent | FlowStage::Incomplete
        ) {
            self.flow_prompt_bar(cx)
        } else {
            None
        };
        let guide_h = if flow.stage == FlowStage::Guiding {
            116.
        } else {
            0.
        };
        let inline_ask = self.ask_open && self.inline_asking();
        let ask_h = if inline_ask { 66. } else { 0. };
        let show_flow_band = flow.bar.is_some()
            && !matches!(flow.stage, FlowStage::Idle | FlowStage::Analyzing | FlowStage::Takeover);
        let band_h = if prompt.is_some() {
            78.
        } else if show_flow_band {
            atlas::BAND_H
        } else {
            0.
        };
        let stage_h = (vh - atlas::TOPBAR_H - guide_h - ask_h - band_h).max(360.);

        if self.studio_tour().is_some() && self.visual.compare_open.is_some() {
            let detail_bar = row()
                .flex_shrink_0()
                .h(px(42.))
                .px(px(18.))
                .gap(px(10.))
                .items_center()
                .bg(rgb(WHITE))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(
                    self.btn("guide-detail-back", tr!("返回"), cx)
                        .h(px(30.))
                        .px(px(9.))
                        .child(icon(IconName::ArrowLeft, MUTED))
                        .child(tr!("返回"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.flow_view().file_jump.is_some() {
                                this.flow_return_to_target(window, cx);
                            } else {
                                this.visual.compare_open = None;
                                this.visual.restart_motion();
                                cx.notify();
                            }
                        })),
                )
                .child(strong(14.).child(tr!("明细")));
            return column()
                .id("overview-compare")
                .size_full()
                .overflow_hidden()
                .child(detail_bar)
                .child(
                    column()
                        .id("overview-compare-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(column().p(px(pad)).child(self.guide_card(window, cx))),
                )
                .into_any_element();
        }
        if flow.stage == FlowStage::Plan && self.studio_tour().is_some() {
            return column()
                .id("overview-plan")
                .size_full()
                .overflow_y_scroll()
                .p(px(pad))
                .child(self.guide_card(window, cx))
                .into_any_element();
        }
        if flow.stage == FlowStage::Guiding && self.studio_tour().is_some() {
            return self.render_ai_dial_stage(offset, window, cx);
        }

        let ai_analyzing = flow.stage == FlowStage::Analyzing || self.ai.busy();
        let busy = ai_analyzing || self.page.busy();
        let reduced = cx.reduce_motion();
        if !reduced {
            // Keep living Spirit Orb breath/glide, hover spotlights, button sheen,
            // and live AI progress absorption silky smooth at 60fps!
            window.request_animation_frame();
        }
        let tour = self.studio_tour();
        let tour_focus = tour
            .filter(|t| !t.finished && !self.visual.plan)
            .and_then(|t| t.current())
            .and_then(|g| g.items.first().map(|e| e.path.clone()));
        let flow_focus = overview_focus(&flow, tour_focus);
        let flow_takeover = flow.takeover.is_some();
        let flow_jump = flow.file_jump.is_some();
        let flow_guiding = matches!(flow.stage, FlowStage::Guiding | FlowStage::Compare);

        let root = self.current_drive_root();
        let drive = root
            .as_ref()
            .map(|d| launch::name(d))
            .unwrap_or_else(|| tr!("当前磁盘").into());
        let growth_total = root
            .as_ref()
            .and_then(|rt| self.growth.overview_report(rt, self.prefs.admin))
            .map(|rep| rep.growth_total)
            .unwrap_or(0);
        let page = &self.page;
        let waiting_for_scan = page.status == Status::Unscanned;
        let at_drive_root = root.as_deref() == Some(page.path.as_path());

        let (slots, logical_total) = spatial_ring::build_ring_slots(page);
        let sizes: Vec<u64> = slots.iter().map(|s| s.size).collect();
        let spans = spatial_ring::compute_proportional_spans(&sizes);

        // Determine currently focused slot without forcing a default sector:
        // hover > active flow target > inspected path.
        let selected_slot: Option<usize> = if slots.is_empty() {
            None
        } else {
            self.visual
                .ring_hovered
                .filter(|&i| i < slots.len())
                .or_else(|| {
                    flow_focus
                        .as_ref()
                        .and_then(|p| slots.iter().position(|s| &s.path == p))
                })
                .or_else(|| {
                    self.visual
                        .inspect
                        .as_ref()
                        .and_then(|p| slots.iter().position(|s| &s.path == p))
                })
                .or(None)
        };

        let draw_specs: Vec<spatial_ring::RingDrawSpec> = slots
            .iter()
            .enumerate()
            .map(|(idx, s)| spatial_ring::RingDrawSpec {
                a0: spans[idx].0,
                a1: spans[idx].1,
                color: s.ring_color,
                is_left: s.is_left,
                row_in_col: if s.is_left { idx } else { idx.saturating_sub(3) },
            })
            .collect();

        let card_margin_x = (vw * 0.040).clamp(18., 58.);
        let card_w = (vw * 0.255).clamp(218., 348.);
        let intro = if reduced {
            1.0
        } else {
            SLIDE.sample(self.visual.phase)
        };
        let orb_hovered = self.visual.orb_hovered;

        let stage_bounds = Bounds::new(Point::default(), size(px(vw), px(stage_h)));
        let geom = spatial_ring::RingGeometry::for_bounds(stage_bounds);
        let ring_cx = f32::from(geom.center.x);
        let ring_cy = f32::from(geom.center.y);
        let inner_r = geom.inner_r;
        let orb_rest_pt = spatial_ring::spirit_orb_center(geom);
        let row_centers = [stage_h * 0.22, stage_h * 0.48, stage_h * 0.72];

        // Real-time Progress Ring + Block-by-Block Absorption Tracker during AI Analysis
        let now = std::time::Instant::now();
        let analyzing_overlay = if ai_analyzing {
            let started = *self.visual.analyze_started_at.get_or_insert(now);
            let dt = self
                .visual
                .analyze_last_step
                .replace(now)
                .map(|p| now.duration_since(p).as_secs_f32())
                .unwrap_or(0.016)
                .clamp(0.001, 0.05);
            let elapsed = started.elapsed().as_secs_f32();
            let target_prog = match self.ai.progress {
                Some((done, total)) if total > 0 && done > 0 => {
                    (0.04 + (done as f32 / total as f32) * 0.96).clamp(0.04, 1.0)
                }
                _ => {
                    // Alive pre-progress creep while waiting on first batch response (capped at 6.5%)
                    (0.018 + 0.047 * (1.0 - (-elapsed / 3.2).exp())).clamp(0.018, 0.065)
                }
            };
            let displayed = self.visual.analyze_displayed_progress;
            let next_prog = if target_prog > displayed {
                displayed + (target_prog - displayed) * (1.0 - (-6.5 * dt).exp())
            } else {
                displayed
            };
            self.visual.analyze_displayed_progress = next_prog.clamp(0.0, 1.0);

            let n_blocks = slots.len().clamp(1, 6);
            let mut block_absorbed_t = [None; 6];
            for i in 0..n_blocks {
                let threshold = 0.06 + ((i + 1) as f32 / n_blocks as f32) * 0.90;
                if self.visual.analyze_displayed_progress >= threshold
                    && self.visual.analyze_block_absorbed_at[i].is_none()
                {
                    self.visual.analyze_block_absorbed_at[i] = Some(now);
                    self.visual.mft_orb.scan_pulse_at = Some(now);
                }
                if let Some(t0) = self.visual.analyze_block_absorbed_at[i] {
                    block_absorbed_t[i] = Some((t0.elapsed().as_secs_f32() / 0.54).clamp(0.0, 1.0));
                }
            }
            let active_block = (0..n_blocks).find(|&i| self.visual.analyze_block_absorbed_at[i].is_none());
            Some(spatial_ring::AnalyzingRingOverlay {
                progress: self.visual.analyze_displayed_progress,
                active_block,
                block_absorbed_t,
                phase: (elapsed / 2.2).fract(),
            })
        } else {
            self.visual.analyze_started_at = None;
            self.visual.analyze_displayed_progress = 0.0;
            self.visual.analyze_last_step = None;
            self.visual.analyze_block_absorbed_at = [None; 6];
            None
        };

        // Living Floating AI Spirit Orb Kinematics:
        // - During AI Analysis: flies straight to the active block being absorbed into the progress ring!
        // - On MFT Overview Hover: physically glides with its liquid comet tail to ANY hovered card/sector!
        // - Resting: organically bobs beside the 7 o'clock primary action capsule!
        let left_edge_x = card_margin_x + card_w;
        let right_edge_x = vw - card_margin_x - card_w;
        let hovered_slot = self.visual.ring_hovered.filter(|&i| i < slots.len());
        let orb_focus_idx = analyzing_overlay
            .and_then(|an| an.active_block)
            .or(hovered_slot);
        let (orb_tx, orb_ty, orb_tether) = if let Some(fi) = orb_focus_idx
            && let Some(slot) = slots.get(fi)
        {
            let row_i = if slot.is_left {
                fi.min(2)
            } else {
                fi.saturating_sub(3).min(2)
            };
            let cy = row_centers[row_i];
            if slot.is_left {
                (
                    left_edge_x + 34.0,
                    cy + self.visual.mft_orb.bob_offset_y(),
                    Some((left_edge_x + 4.0, cy)),
                )
            } else {
                (
                    right_edge_x - 34.0,
                    cy + self.visual.mft_orb.bob_offset_y(),
                    Some((right_edge_x - 4.0, cy)),
                )
            }
        } else {
            let rx = f32::from(orb_rest_pt.x);
            let ry = f32::from(orb_rest_pt.y);
            (
                rx,
                ry + self.visual.mft_orb.bob_offset_y(),
                Some((ring_cx, ring_cy + geom.outer_r + 2.0)),
            )
        };
        let absorbed_blocks_count = analyzing_overlay
            .map(|an| an.block_absorbed_t.iter().filter(|t| t.is_some()).count())
            .unwrap_or(0);
        self.visual
            .mft_orb
            .sync_absorbed(absorbed_blocks_count, (absorbed_blocks_count as u64) * 2_000_000_000);
        self.visual.mft_orb.set_target(orb_tx, orb_ty, orb_tether);
        self.visual.mft_orb.step(None);
        let mft_orb_pos = self.visual.mft_orb.pos;
        let mft_orb_vel = self.visual.mft_orb.vel;
        let mft_orb_trail: Vec<(f32, f32)> = self.visual.mft_orb.trail.iter().copied().collect();
        let mft_orb_tether = self.visual.mft_orb.tether_anchor;
        let mft_orb_pulse = self.visual.mft_orb.scan_pulse_progress();
        let orb_breath_phase = (self.visual.mft_orb.born_at.elapsed().as_secs_f32() / 2.8).fract();
        let orb_pt = orb_rest_pt;

        let (center_primary, center_sub) = if waiting_for_scan {
            ("—".to_owned(), tr!("尚未扫描当前文件夹").to_owned())
        } else if logical_total == 0 {
            ("—".to_owned(), tr!("统计不完整，等待扫描结果").to_owned())
        } else {
            let logical_gb = logical_total as f64 / 1_073_741_824.0;
            (
                format!("{logical_gb:.0} GB"),
                if page.sample() {
                    tr!("当前文件夹 · 示例数据 · {} 类", slots.len())
                } else {
                    tr!(
                        "当前文件夹 · {} · {} 类",
                        if at_drive_root {
                            drive.clone()
                        } else {
                            launch::name(&page.path)
                        },
                        slots.len()
                    )
                },
            )
        };
        let scope_label = if at_drive_root {
            drive.clone()
        } else {
            launch::name(&page.path)
        };
        let configured = self.ai_configured_for_auto(cx);
        let configure_first = page.status == Status::Ready && !configured && !page.sample();
        let hero_label: SharedString = if self.ai.busy() {
            tr!("查看分析进度").into()
        } else if page.busy() {
            tr!("停止扫描").into()
        } else if flow_takeover {
            tr!("继续带看").into()
        } else if flow_guiding {
            tr!("暂停带看").into()
        } else if configure_first {
            tr!("连接 AI 分析").into()
        } else if page.status == Status::Ready && configured {
            tr!("开始 AI 分析").into()
        } else if configured {
            tr!("扫描并分析 {}", scope_label).into()
        } else {
            tr!("扫描 {}", scope_label).into()
        };
        let bubble_copy: SharedString = if configure_first {
            tr!("我还没配模型，点我配置").into()
        } else if self.ai.busy() {
            tr!("正在分析，进度会在这里更新").into()
        } else if page.busy() {
            tr!("我在重扫，底部停止后保留上次数据").into()
        } else if configured {
            tr!("配好啦，点我就开始").into()
        } else {
            tr!("先扫描当前文件夹，再决定是否分析").into()
        };

        let specs_for_move = draw_specs.clone();
        let mut stage = div()
            .id("overview-mft-stage")
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .overflow_hidden()
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let stage_pt = point(ev.position.x, ev.position.y - px(atlas::TOPBAR_H + guide_h + ask_h));
                if let Some(hit) =
                    spatial_ring::hit_test_mft_ring(stage_bounds, stage_pt, &specs_for_move)
                {
                    if this.visual.ring_hovered != Some(hit) {
                        this.visual.ring_hovered = Some(hit);
                        cx.notify();
                    }
                } else if this.visual.mft_card_cursor.is_none() && this.visual.ring_hovered.is_some()
                {
                    this.visual.ring_hovered = None;
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        spatial_ring::paint_spatial_ring_scene(
                            window,
                            bounds,
                            &draw_specs,
                            selected_slot,
                            hovered_slot,
                            analyzing_overlay,
                            card_margin_x,
                            card_w,
                            intro,
                            orb_breath_phase,
                            busy,
                        );
                    },
                )
                .absolute()
                .size_full(),
            );

        // 6 Sculpted Directory Cards (3 left + 3 right) with Demo AIMRAN hover spotlight,
        // -4px tactile lift, orbiting Border Beam on active scanning block, and absorption state!
        let max_slot_size = slots.first().map(|s| s.size).unwrap_or(1).max(1);
        for (idx, slot) in slots.iter().enumerate() {
            let absorbed_t = analyzing_overlay.and_then(|an| an.block_absorbed_t[idx.min(5)]);
            let is_absorbed = absorbed_t.is_some();
            let is_extract = analyzing_overlay.and_then(|an| an.active_block) == Some(idx);
            let is_sel = selected_slot == Some(idx) || is_extract;
            let is_hov = hovered_slot == Some(idx);
            let is_primary = idx == 0;
            let bar_ratio = (slot.size as f32 / max_slot_size as f32).clamp(0.06, 1.0);
            let row_i = if slot.is_left {
                idx.min(2)
            } else {
                idx.saturating_sub(3).min(2)
            };
            let card_h_est = if slot.summary_line.is_some() { 132. } else { 112. };
            let top_y = (row_centers[row_i] - card_h_est * 0.5).clamp(14., (stage_h - card_h_est - 16.).max(14.));
            let card_left_x = if slot.is_left {
                card_margin_x
            } else {
                vw - card_margin_x - card_w
            };
            let slot_path = slot.path.clone();
            let slot_is_dir = slot.is_dir;
            let slot_index = slot.index;
            let already_inspected = self.visual.inspect.as_deref() == Some(slot.path.as_path());
            let lift_y = if is_absorbed {
                0.0
            } else if is_hov || is_extract {
                -4.0_f32
            } else {
                0.0
            };
            let card_spot = self
                .visual
                .mft_card_cursor
                .and_then(|(ci, lx, ly)| (ci == idx).then_some((lx, ly)));
            let beam_phase = analyzing_overlay.map(|an| an.phase).unwrap_or(0.0);

            let card = div()
                .id(("ring-dir-card", idx))
                .relative()
                .w(px(card_w))
                .mt(px(lift_y))
                .cursor_pointer()
                .overflow_hidden()
                .rounded(px(16.))
                .bg(rgb(if is_absorbed { 0xf6faf8 } else { WHITE }).opacity(if is_absorbed {
                    0.78
                } else {
                    0.97
                }))
                .border_1()
                .border_color(rgb(if is_absorbed {
                    0xb7ead6
                } else if is_hov || is_extract || (is_sel && is_primary) {
                    spatial_ring::BRAND_ORANGE
                } else if is_sel {
                    spatial_ring::BRAND_ORANGE_BORDER
                } else {
                    spatial_ring::RING_LINE
                }))
                .shadow(vec![
                    BoxShadow::new(
                        px(0.),
                        px(if is_hov || is_extract {
                            14.
                        } else if is_sel {
                            10.
                        } else {
                            7.
                        }),
                        rgb(if is_hov || is_extract {
                            spatial_ring::BRAND_ORANGE
                        } else {
                            0x1f232b
                        })
                        .opacity(if is_absorbed {
                            0.025
                        } else if is_hov || is_extract {
                            0.14
                        } else if is_sel {
                            0.085
                        } else {
                            0.055
                        })
                        .into(),
                    )
                    .blur_radius(px(if is_hov || is_extract { 28. } else { 20. })),
                ])
                .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                    let lx = f32::from(ev.position.x) - card_left_x;
                    let ly = f32::from(ev.position.y) - (atlas::TOPBAR_H + guide_h + ask_h + top_y);
                    this.visual.mft_card_cursor = Some((idx, lx, ly));
                    if this.visual.ring_hovered != Some(idx) {
                        this.visual.ring_hovered = Some(idx);
                    }
                    cx.notify();
                }))
                .on_hover(cx.listener(move |this, hovered, _, cx| {
                    if *hovered {
                        this.visual.ring_hovered = Some(idx);
                    } else {
                        if this.visual.ring_hovered == Some(idx) {
                            this.visual.ring_hovered = None;
                        }
                        if this.visual.mft_card_cursor.is_some_and(|(ci, _, _)| ci == idx) {
                            this.visual.mft_card_cursor = None;
                        }
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if slot_is_dir && already_inspected {
                        this.open_product_path(slot_path.clone(), cx);
                    } else if slot_is_dir {
                        this.visual.inspect = Some(slot_path.clone());
                        cx.notify();
                    } else if let Some(entry_i) = slot_index {
                        this.visual.inspect = Some(slot_path.clone());
                        this.show(Some(Panel::Item(entry_i)), cx);
                    } else {
                        this.set_product_view(ProductView::Files, cx);
                    }
                }))
                // AIMRAN Cursor-Following Radial Spotlight on hovered directory card!
                .when(card_spot.is_some() && !is_absorbed, |c| {
                    c.child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, _| {
                                ai_dial::paint_card_spotlight(
                                    w,
                                    b,
                                    card_spot,
                                    spatial_ring::BRAND_ORANGE,
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                })
                // AIMRAN Orbiting Luminous Border Beam on the block currently being absorbed into progress bar!
                .when(is_extract, |c| {
                    c.child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, _| {
                                ai_dial::paint_border_beam(
                                    w,
                                    b,
                                    beam_phase,
                                    16.0,
                                    spatial_ring::BRAND_ORANGE,
                                    0.95,
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                })
                .child(
                    column()
                        .relative()
                        .w_full()
                        .px(px(16.))
                        .py(px(13.))
                        .gap(px(8.))
                        .child(
                            row()
                                .gap(px(11.))
                                .items_start()
                                .child(
                                    div()
                                        .size(px(32.))
                                        .pt(px(2.))
                                        .flex_shrink_0()
                                        .child(
                                            canvas(
                                                |_, _, _| (),
                                                move |b, _, w, _| {
                                                    spatial_ring::paint_folder_glyph(
                                                        w,
                                                        b,
                                                        is_sel || is_hov,
                                                    );
                                                },
                                            )
                                            .size_full(),
                                        ),
                                )
                                .child(
                                    column()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.))
                                        .child(
                                            row()
                                                .gap(px(6.))
                                                .items_center()
                                                .child(
                                                    strong(14.5)
                                                        .text_color(rgb(spatial_ring::RING_INK))
                                                        .truncate()
                                                        .child(slot.title.clone()),
                                                )
                                                .when(is_absorbed, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded_full()
                                                            .bg(rgb(0xd1fae5))
                                                            .text_size(px(10.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(0x047857))
                                                            .whitespace_nowrap()
                                                            .child("✓ 已吸纳"),
                                                    )
                                                })
                                                .when(is_extract, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded_full()
                                                            .bg(rgb(spatial_ring::BRAND_ORANGE_SOFT))
                                                            .text_size(px(10.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(spatial_ring::BRAND_ORANGE_TEXT))
                                                            .whitespace_nowrap()
                                                            .child("分析吸纳中…"),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(rgb(spatial_ring::RING_MUTED))
                                                .truncate()
                                                .child(slot.subtitle.clone()),
                                        )
                                        .child(
                                            row()
                                                .mt(px(3.))
                                                .gap(px(6.))
                                                .items_baseline()
                                                .child(
                                                    strong(17.5)
                                                        .font_family("Cascadia Mono")
                                                        .text_color(rgb(spatial_ring::RING_INK))
                                                        .whitespace_nowrap()
                                                        .child(bytes(slot.size)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(spatial_ring::RING_MUTED))
                                                        .whitespace_nowrap()
                                                        .child(format!("{:.1}%", slot.percent)),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .pt(px(18.))
                                        .child(icon(
                                            if is_absorbed {
                                                IconName::Check
                                            } else {
                                                IconName::ChevronRight
                                            },
                                            if is_absorbed {
                                                0x047857
                                            } else if is_hov || is_sel {
                                                spatial_ring::BRAND_ORANGE
                                            } else {
                                                0x9ca3af
                                            },
                                        )),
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
                                        .w(relative(bar_ratio))
                                        .rounded_full()
                                        .bg(rgb(if is_absorbed {
                                            0x229674
                                        } else if is_primary || is_hov || is_extract {
                                            spatial_ring::BRAND_ORANGE
                                        } else {
                                            slot.ring_color
                                        })),
                                ),
                        )
                        .when_some(slot.summary_line.clone(), |c, summary| {
                            c.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(spatial_ring::RING_MUTED))
                                    .truncate()
                                    .child(summary),
                            )
                        }),
                );

            let row_start = row_i as f32 * 0.14;
            let card_t = ((intro - row_start) / (1.0 - row_start).max(0.25)).clamp(0., 1.);
            let card_slide = (1.0 - card_t) * 38.0;
            let absorb_opacity = if let Some(at) = absorbed_t {
                if at < 0.55 {
                    1.0 - (at / 0.55) * 0.55
                } else {
                    0.45 + ((at - 0.55) / 0.45) * 0.25
                }
            } else {
                1.0
            };
            let mut holder = div()
                .absolute()
                .top(px(top_y))
                // Keep the card layout for the AI dial, but keep the approved
                // first screen focused on one central spatial instrument.
                .opacity(card_t * absorb_opacity * 0.0);
            if slot.is_left {
                holder = holder.left(px(card_margin_x + card_slide));
            } else {
                holder = holder.right(px(card_margin_x + card_slide));
            }
            stage = stage.child(holder.child(card));
        }

        // Center Dial Readout:
        // - During AI Analysis: clean percentage (`42%`) + `138 / 332 项` (ZERO overflow!)
        // - Otherwise: real disk used space / folder logical total
        let active_slot_badge = selected_slot
            .filter(|&i| i > 0)
            .and_then(|i| slots.get(i))
            .map(|s| format!("{} · {}", s.title, bytes(s.size)));

        let (dial_eyebrow, dial_main, dial_sub) =
            (None::<String>, center_primary, center_sub);

        stage = stage.child(
            column()
                .id("atlas-logical-caption")
                .absolute()
                .left(px(ring_cx - inner_r))
                .top(px(ring_cy - inner_r))
                .w(px(inner_r * 2.))
                .h(px(inner_r * 2.))
                .items_center()
                .justify_center()
                .gap(px(4.))
                .opacity(intro)
                .when_some(dial_eyebrow, |c, eye| {
                    c.child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(spatial_ring::BRAND_ORANGE_TEXT))
                            .whitespace_nowrap()
                            .child(eye),
                    )
                })
                .child(
                    strong(38.)
                        .font_family("Cascadia Mono")
                        .text_color(rgb(spatial_ring::RING_INK))
                        .whitespace_nowrap()
                        .child(dial_main),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(spatial_ring::RING_MUTED))
                        .whitespace_nowrap()
                        .child(dial_sub),
                )
                .when(page.busy() && !ai_analyzing, |c| {
                    c.child(
                        div()
                            .mt(px(4.))
                            .px(px(10.))
                            .py(px(2.))
                            .rounded_full()
                            .bg(rgb(spatial_ring::BRAND_ORANGE_SOFT))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(spatial_ring::BRAND_ORANGE_TEXT))
                                    .whitespace_nowrap()
                                    .child(tr!("已访问 {} 项", page.visited)),
                            ),
                    )
                })
                .when(!busy, |c| {
                    c.when_some(active_slot_badge, |c, badge| {
                        c.child(
                            div()
                                .mt(px(4.))
                                .px(px(10.))
                                .py(px(2.))
                                .rounded_full()
                                .bg(rgb(0xf4f2ec))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(spatial_ring::RING_INK))
                                        .whitespace_nowrap()
                                        .child(badge),
                                ),
                        )
                    })
                }),
        );

        // Radial leaders mirror the approved first-screen composition. Each
        // label reports the sector's logical size, never disk free/used space.
        for (idx, slot) in slots.iter().enumerate() {
            let (a0, a1) = spans[idx];
            let mid = ((a0 + a1) * 0.5).to_radians();
            let label_r = geom.outer_r + 42.0;
            let lx = ring_cx + label_r * mid.cos();
            let ly = ring_cy + label_r * mid.sin();
            let label_w = 138.0;
            let left = if mid.cos() > 0.25 {
                (lx + 8.0).min(vw - label_w - 10.0)
            } else if mid.cos() < -0.25 {
                (lx - label_w - 8.0).max(10.0)
            } else {
                (lx - label_w * 0.5).clamp(10.0, vw - label_w - 10.0)
            };
            let top = if mid.sin() > 0.25 {
                (ly + 5.0).min(stage_h - 42.0)
            } else if mid.sin() < -0.25 {
                (ly - 34.0).max(8.0)
            } else {
                (ly - 17.0).clamp(8.0, stage_h - 42.0)
            };
            let gb = slot.size as f64 / 1_073_741_824.0;
            let title = slot.title.clone();
            let value = format!("{gb:.1} GB");
            let is_hov = hovered_slot == Some(idx);
            stage = stage.child(
                column()
                    .id(("ring-radial-label", idx))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(label_w))
                    .opacity(intro)
                    .cursor_pointer()
                    .when(mid.cos() > 0.25, |s| s.items_start())
                    .when(mid.cos() < -0.25, |s| s.items_end())
                    .when(mid.cos().abs() <= 0.25, |s| s.items_center())
                    .on_hover(cx.listener(move |this, hov: &bool, _, cx| {
                        this.visual.ring_hovered = (*hov).then_some(idx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(spatial_ring::RING_INK))
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if is_hov {
                                spatial_ring::BRAND_ORANGE_TEXT
                            } else {
                                spatial_ring::RING_MUTED
                            }))
                            .whitespace_nowrap()
                            .child(value),
                    ),
            );
        }

        if configure_first {
            if let Some(form) = self.ai.form.as_ref() {
                let provider = form.config.provider.clone();
                let setup_left = ((vw - 980.0) * 0.5).max(18.0);
                let setup_width = (vw - setup_left * 2.0).min(980.0);
                let mut provider_button = |id: &'static str, text: &'static str| {
                    let selected = provider == id;
                    self.button("ai-setup-provider", id, text, cx)
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .bg(rgb(if selected {
                        spatial_ring::RING_INK
                    } else {
                        0xf4f2ec
                    }))
                    .text_color(rgb(if selected {
                        WHITE
                    } else {
                        spatial_ring::RING_MUTED
                    }))
                    .child(text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_ai(Some(id), cx);
                    }))
                };
                stage = stage.child(
                    row()
                        .id("overview-ai-setup")
                        .absolute()
                        .left(px(setup_left))
                        .top(px((stage_h - 88.0).max(12.0)))
                        .w(px(setup_width))
                        .h(px(78.))
                        .px(px(14.))
                        .gap(px(10.))
                        .items_end()
                        .rounded(px(12.))
                        .bg(rgb(WHITE).opacity(0.98))
                        .border_1()
                        .border_color(rgb(spatial_ring::RING_LINE))
                        .shadow(vec![
                            BoxShadow::new(
                                px(0.),
                                px(12.),
                                rgb(0x27272a).opacity(0.10).into(),
                            )
                            .blur_radius(px(22.)),
                        ])
                        .child(
                            column()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(spatial_ring::RING_MUTED))
                                        .child(tr!("服务商")),
                                )
                                .child(
                                    row()
                                        .gap(px(6.))
                                        .children([
                                            provider_button("deepseek", "DeepSeek"),
                                            provider_button("gemini", "Gemini"),
                                            provider_button("custom", "自定义"),
                                        ]),
                                ),
                        )
                        .child(
                            column()
                                .w(px(178.))
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(spatial_ring::RING_MUTED))
                                        .child(tr!("模型")),
                                )
                                .child(
                                    Input::new(&form.model)
                                        .small()
                                        .h(px(34.))
                                        .accessibility_id("overview-ai-model")
                                        .aria_label(tr!("模型")),
                                ),
                        )
                        .child(
                            column()
                                .w(px(178.))
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(spatial_ring::RING_MUTED))
                                        .child(tr!("密钥")),
                                )
                                .child(
                                    Input::new(&form.key)
                                        .small()
                                        .h(px(34.))
                                        .accessibility_id("overview-ai-key")
                                        .aria_label(tr!("密钥")),
                                ),
                        )
                        .child(
                            self.btn("overview-ai-test", tr!("测试连接"), cx)
                                .h(px(34.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(spatial_ring::RING_LINE))
                                .child(tr!("测试连接"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_action(true, cx);
                                })),
                        )
                        .child(
                            self.btn("overview-ai-save", tr!("保存并启用"), cx)
                                .h(px(34.))
                                .px(px(13.))
                                .rounded(px(8.))
                                .bg(rgb(spatial_ring::BRAND_ORANGE))
                                .text_color(rgb(WHITE))
                                .child(tr!("保存并启用"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_action(false, cx);
                                })),
                        ),
                );
            }
        }

        // Living Floating AI Spirit Orb Layer (spring-damped 2D fluid kinematics + comet tail!)
        if intro > 0.05 && !page.sample() {
            stage = stage.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        ai_dial::paint_floating_ai_entity(
                            w,
                            bounds,
                            mft_orb_pos,
                            mft_orb_vel,
                            &mft_orb_trail,
                            mft_orb_tether,
                            ai_dial::AiMood::BrandOrange,
                            orb_breath_phase,
                            mft_orb_pulse,
                            absorbed_blocks_count,
                            (absorbed_blocks_count as u64) * 1_800_000_000,
                            None,
                            None,
                            orb_hovered,
                        );
                    },
                )
                .absolute()
                .size_full(),
            );
        }

        // Clickable Floating AI Spirit Orb Hotspot + Sculpted Action Capsule (Demo-clean!)
        if !matches!(
            flow.stage,
            FlowStage::AwaitingConsent | FlowStage::Incomplete
        ) && !page.sample()
        {
            let orb_x = f32::from(orb_pt.x);
            let orb_y = f32::from(orb_pt.y);
            let beam_phase =
                (self.visual.dial.ai_agent.born_at.elapsed().as_secs_f32() / 3.2).fract();
            let cta_sheen_t = self.visual.dial.clean_btn_sheen_at.and_then(|t0| {
                let p = t0.elapsed().as_secs_f32() / ai_dial::SHEEN_SECS;
                (p < 1.0).then_some(p)
            });

            stage = stage.child(
                div()
                    .id("overview-spirit-orb-hit")
                    .absolute()
                    .left(px(mft_orb_pos.0 - 28.))
                    .top(px(mft_orb_pos.1 - 28.))
                    .size(px(56.))
                    .rounded_full()
                    .cursor_pointer()
                    .on_hover(cx.listener(|this, hov, _, cx| {
                        this.visual.orb_hovered = *hov;
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.ai.busy() {
                            this.open_ai(None, cx)
                        } else if this.page.busy() {
                            this.cancel(cx)
                        } else if flow_takeover {
                            this.flow_resume(cx)
                        } else if flow_guiding {
                            this.pause_tours_manual();
                            cx.notify();
                        } else if configure_first {
                            this.open_ai(None, cx)
                        } else {
                            this.scan_and_analyze_drive(w, cx)
                        }
                    })),
            );

            if ai_analyzing {
                // Zero-overlap centered live progress capsule directly beneath the growing progress ring!
                let pill_w = (vw - (card_margin_x + card_w) * 2.0 - 24.).clamp(260., 356.);
                let live_label = match self.ai.progress {
                    Some((done, total)) if total > 0 => {
                        format!(
                            "已吸纳 {} / {} 块 · {done}/{total}",
                            absorbed_blocks_count,
                            slots.len().max(1)
                        )
                    }
                    _ => tr!("全盘 AI 识别中 · 正在吸纳首块…").to_owned(),
                };
                stage = stage.child(
                    div()
                        .relative()
                        .absolute()
                        .left(px(ring_cx - pill_w * 0.5))
                        .top(px((ring_cy + geom.outer_r + 24.).min(stage_h - 56.)))
                        .w(px(pill_w))
                        .rounded_full()
                        .bg(rgb(WHITE).opacity(0.97))
                        .border_1()
                        .border_color(rgb(spatial_ring::BRAND_ORANGE_BORDER))
                        .shadow(vec![
                            BoxShadow::new(
                                px(0.),
                                px(10.),
                                rgb(spatial_ring::BRAND_ORANGE).opacity(0.14).into(),
                            )
                            .blur_radius(px(22.)),
                        ])
                        .overflow_hidden()
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |b, _, w, _| {
                                    ai_dial::paint_border_beam(
                                        w,
                                        b,
                                        beam_phase,
                                        20.0,
                                        spatial_ring::BRAND_ORANGE,
                                        0.92,
                                    );
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(
                            row()
                                .relative()
                                .h(px(40.))
                                .w_full()
                                .px(px(12.))
                                .gap(px(8.))
                                .items_center()
                                .child(
                                    icon(IconName::Sparkles, spatial_ring::BRAND_ORANGE)
                                        .with_size(px(14.)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(spatial_ring::RING_INK))
                                        .child(live_label),
                                )
                                .child(
                                    self.btn("analyzing-pause", tr!("暂停"), cx)
                                        .h(px(26.))
                                        .px(px(9.))
                                        .rounded_full()
                                        .bg(rgb(0xf4f2ec))
                                        .text_size(px(11.5))
                                        .text_color(rgb(spatial_ring::RING_INK))
                                        .child(tr!("暂停"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pause_ai(cx);
                                        })),
                                ),
                        ),
                );
            } else {
                // Clean, museum-grade single primary Brand-Orange CTA capsule with AIMRAN sheen!
                if page.busy() {
                    let scan_label = format!("重扫中 · 已访问 {} 项", page.visited);
                    stage = stage.child(
                        row()
                            .absolute()
                            .left(px(ring_cx - 118.))
                            .top(px((stage_h - 58.).max(12.)))
                            .h(px(46.))
                            .px(px(10.))
                            .gap(px(12.))
                            .items_center()
                            .rounded_full()
                            .bg(rgb(WHITE).opacity(0.97))
                            .border_1()
                            .border_color(rgb(spatial_ring::BRAND_ORANGE_BORDER))
                            .shadow(vec![
                                BoxShadow::new(
                                    px(0.),
                                    px(10.),
                                    rgb(0x27272a).opacity(0.10).into(),
                                )
                                .blur_radius(px(20.)),
                            ])
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(spatial_ring::RING_MUTED))
                                    .whitespace_nowrap()
                                    .child(scan_label),
                            )
                            .child(
                                self.btn("rescan-stop-fixed", tr!("停止"), cx)
                                    .h(px(34.))
                                    .px(px(15.))
                                    .rounded_full()
                                    .bg(rgb(spatial_ring::BRAND_ORANGE))
                                    .text_color(rgb(WHITE))
                                    .child(tr!("停止"))
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                            ),
                    );
                }
                stage = stage.child(
                    row()
                        .absolute()
                        .left(px((orb_x + 30.).min(vw - 260.)))
                        .top(px((orb_y - 20.).min(stage_h - 56.)))
                        .gap(px(8.))
                        .items_center()
                        .opacity(intro)
                        .child(
                            div()
                                .relative()
                                .rounded(px(12.))
                                .overflow_hidden()
                                .bg(rgb(WHITE).opacity(0.97))
                                .border_1()
                                .border_color(rgb(spatial_ring::RING_LINE))
                                .p(px(10.))
                                .gap(px(7.))
                                .shadow(vec![
                                    BoxShadow::new(
                                        px(0.),
                                        px(10.),
                                        rgb(0x27272a).opacity(0.10).into(),
                                    )
                                    .blur_radius(px(20.)),
                                ])
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(spatial_ring::RING_INK))
                                        .whitespace_nowrap()
                                        .child(bubble_copy),
                                )
                                .child(
                                    self.btn("agent-scan", hero_label.clone(), cx)
                                        .bg(rgb(spatial_ring::BRAND_ORANGE))
                                        .text_color(rgb(WHITE))
                                        .h(px(32.))
                                        .px(px(14.))
                                        .rounded(px(8.))
                                        .gap(px(7.))
                                        .shadow(vec![
                                            BoxShadow::new(
                                                px(0.),
                                                px(10.),
                                                rgb(spatial_ring::BRAND_ORANGE)
                                                    .opacity(0.30)
                                                    .into(),
                                            )
                                            .blur_radius(px(22.)),
                                        ])
                                        .hover(|s| s.bg(rgb(spatial_ring::BRAND_ORANGE_HOVER)))
                                        .on_hover(cx.listener(|this, hov, _, cx| {
                                            this.visual.orb_hovered = *hov;
                                            if *hov {
                                                this.visual.dial.clean_btn_sheen_at =
                                                    Some(std::time::Instant::now());
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon(IconName::Sparkles, WHITE).with_size(px(14.5)))
                                        .child(strong(13.).whitespace_nowrap().child(hero_label))
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            if this.ai.busy() {
                                                this.open_ai(None, cx)
                                            } else if this.page.busy() {
                                                this.cancel(cx)
                                            } else if flow_takeover {
                                                this.flow_resume(cx)
                                            } else if flow_guiding {
                                                this.pause_tours_manual();
                                                cx.notify();
                                            } else if configure_first {
                                                this.open_ai(None, cx)
                                            } else {
                                                this.scan_and_analyze_drive(w, cx)
                                            }
                                        })),
                                )
                                .when_some(cta_sheen_t, |wrap, st| {
                                    wrap.child(
                                        canvas(
                                            |_, _, _| (),
                                            move |b, _, w, _| {
                                                ai_dial::paint_button_sheen(w, b, st);
                                            },
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                }),
                        )
                        .when(!waiting_for_scan && !busy && growth_total > 0, |r| {
                            r.child(
                                self.btn("overview-growth", tr!("最近增长"), cx)
                                    .h(px(34.))
                                    .px(px(11.))
                                    .rounded_full()
                                    .bg(rgb(WHITE).opacity(0.92))
                                    .border_1()
                                    .border_color(rgb(spatial_ring::RING_LINE))
                                    .text_color(rgb(spatial_ring::RING_MUTED))
                                    .gap(px(5.))
                                    .child(tr!("最近增长"))
                                    .child(
                                        strong(11.5)
                                            .text_color(rgb(spatial_ring::BRAND_ORANGE_TEXT))
                                            .child(format!("+{}", bytes(growth_total))),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_product_view(ProductView::Growth, cx)
                                    })),
                            )
                        })
                        .when(flow_jump, |r| {
                            r.child(
                                self.btn("flow-return", tr!("返回带看"), cx)
                                    .h(px(34.))
                                    .px(px(10.))
                                    .rounded_full()
                                    .bg(rgb(WHITE).opacity(0.92))
                                    .border_1()
                                    .border_color(rgb(spatial_ring::RING_LINE))
                                    .child(tr!("返回带看"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.flow_return_to_target(window, cx)
                                    })),
                            )
                        })
                        .when(self.can_go_back(), |r| {
                            r.child(
                                self.btn("atlas-back", tr!("返回"), cx)
                                    .h(px(34.))
                                    .px(px(10.))
                                    .rounded_full()
                                    .bg(rgb(WHITE).opacity(0.92))
                                    .border_1()
                                    .border_color(rgb(spatial_ring::RING_LINE))
                                    .child(icon(IconName::ArrowLeft, spatial_ring::RING_MUTED))
                                    .on_click(cx.listener(|this, _, w, cx| this.go_back(w, cx))),
                            )
                        }),
                );
            }
        }

        let band: Option<AnyElement> = if let Some(prompt) = prompt {
            Some(prompt.into_any_element())
        } else if show_flow_band {
            flow.bar
                .clone()
                .map(|bar| self.flow_band(&flow, &bar, cx).into_any_element())
        } else {
            None
        };
        column()
            .id("overview")
            .size_full()
            .overflow_hidden()
            .relative()
            .top(px(offset.y))
            .opacity(1. - offset.fade)
            .bg(rgb(spatial_ring::BG_PEARL))
            .when(flow_guiding, |s| {
                s.child(self.overview_guide_prompt(guide_h, cx))
            })
            .when(inline_ask, |s| s.child(self.question_bar(cx)))
            .child(stage)
            .when_some(band, |s, b| s.child(b))
            .into_any_element()
    }

    fn overview_guide_prompt(&self, height: f32, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let Some(tour) = self.studio_tour() else {
            return column().into_any_element();
        };
        let Some(group) = tour.current() else {
            return column().into_any_element();
        };
        let item = self
            .visual
            .inspect
            .as_ref()
            .and_then(|path| group.items.iter().find(|item| &item.path == path))
            .unwrap_or(&group.items[0]);
        let question = match group.advice {
            Some(Advice::Clean) => tr!("这组可以清理，要纳入清理方案吗？"),
            Some(Advice::Suggested) => tr!("还需要这组内容吗？"),
            _ => tr!("证据还不够，先保留这组吗？"),
        };
        let detail = group.reasons.get(&item.path).map(|(reason, impact)| {
            if impact.is_empty() {
                reason.clone()
            } else {
                tr!("{} · 影响：{}", reason, impact)
            }
        });
        let path = item.path.clone();
        let browse = if item.is_dir {
            path.clone()
        } else {
            path.parent().unwrap_or(&path).to_path_buf()
        };
        let focus_label = if group.items.len() > 1 {
            &group.title
        } else {
            &item.name
        };
        column()
            .id("atlas-guide-prompt")
            .h(px(height))
            .flex_shrink_0()
            .mx(px(18.))
            .px(px(14.))
            .py(px(8.))
            .gap(px(4.))
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(TINT))
            .child(
                row()
                    .gap(px(7.))
                    .items_center()
                    .child(spark(ORANGE, 16.))
                    .child(strong(14.).child(question))
                    .child(div().min_w_0().truncate().child(focus_label.clone()))
                    .child(strong(12.).child(bytes(group.bytes)))
                    .child(div().flex_1())
                    .child(
                        self.secondary("guide-open-files", tr!("打开所在目录"), cx)
                            .h(px(25.))
                            .px(px(7.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_product_path(browse.clone(), cx)
                            })),
                    )
                    .child(
                        self.secondary("guide-plan", tr!("清理方案"), cx)
                            .h(px(25.))
                            .px(px(7.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_question();
                                this.visual.plan = true;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("atlas-guide-path")
                    .text_size(px(11.5))
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child(display_path(&path)),
            )
            .when_some(detail, |s, text| {
                s.child(
                    div()
                        .id("atlas-guide-evidence")
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .child(text),
                )
            })
            .into_any_element()
    }

    /// Narrow flow-driven progress / decision band. It reads only the
    /// `FlowView` / `FlowBar` contract (status, target, plan bytes, actions)
    /// and routes every action through the flow owner's callbacks. Consent
    /// and retry prompts are rendered by `flow_prompt_bar` above this path.
    fn flow_band(&self, flow: &FlowView, bar: &FlowBar, cx: &mut Context<Self>) -> Div {
        let tour = self.studio_tour();
        let groups_len = tour.map(|t| t.groups.len()).unwrap_or(0);
        let fraction = if let Some((done, total)) = self.ai.progress {
            if total > 0 {
                Some((done as f32 / total as f32).clamp(0., 1.))
            } else {
                None
            }
        } else if flow.stage == FlowStage::Guiding {
            if let Some(t) = tour {
                if groups_len > 0 {
                    let advance = if t.revisiting {
                        0.
                    } else if self.visual.reduced {
                        1.
                    } else {
                        SLIDE.sample(self.visual.phase)
                    };
                    Some(((t.index as f32 + advance) / groups_len as f32).clamp(0., 1.))
                } else {
                    None
                }
            } else {
                None
            }
        } else if flow.stage == FlowStage::Plan {
            Some(1.)
        } else {
            None
        };
        let detail = if bar.detail.is_empty() {
            bar.title.clone()
        } else {
            format!("{} · {}", bar.title, bar.detail)
        };
        let progress = atlas::AtlasProgress {
            label: flow.status.clone(),
            detail,
            fraction,
            target: flow.target.clone(),
            plan_bytes: Some(self.flow_selection_bytes()),
            busy: matches!(
                flow.stage,
                FlowStage::Scanning | FlowStage::Analyzing | FlowStage::Cleanup
            ),
            pulse: self.visual.pulse,
        };
        let current = tour.and_then(|t| t.current()).map(|g| {
            (
                g.key.clone(),
                g.bytes,
                g.advice,
                g.items.len(),
                g.items.first().is_some_and(|e| e.is_dir),
                g.items.first().map(|e| e.path.clone()),
            )
        });
        let include_allowed = matches!(
            current.as_ref().and_then(|g| g.2),
            Some(Advice::Clean | Advice::Suggested)
        );
        let includes = tour.is_some_and(|t| t.current().is_some_and(|g| t.includes(g)));
        let mut controls = row().gap(px(6.)).items_center();
        for action in &bar.actions {
            let element: Option<AnyElement> = match action {
                FlowAction::ConsentOnce => Some(
                    self.btn("flow-consent-once", tr!("仅本次分析"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(ORANGE))
                        .text_color(rgb(WHITE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!("仅本次分析"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.flow_consent_choice(ConsentChoice::OneTime, cx)
                        }))
                        .into_any_element(),
                ),
                FlowAction::ConsentAlways => Some(
                    self.btn("flow-consent-always", tr!("此范围以后自动分析"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .child(tr!("此范围以后自动分析"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.flow_consent_choice(ConsentChoice::Always, cx)
                        }))
                        .into_any_element(),
                ),
                FlowAction::ConsentLocal => Some(
                    self.btn("flow-consent-local", tr!("仅本地浏览"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .text_color(rgb(MUTED))
                        .child(tr!("仅本地浏览"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.flow_consent_choice(ConsentChoice::LocalOnly, cx)
                        }))
                        .into_any_element(),
                ),
                FlowAction::RetryMissing => Some(
                    self.btn("flow-retry-missing", tr!("仅重试缺失项"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(ORANGE))
                        .text_color(rgb(WHITE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!("仅重试缺失项"))
                        .on_click(cx.listener(|this, _, _, cx| this.flow_retry_missing(cx)))
                        .into_any_element(),
                ),
                FlowAction::OpenAi => Some(
                    self.btn("flow-open-ai", tr!("打开 AI 面板"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .child(tr!("打开 AI 面板"))
                        .on_click(cx.listener(|this, _, _, cx| this.open_ai(None, cx)))
                        .into_any_element(),
                ),
                FlowAction::PauseAnalysis => Some(
                    self.btn("flow-pause-analysis", tr!("停止"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .child(tr!("停止"))
                        .on_click(cx.listener(|this, _, _, cx| this.pause_ai(cx)))
                        .into_any_element(),
                ),
                FlowAction::ResumeFlow => Some(
                    self.secondary("flow-resume", tr!("继续带看"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .on_click(cx.listener(|this, _, _, cx| this.flow_resume(cx)))
                        .into_any_element(),
                ),
                FlowAction::Include if include_allowed => current.as_ref().map(|g| {
                    let key = g.0.clone();
                    let label = if includes {
                        tr!("确认纳入方案 · {}", bytes(g.1))
                    } else {
                        tr!("纳入方案 · {}", bytes(g.1))
                    };
                    self.btn("guide-add", label.clone(), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(ORANGE))
                        .text_color(rgb(WHITE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .hover(|s| s.bg(rgb(LIGHT.orange_hover)))
                        .child(label.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let key = key.clone();
                            this.change_guide(
                                move |t| {
                                    t.choose(&key, Choice::Include);
                                    t.next();
                                },
                                cx,
                            )
                        }))
                        .into_any_element()
                }),
                FlowAction::Keep => current.as_ref().map(|g| {
                    let key = g.0.clone();
                    let label = if g.3 == 1 && !g.4 {
                        tr!("保留文件")
                    } else if g.3 == 1 {
                        tr!("留在原处")
                    } else {
                        tr!("保留这组")
                    };
                    self.btn("guide-keep", label, cx)
                        .h(px(30.))
                        .px(px(10.))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let key = key.clone();
                            this.change_guide(
                                move |t| {
                                    t.choose(&key, Choice::Keep);
                                    t.next();
                                },
                                cx,
                            )
                        }))
                        .into_any_element()
                }),
                FlowAction::Later => current.as_ref().map(|g| {
                    let key = g.0.clone();
                    self.btn("guide-later", tr!("稍后再看"), cx)
                        .h(px(30.))
                        .px(px(8.))
                        .text_color(rgb(MUTED))
                        .child(tr!("稍后再看"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let key = key.clone();
                            this.change_guide(
                                move |t| {
                                    t.choose(&key, Choice::Later);
                                    t.next();
                                },
                                cx,
                            )
                        }))
                        .into_any_element()
                }),
                FlowAction::Next => Some(
                    self.secondary("guide-next", tr!("下一组"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .on_click(cx.listener(|this, _, _, cx| this.change_guide(|t| t.next(), cx)))
                        .into_any_element(),
                ),
                FlowAction::OpenPlan => Some(
                    self.secondary("guide-plan", tr!("清理方案"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.visual.plan = true;
                            this.visual.restart_motion();
                            this.navigation = motion::Reveal::new(0., 9.);
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                FlowAction::PreviewSelection => Some(
                    self.btn("flow-preview", tr!("清理预览"), cx)
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(ORANGE))
                        .text_color(rgb(WHITE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!("清理预览"))
                        .on_click(cx.listener(|this, _, _, cx| this.flow_open_active_preview(cx)))
                        .into_any_element(),
                ),
                _ => None,
            };
            if let Some(element) = element {
                controls = controls.child(element);
            }
        }
        // Same-group multi-file Keep/Include entry reuses the existing guide
        // detail (each item uses change_guide_item -> explicit plan sync).
        if flow.stage == FlowStage::Guiding
            && let Some(g) = tour.and_then(|t| t.current())
            && let Some(path) = g.items.first().map(|entry| entry.path.clone())
        {
            controls = controls.child(
                self.btn("guide-detail", tr!("明细"), cx)
                    .h(px(30.))
                    .px(px(8.))
                    .child(tr!("明细"))
                    .tooltip(|w, cx| Tooltip::new(tr!("展开明细")).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_question();
                        this.visual.inspect = None;
                        this.visual.compare_open = Some(path.clone());
                        this.visual.restart_motion();
                        cx.notify();
                    })),
            );
        }
        atlas::band_shell(&progress, controls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dashao_huo::scan::Update;

    fn entry(page_path: &Path, name: &str, size: u64, advice: Advice) -> model::Entry {
        model::Entry {
            name: name.into(),
            path: page_path.join(name),
            is_dir: true,
            size,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice,
        }
    }

    #[core::prelude::v1::test]
    fn largest_direct_ignores_nested_findings() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            entry(&root, "small", 10, Advice::Review),
            entry(&root, "big", 900, Advice::Review),
            entry(&root.join("big"), "nested", 5000, Advice::Review),
        ]));
        let largest = largest_direct(&page, 8);
        assert_eq!(largest[0], 1);
        assert_eq!(largest.len(), 2);
    }

    #[core::prelude::v1::test]
    fn outermost_advice_does_not_double_count_descendants() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            entry(&root, "cache", 300, Advice::Clean),
            entry(&root.join("cache"), "child", 100, Advice::Clean),
            entry(&root, "other", 50, Advice::Clean),
        ]));
        for entry in &mut page.entries {
            entry.advice = Advice::Clean;
        }
        page.apply(Update::Done);
        for entry in &mut page.entries {
            entry.advice = Advice::Clean;
        }
        assert_eq!(outermost_advice(&page, Advice::Clean), (350, 2));
    }

    #[core::prelude::v1::test]
    fn percent_text_stays_bounded() {
        assert_eq!(percent_text(0.), "0.0");
        assert_eq!(percent_text(0.5), "50.0");
        assert_eq!(percent_text(1.), "100.0");
        assert_eq!(percent_text(2.), "100.0");
    }

    #[core::prelude::v1::test]
    fn takeover_focus_never_falls_back_to_old_tour_target() {
        let old = PathBuf::from(r"Q:\A");
        let manual = PathBuf::from(r"Q:\B");
        let mut flow = FlowView {
            stage: FlowStage::Takeover,
            target: None,
            ..FlowView::default()
        };
        assert_eq!(overview_focus(&flow, Some(old.clone())), None);
        flow.target = Some(manual.clone());
        assert_eq!(overview_focus(&flow, Some(old.clone())), Some(manual));
        flow.stage = FlowStage::Guiding;
        flow.target = None;
        assert_eq!(overview_focus(&flow, Some(old.clone())), None);
        flow.stage = FlowStage::Idle;
        assert_eq!(
            overview_focus(&flow, Some(old)),
            Some(PathBuf::from(r"Q:\A"))
        );
    }
}
