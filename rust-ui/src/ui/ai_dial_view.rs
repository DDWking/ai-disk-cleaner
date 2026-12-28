//! Production Plan C: Compact 32% Precision Radar Dial + 64% Living 2-Column Fluid Card Wall
//! + Roaming Sovereign Floating AI Spirit Orb + Chain Swallow + Belly Vault + Panorama Batch Bar.
//! Rendered directly inside `空间概览` (`Overview`) whenever `FlowStage::Guiding` is active,
//! preserving the strictly 2-tab topbar (`空间概览` | `列表视图`) and 100% real `Tour` /
//! `explicit_plan` / `flow_open_active_preview` safety invariants (never pre-checked!).
use super::ai_dial::{
    self, AiDialGeometry, DepartingSector, DialBatch, DialSectorDraw, HoverIntent,
};
use super::spatial_ring::{
    BG_PEARL, BRAND_ORANGE, BRAND_ORANGE_BORDER, BRAND_ORANGE_BRIGHT, BRAND_ORANGE_HOVER,
    BRAND_ORANGE_SOFT, BRAND_ORANGE_TEXT, RING_INK, RING_LINE, RING_MUTED,
};
use super::*;
use crate::proactive::{Choice, Tour};
use std::time::Instant;

impl Browser {
    fn dial_sector_span_for(&self, tour: &Tour, group_idx: usize) -> Option<(f32, f32)> {
        let batches = ai_dial::build_dial_batches(tour);
        let b_idx = ai_dial::batch_index_for_group(&batches, group_idx);
        let batch = batches.get(b_idx)?;
        let sizes: Vec<u64> = batch
            .group_indices
            .iter()
            .map(|&gi| tour.groups[gi].bytes)
            .collect();
        let spans = ai_dial::compute_dial_sectors(&sizes);
        let local_i = batch
            .group_indices
            .iter()
            .position(|&gi| gi == group_idx)?;
        let rot = self.visual.dial.current_rotation();
        spans.get(local_i).map(|&(a0, a1)| (a0 + rot, a1 + rot))
    }

    fn wall_card_rect(pos_in_batch: usize, geom: AiDialGeometry, header_h: f32) -> (f32, f32, f32, f32) {
        let gap = 12.0_f32;
        let col_w = ((geom.card_w - gap) * 0.5).max(200.0);
        let row_h = 158.0_f32;
        let col = (pos_in_batch % 2) as f32;
        let row = (pos_in_batch / 2) as f32;
        let x = geom.card_left + col * (col_w + gap);
        let y = 16.0 + header_h + row * (row_h + gap);
        (x, y, col_w, row_h)
    }

    pub(super) fn dial_include_current_from_window(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some((gi, pos)) = self.studio_tour().and_then(|t| {
            let batches = ai_dial::build_dial_batches(t);
            let bi = ai_dial::batch_index_for_group(&batches, t.index);
            let pos = batches
                .get(bi)?
                .group_indices
                .iter()
                .position(|&x| x == t.index)
                .unwrap_or(0);
            Some((t.index, pos))
        }) else {
            return;
        };
        let vw = f32::from(window.viewport_size().width).max(800.);
        let vh = f32::from(window.viewport_size().height).max(500.);
        let stage_h = (vh - atlas::TOPBAR_H - 68.).max(340.);
        let geom = AiDialGeometry::for_bounds(Bounds::new(Point::default(), size(px(vw), px(stage_h))));
        let card_rect = Self::wall_card_rect(pos, geom, 102.0);
        let blade_tip = (
            f32::from(geom.center.x) + geom.outer_r + geom.protrude_extra + 10.0,
            f32::from(geom.center.y),
        );
        self.dial_include_group(gi, card_rect, blade_tip, cx);
    }

    pub(super) fn dial_include_group(
        &mut self,
        group_idx: usize,
        card_rect: (f32, f32, f32, f32),
        sector_origin: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        let Some(tour) = self.studio_tour() else {
            return;
        };
        let Some(group) = tour.groups.get(group_idx) else {
            return;
        };
        if !matches!(group.advice, Some(Advice::Clean | Advice::Suggested)) {
            return;
        }
        let key = group.key.clone();
        let item_count = group.items.len();
        let span = self.dial_sector_span_for(tour, group_idx);
        let batches = ai_dial::build_dial_batches(tour);
        let bi = ai_dial::batch_index_for_group(&batches, group_idx);
        let next_undecided_in_batch = batches.get(bi).and_then(|b| {
            b.group_indices.iter().copied().find(|&gi| {
                gi != group_idx && ai_dial::group_resolution(tour, &tour.groups[gi]).is_none()
            })
        });

        let now = Instant::now();
        if let Some((a0, a1)) = span {
            self.visual.dial.departing_sector = Some((a0, a1, true, now));
        }
        self.visual.dial.hover_intent = HoverIntent::None;
        self.visual
            .dial
            .ai_agent
            .begin_absorb(card_rect, sector_origin, item_count);

        self.change_guide(
            move |t| {
                t.choose(&key, Choice::Include);
                if let Some(next_gi) = next_undecided_in_batch {
                    t.index = next_gi;
                } else {
                    t.index = group_idx;
                }
                t.finished = false;
            },
            cx,
        );
    }

    pub(super) fn dial_keep_group(&mut self, group_idx: usize, cx: &mut Context<Self>) {
        let Some(tour) = self.studio_tour() else {
            return;
        };
        let Some(group) = tour.groups.get(group_idx) else {
            return;
        };
        let key = group.key.clone();
        let span = self.dial_sector_span_for(tour, group_idx);
        let batches = ai_dial::build_dial_batches(tour);
        let bi = ai_dial::batch_index_for_group(&batches, group_idx);
        let next_undecided_in_batch = batches.get(bi).and_then(|b| {
            b.group_indices.iter().copied().find(|&gi| {
                gi != group_idx && ai_dial::group_resolution(tour, &tour.groups[gi]).is_none()
            })
        });

        let now = Instant::now();
        if let Some((a0, a1)) = span {
            self.visual.dial.departing_sector = Some((a0, a1, false, now));
        }
        self.visual.dial.hover_intent = HoverIntent::None;
        self.visual.dial.ai_agent.begin_shield_pulse();

        self.change_guide(
            move |t| {
                t.choose(&key, Choice::Keep);
                if let Some(next_gi) = next_undecided_in_batch {
                    t.index = next_gi;
                } else {
                    t.index = group_idx;
                }
                t.finished = false;
            },
            cx,
        );
    }

    pub(super) fn dial_keep_current(&mut self, cx: &mut Context<Self>) {
        if let Some(gi) = self.studio_tour().map(|t| t.index) {
            self.dial_keep_group(gi, cx);
        }
    }

    fn dial_keep_all_in_batch(&mut self, batch_group_indices: Vec<usize>, cx: &mut Context<Self>) {
        let Some(tour) = self.studio_tour() else {
            return;
        };
        let keys: Vec<String> = batch_group_indices
            .iter()
            .filter_map(|&gi| {
                let g = tour.groups.get(gi)?;
                ai_dial::group_resolution(tour, g)
                    .is_none()
                    .then(|| g.key.clone())
            })
            .collect();
        if keys.is_empty() {
            return;
        }
        let now = Instant::now();
        self.visual.dial.cleared_pulse_at = Some(now);
        self.visual.dial.ai_agent.begin_shield_pulse();
        self.visual.dial.chain_swallow_queue.clear();
        self.change_guide(
            move |t| {
                for key in keys {
                    t.choose(&key, Choice::Keep);
                }
                t.finished = false;
            },
            cx,
        );
    }

    fn dial_begin_chain_swallow(
        &mut self,
        batch_group_indices: &[usize],
        geom: AiDialGeometry,
        header_h: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(tour) = self.studio_tour() else {
            return;
        };
        let mut queue: Vec<(usize, usize)> = Vec::new();
        for (pos, &gi) in batch_group_indices.iter().enumerate() {
            if let Some(g) = tour.groups.get(gi)
                && matches!(g.advice, Some(Advice::Clean | Advice::Suggested))
                && ai_dial::group_resolution(tour, g).is_none()
            {
                queue.push((gi, pos));
            }
        }
        if queue.is_empty() {
            return;
        }
        let (first_gi, first_pos) = queue.remove(0);
        self.visual.dial.chain_swallow_queue = queue;
        self.visual.dial.chain_swallow_last_at = Instant::now();
        self.visual.dial.hovered_wall_group = None;
        let card_rect = Self::wall_card_rect(first_pos, geom, header_h);
        let blade_tip = (
            f32::from(geom.center.x) + geom.outer_r + geom.protrude_extra + 10.0,
            f32::from(geom.center.y),
        );
        self.dial_include_group(first_gi, card_rect, blade_tip, cx);
    }

    fn dial_restore_group(
        &mut self,
        group_idx: usize,
        spit_target: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self
            .studio_tour()
            .and_then(|t| t.groups.get(group_idx).map(|g| g.key.clone()))
        else {
            return;
        };
        if let Some(pt) = spit_target {
            self.visual.dial.ai_agent.begin_spit_back(pt);
        }
        self.change_guide(
            move |t| {
                t.clear_group_choice(&key);
            },
            cx,
        );
    }

    pub(super) fn dial_undo(&mut self, cx: &mut Context<Self>) {
        let span = self
            .studio_tour()
            .and_then(|t| self.dial_sector_span_for(t, t.index));
        if let Some((a0, a1)) = span {
            self.visual.dial.rewinding_sector = Some((a0, a1, true, Instant::now()));
        }
        self.visual.dial.hover_intent = HoverIntent::None;
        self.visual.dial.chain_swallow_queue.clear();
        self.change_guide(
            |t| {
                t.undo();
            },
            cx,
        );
    }

    fn dial_jump_to_group(&mut self, group_idx: usize, radar: bool, cx: &mut Context<Self>) {
        self.visual.dial.hover_intent = HoverIntent::None;
        self.visual.dial.orb_vault_open = false;
        self.visual.dial.hovered_wall_group = None;
        self.visual.dial.chain_swallow_queue.clear();
        if radar {
            self.visual.dial.radar_slice_at = Instant::now();
        }
        self.change_guide(
            move |t| {
                if group_idx < t.groups.len() {
                    t.index = group_idx;
                    t.finished = false;
                    t.revisiting = false;
                    t.expanded = false;
                }
            },
            cx,
        );
    }

    fn dial_focus_group_silent(&mut self, group_idx: usize) {
        if let Some(drive) = self.current_drive_root()
            && let Some(t) = self.tours.get_mut(&drive)
            && group_idx < t.groups.len()
        {
            t.index = group_idx;
            t.finished = false;
        }
    }

    pub(super) fn render_ai_dial_stage(
        &mut self,
        offset: motion::Offset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Step staggered Chain Swallow queue (every 155ms, next card flies into Spirit Orb!)
        if !self.visual.dial.chain_swallow_queue.is_empty() {
            if self.visual.dial.chain_swallow_last_at.elapsed().as_secs_f32() >= 0.155 {
                let (next_gi, next_pos) = self.visual.dial.chain_swallow_queue.remove(0);
                self.visual.dial.chain_swallow_last_at = Instant::now();
                let vw0 = f32::from(window.viewport_size().width).max(800.);
                let vh0 = f32::from(window.viewport_size().height).max(500.);
                let st_h0 = (vh0 - atlas::TOPBAR_H - 68.).max(340.);
                let g0 = AiDialGeometry::for_bounds(Bounds::new(
                    Point::default(),
                    size(px(vw0), px(st_h0)),
                ));
                let rect = Self::wall_card_rect(next_pos, g0, 102.0);
                let tip = (
                    f32::from(g0.center.x) + g0.outer_r + g0.protrude_extra + 10.0,
                    f32::from(g0.center.y),
                );
                self.dial_include_group(next_gi, rect, tip, cx);
            }
            window.request_animation_frame();
        }

        let Some(tour_ref) = self.studio_tour() else {
            return column().into_any_element();
        };

        let batches: Vec<DialBatch> = ai_dial::build_dial_batches(tour_ref);
        if batches.is_empty() {
            return column().into_any_element();
        }
        let active_batch_idx = ai_dial::batch_index_for_group(&batches, tour_ref.index);
        let active_batch = batches[active_batch_idx].clone();
        let active_group_idx = tour_ref.index.min(tour_ref.groups.len().saturating_sub(1));
        let tour_gen = tour_ref.generation;
        let protected_count = tour_ref.excluded.0;

        // Real plan totals for Spirit Orb Belly Vault & real-time relief gauge
        let plan_entries: Vec<(usize, PathBuf, String, u64)> = tour_ref
            .plan_items()
            .into_iter()
            .map(|(gi, e)| (gi, e.path.clone(), e.name.clone(), e.size))
            .collect();
        let plan_count = plan_entries.len();
        let plan_bytes = tour_ref.plan_bytes();

        // Compute proportional dial sectors for the active batch
        let batch_sizes: Vec<u64> = active_batch
            .group_indices
            .iter()
            .map(|&gi| tour_ref.groups[gi].bytes)
            .collect();
        let batch_total_bytes: u64 = batch_sizes.iter().copied().sum::<u64>();
        let sector_spans = ai_dial::compute_dial_sectors(&batch_sizes);
        let local_focus_idx = active_batch
            .group_indices
            .iter()
            .position(|&gi| gi == active_group_idx)
            .unwrap_or(0);

        // Snapshot all cards in the active batch for the 2-column Fluid Card Wall!
        struct WallCardSnap {
            group_idx: usize,
            primary_name: String,
            title: String,
            subtitle_path: String,
            primary_path: Option<PathBuf>,
            bytes: u64,
            item_count: usize,
            advice: Option<Advice>,
            include_allowed: bool,
            resolution: Option<bool>, // Some(true)=included, Some(false)=kept, None=undecided
            reason: String,
            impact: String,
        }

        let mut wall_cards: Vec<WallCardSnap> = Vec::with_capacity(active_batch.group_indices.len());
        let mut resolved_in_batch = 0usize;
        let mut rem_adopt_count = 0usize;
        let mut rem_adopt_bytes = 0u64;
        let mut slot_plan_count = 0usize;
        let mut slot_plan_bytes = 0u64;

        for &gi in &active_batch.group_indices {
            let g = &tour_ref.groups[gi];
            let res = ai_dial::group_resolution(tour_ref, g);
            let include_allowed = matches!(g.advice, Some(Advice::Clean | Advice::Suggested));
            match res {
                Some(true) => {
                    resolved_in_batch += 1;
                    slot_plan_count += 1;
                    slot_plan_bytes = slot_plan_bytes.saturating_add(g.bytes);
                }
                Some(false) => {
                    resolved_in_batch += 1;
                }
                None => {
                    if include_allowed {
                        rem_adopt_count += 1;
                        rem_adopt_bytes = rem_adopt_bytes.saturating_add(g.bytes);
                    }
                }
            }
            let primary_path = g.items.first().map(|e| e.path.clone());
            let primary_name = g
                .items
                .first()
                .map(|e| e.name.clone())
                .unwrap_or_else(|| g.title.clone());
            let subtitle_path = primary_path
                .as_ref()
                .map(|p| display_path(p).replace('\u{200b}', ""))
                .unwrap_or_default();
            let (reason, impact) = primary_path
                .as_ref()
                .and_then(|p| g.reasons.get(p))
                .cloned()
                .unwrap_or_default();
            wall_cards.push(WallCardSnap {
                group_idx: gi,
                primary_name,
                title: g.title.clone(),
                subtitle_path,
                primary_path,
                bytes: g.bytes,
                item_count: g.items.len(),
                advice: g.advice,
                include_allowed,
                resolution: res,
                reason,
                impact,
            });
        }

        let batch_total_items = active_batch.group_indices.len();
        let batch_remaining = batch_total_items.saturating_sub(resolved_in_batch);
        let batch_done_ratio = if batch_total_items == 0 {
            1.0
        } else {
            resolved_in_batch as f32 / batch_total_items as f32
        };
        let focused_bytes = tour_ref.groups[active_group_idx].bytes;

        // Snapshot bottom panorama batch pills + find next undecided batch
        let mut next_undecided_batch: Option<(usize, String, usize)> = None;
        let max_batch_bytes = batches
            .iter()
            .map(|b| {
                b.group_indices
                    .iter()
                    .fold(0u64, |acc, &gi| acc.saturating_add(tour_ref.groups[gi].bytes))
            })
            .max()
            .unwrap_or(1)
            .max(1);

        let batch_pills: Vec<(usize, String, usize, usize, u64, u64, usize)> = batches
            .iter()
            .enumerate()
            .map(|(bi, b)| {
                let mut res_cnt = 0usize;
                let mut total_b = 0u64;
                let mut plan_b = 0u64;
                let mut first_undecided = b.group_indices[0];
                let mut found_undecided = false;
                for &gi in &b.group_indices {
                    let g = &tour_ref.groups[gi];
                    total_b = total_b.saturating_add(g.bytes);
                    match ai_dial::group_resolution(tour_ref, g) {
                        Some(true) => {
                            res_cnt += 1;
                            plan_b = plan_b.saturating_add(g.bytes);
                        }
                        Some(false) => {
                            res_cnt += 1;
                        }
                        None => {
                            if !found_undecided {
                                first_undecided = gi;
                                found_undecided = true;
                            }
                        }
                    }
                }
                if bi != active_batch_idx
                    && found_undecided
                    && next_undecided_batch.is_none()
                {
                    next_undecided_batch = Some((bi, b.title.clone(), first_undecided));
                }
                (
                    bi,
                    b.title.clone(),
                    b.group_indices.len(),
                    res_cnt,
                    total_b,
                    plan_b,
                    first_undecided,
                )
            })
            .collect();

        // Sync mechanical dial rotation & radar sweep whenever batch or focused group changes
        let sync_key = (tour_gen, active_batch_idx, active_group_idx);
        let prev_key = self.visual.dial.last_synced_key;
        if prev_key != Some(sync_key) {
            let batch_changed =
                prev_key.is_none_or(|(g, b, _)| g != tour_gen || b != active_batch_idx);
            let target_rot = sector_spans
                .get(local_focus_idx)
                .map(|&(a0, a1)| -((a0 + a1) * 0.5))
                .unwrap_or(0.0);
            self.visual.dial.spin_to(target_rot, batch_changed);
            if batch_changed {
                self.visual.dial.radar_slice_at = Instant::now();
            }
            if batch_remaining == 0 {
                self.visual.dial.cleared_pulse_at = Some(Instant::now());
            }
            self.visual.dial.last_synced_key = Some(sync_key);
        }

        // Viewport & Plan C 32/68 Dial + Card Wall geometry
        let vw = f32::from(window.viewport_size().width).max(800.);
        let vh = f32::from(window.viewport_size().height).max(500.);
        let inline_ask = self.ask_open && self.inline_asking();
        let ask_h = if inline_ask { 66. } else { 0. };
        let sequencer_h = 68.0_f32;
        let stage_h = (vh - atlas::TOPBAR_H - ask_h - sequencer_h).max(340.);
        let stage_bounds = Bounds::new(Point::default(), size(px(vw), px(stage_h)));
        let geom = AiDialGeometry::for_bounds(stage_bounds);
        let wall_header_h = if batch_remaining == 0 { 166.0 } else { 102.0 };

        // Roaming Floating AI Spirit Orb Choreography:
        // - Hovering any wall card -> glides smoothly to that card's top-right shoulder with comet tail!
        // - Absorbing / Chain-Swallowing / Belly Vault open / Idle -> docks in the golden channel!
        let dial_cx = f32::from(geom.center.x);
        let dial_cy = f32::from(geom.center.y);
        let dial_in_r = geom.inner_r;
        let dial_out_r = geom.outer_r;
        let blade_tip_x = dial_cx + dial_out_r + geom.protrude_extra + 10.0;
        let blade_tip_y = dial_cy;

        let (orb_tx, orb_ty, orb_tether) = if !self.visual.dial.orb_vault_open
            && self.visual.dial.chain_swallow_queue.is_empty()
            && self.visual.dial.ai_agent.absorb_state().is_none()
            && let Some(hov_gi) = self.visual.dial.hovered_wall_group
            && let Some(pos) = active_batch
                .group_indices
                .iter()
                .position(|&x| x == hov_gi)
        {
            let (rx, ry, rw, _rh) = Self::wall_card_rect(pos, geom, wall_header_h);
            (
                (rx + rw - 14.0).min(vw - 26.0),
                (ry + 12.0 + self.visual.dial.ai_agent.bob_offset_y()).clamp(24., stage_h - 32.),
                Some((rx + rw * 0.5, ry + 16.0)),
            )
        } else {
            (
                f32::from(geom.orb_pos.x),
                f32::from(geom.orb_pos.y) + self.visual.dial.ai_agent.bob_offset_y(),
                Some((blade_tip_x, blade_tip_y)),
            )
        };
        self.visual.dial.ai_agent.sync_absorbed(plan_count, plan_bytes);
        self.visual
            .dial
            .ai_agent
            .set_target(orb_tx, orb_ty, orb_tether);
        self.visual.dial.ai_agent.step(None);

        let reduced = cx.reduce_motion();
        if !reduced {
            window.request_animation_frame();
        }

        // Animation snapshots for paint closures
        let dial_rot = self.visual.dial.current_rotation();
        let blade_pop_t = if reduced {
            1.0
        } else {
            (self.visual.dial.blade_pop_at.elapsed().as_secs_f32() / ai_dial::BLADE_POP_SECS)
                .clamp(0., 1.)
        };
        let radar_t = if reduced {
            None
        } else {
            let p = self.visual.dial.radar_slice_at.elapsed().as_secs_f32()
                / ai_dial::RADAR_SLICE_SECS;
            (p < 1.0).then_some(p)
        };
        let cleared_pulse_t = if reduced {
            None
        } else {
            self.visual.dial.cleared_pulse_at.and_then(|t0| {
                let p = t0.elapsed().as_secs_f32() / ai_dial::CLEARED_PULSE_SECS;
                (p < 1.0).then_some(p)
            })
        };
        let departing = if reduced {
            None
        } else {
            self.visual
                .dial
                .departing_sector
                .and_then(|(a0, a1, cleaned, t0)| {
                    let p = t0.elapsed().as_secs_f32() / ai_dial::DEPART_SLICE_SECS;
                    (p < 1.0).then_some(DepartingSector {
                        a0,
                        a1,
                        t: p,
                        cleaned,
                    })
                })
        };
        let rewinding = if reduced {
            None
        } else {
            self.visual
                .dial
                .rewinding_sector
                .and_then(|(a0, a1, cleaned, t0)| {
                    let p = t0.elapsed().as_secs_f32() / ai_dial::REWIND_SLICE_SECS;
                    (p < 1.0).then_some(DepartingSector {
                        a0,
                        a1,
                        t: p,
                        cleaned,
                    })
                })
        };

        let hover_lift_t = (self.visual.dial.hovered_sector_since.elapsed().as_secs_f32() / 0.16)
            .clamp(0., 1.);
        let sectors_draw: Vec<DialSectorDraw> = sector_spans
            .iter()
            .enumerate()
            .map(|(idx, &(a0, a1))| {
                let card = &wall_cards[idx];
                DialSectorDraw {
                    a0,
                    a1,
                    resolved: card.resolution.is_some(),
                    cleaned: card.resolution == Some(true),
                    focused: idx == local_focus_idx,
                    hover_lift: if self.visual.dial.hovered_sector == Some(idx) {
                        hover_lift_t
                    } else {
                        0.0
                    },
                    review_only: !card.include_allowed,
                    shade_idx: idx,
                }
            })
            .collect();

        let hover_intent = self.visual.dial.hover_intent;
        let light_deg = self.visual.dial.mouse_light_deg;
        let breath_phase = (self.visual.dial.ai_agent.born_at.elapsed().as_secs_f32() / 2.8).fract();
        let beam_phase = (self.visual.dial.ai_agent.born_at.elapsed().as_secs_f32() / 3.8).fract();
        let chain_sheen_t = self.visual.dial.clean_btn_sheen_at.and_then(|t0| {
            let p = t0.elapsed().as_secs_f32() / ai_dial::SHEEN_SECS;
            (p < 1.0).then_some(p)
        });

        // Spirit Orb draw snapshot
        let orb_pos = self.visual.dial.ai_agent.pos;
        let orb_vel = self.visual.dial.ai_agent.vel;
        let orb_trail: Vec<(f32, f32)> = self.visual.dial.ai_agent.trail.iter().copied().collect();
        let orb_tether_draw = self.visual.dial.ai_agent.tether_anchor;
        let orb_mood = self.visual.dial.ai_agent.mood;
        let orb_scan_pulse = self.visual.dial.ai_agent.scan_pulse_progress();
        let orb_absorb_fx = self.visual.dial.ai_agent.absorb_state();
        let orb_spit_fx = self.visual.dial.ai_agent.spit_progress();
        let orb_hovered = self.visual.orb_hovered;
        let orb_vault_open = self.visual.dial.orb_vault_open;

        // Real drive capacity for live relief bar
        let root = self.current_drive_root();
        let drive_label = root
            .as_ref()
            .map(|d| launch::name(d))
            .unwrap_or_else(|| tr!("当前磁盘").into());
        let cap = root
            .as_ref()
            .and_then(|p| self.visual.capacity.get(p))
            .copied();

        // 1. Left 32% Compact Precision Radar Dial + Hand Drag-to-Spin + Click + Wheel
        let spans_for_move = sector_spans.clone();
        let spans_for_up = sector_spans.clone();
        let group_indices_for_up = active_batch.group_indices.clone();
        let group_indices_for_wheel = active_batch.group_indices.clone();
        let blade_label_r = (dial_in_r + dial_out_r + geom.protrude_extra) * 0.5;
        let focused_unresolved = wall_cards
            .get(local_focus_idx)
            .is_some_and(|c| c.resolution.is_none());

        let mut stage = div()
            .id("ai-dial-stage")
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .overflow_hidden()
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let stage_pt = point(ev.position.x, ev.position.y - px(atlas::TOPBAR_H + ask_h));
                let dx = f32::from(stage_pt.x) - dial_cx;
                let dy = f32::from(stage_pt.y) - dial_cy;
                let cur_deg = dy.atan2(dx).to_degrees();
                this.visual.dial.mouse_light_deg = cur_deg;

                if let Some((last_deg, moved)) = this.visual.dial.drag_last_deg {
                    let delta = ((cur_deg - last_deg + 540.0).rem_euclid(360.0)) - 180.0;
                    this.visual.dial.dial_rot_from += delta;
                    this.visual.dial.dial_rot_to += delta;
                    this.visual.dial.drag_last_deg = Some((cur_deg, moved + delta.abs()));
                    cx.notify();
                    return;
                }

                let hit = ai_dial::hit_test_dial_sector(
                    stage_bounds,
                    stage_pt,
                    &spans_for_move,
                    this.visual.dial.current_rotation(),
                );
                if this.visual.dial.hovered_sector != hit {
                    this.visual.dial.hovered_sector = hit;
                    this.visual.dial.hovered_sector_since = Instant::now();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                    let stage_pt =
                        point(ev.position.x, ev.position.y - px(atlas::TOPBAR_H + ask_h));
                    let dx = f32::from(stage_pt.x) - dial_cx;
                    let dy = f32::from(stage_pt.y) - dial_cy;
                    let r = (dx * dx + dy * dy).sqrt();
                    if r >= dial_in_r - 4.0 && r <= dial_out_r + 32.0 {
                        this.visual.dial.drag_last_deg = Some((dy.atan2(dx).to_degrees(), 0.0));
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseUpEvent, _, cx| {
                    let Some((_, moved)) = this.visual.dial.drag_last_deg.take() else {
                        return;
                    };
                    let stage_pt =
                        point(ev.position.x, ev.position.y - px(atlas::TOPBAR_H + ask_h));
                    let rot = this.visual.dial.current_rotation();
                    if moved < 4.5 {
                        if let Some(sec_i) = ai_dial::hit_test_dial_sector(
                            stage_bounds,
                            stage_pt,
                            &spans_for_up,
                            rot,
                        ) && let Some(&target_gi) = group_indices_for_up.get(sec_i)
                        {
                            this.dial_jump_to_group(target_gi, false, cx);
                        }
                    } else if let Some((best_i, _)) = spans_for_up.iter().enumerate().min_by(|a, b| {
                        let da =
                            (((a.1.0 + a.1.1) * 0.5 + rot + 180.0).rem_euclid(360.0) - 180.0).abs();
                        let db =
                            (((b.1.0 + b.1.1) * 0.5 + rot + 180.0).rem_euclid(360.0) - 180.0).abs();
                        da.total_cmp(&db)
                    }) && let Some(&target_gi) = group_indices_for_up.get(best_i)
                    {
                        this.dial_jump_to_group(target_gi, false, cx);
                    }
                }),
            )
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                // Only spin the dial when pointer is over the left Radar Dial zone
                if f32::from(ev.position.x) > geom.card_left - 16.0 {
                    return;
                }
                if this.visual.dial.last_wheel_at.elapsed().as_secs_f32() < 0.14 {
                    return;
                }
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 32.0,
                };
                if dy.abs() < 0.05 || group_indices_for_wheel.len() <= 1 {
                    return;
                }
                this.visual.dial.last_wheel_at = Instant::now();
                let n = group_indices_for_wheel.len();
                let next_local = if dy < 0.0 {
                    (local_focus_idx + 1) % n
                } else {
                    (local_focus_idx + n - 1) % n
                };
                this.dial_jump_to_group(group_indices_for_wheel[next_local], false, cx);
            }))
            // Layer A: Compact Mechanical Radar Dial Canvas
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        ai_dial::paint_ai_dial_stage(
                            w,
                            bounds,
                            &sectors_draw,
                            dial_rot,
                            blade_pop_t,
                            radar_t,
                            cleared_pulse_t,
                            batch_done_ratio,
                            hover_intent,
                            light_deg,
                            breath_phase,
                            departing,
                            rewinding,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            // Crisp white sector index (`01`, `02`, `03`...) centered right on the protruding 3 o'clock Blade!
            .when(focused_unresolved, |s| {
                s.child(
                    div()
                        .absolute()
                        .left(px(dial_cx + blade_label_r - 14.))
                        .top(px(dial_cy - 10.))
                        .w(px(28.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(WHITE))
                        .child(format!("{:02}", local_focus_idx + 1)),
                )
            });

        // Layer B: Center Dial Readout Disc Content
        let center_w = dial_in_r * 1.72;
        let center_h = dial_in_r * 1.48;
        stage = stage.child(
            column()
                .absolute()
                .left(px(dial_cx - center_w * 0.5))
                .top(px(dial_cy - center_h * 0.5))
                .w(px(center_w))
                .h(px(center_h))
                .items_center()
                .justify_center()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(RING_MUTED))
                        .whitespace_nowrap()
                        .child(format!(
                            "BATCH {:02}/{:02} · 余 {}/{}",
                            active_batch_idx + 1,
                            batches.len(),
                            batch_remaining,
                            batch_total_items
                        )),
                )
                .child(
                    div()
                        .text_size(px(if dial_in_r > 92. { 24. } else { 20. }))
                        .line_height(px(if dial_in_r > 92. { 28. } else { 24. }))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .text_color(rgb(if batch_remaining == 0 {
                            0x047857
                        } else {
                            RING_INK
                        }))
                        .whitespace_nowrap()
                        .child(if batch_remaining == 0 {
                            tr!("本批已清零").to_owned()
                        } else {
                            bytes(focused_bytes)
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(RING_MUTED))
                        .whitespace_nowrap()
                        .child(if batch_remaining == 0 {
                            tr!("随时可吐出重选").to_owned()
                        } else {
                            format!("已退膛 {resolved_in_batch} · 余 {batch_remaining} 项")
                        }),
                ),
        );

        // Layer C: Below-Dial Real-Time Space Relief Pill
        let gauge_w = (dial_out_r * 2.02).clamp(220., 304.);
        let gauge_top = (dial_cy + dial_out_r + 24.).min(stage_h - 62.);
        let (relief_text, used_ratio, gain_ratio) = match cap {
            Some((total, free)) if total > 0 => {
                let used = total.saturating_sub(free.min(total));
                let after_free = free.saturating_add(plan_bytes).min(total);
                let after_used = total.saturating_sub(after_free);
                let txt = if plan_bytes > 0 {
                    format!("可用 {} → {} (+{})", bytes(free), bytes(after_free), bytes(plan_bytes))
                } else {
                    format!("已用 {} · 可用 {}", bytes(used), bytes(free))
                };
                (
                    txt,
                    (after_used as f32 / total as f32).clamp(0.02, 0.98),
                    (plan_bytes as f32 / total as f32).clamp(0., 0.5),
                )
            }
            _ => (
                if plan_bytes > 0 {
                    format!("已吸收 {} 项 · +{}", plan_count, bytes(plan_bytes))
                } else {
                    tr!("待确认计划为空 · 默认零勾选").to_owned()
                },
                0.55,
                if plan_bytes > 0 { 0.14 } else { 0.0 },
            ),
        };
        stage = stage.child(
            column()
                .absolute()
                .left(px((dial_cx - gauge_w * 0.5).max(14.)))
                .top(px(gauge_top))
                .w(px(gauge_w))
                .items_center()
                .gap(px(5.))
                .child(
                    column()
                        .w_full()
                        .px(px(11.))
                        .py(px(8.))
                        .gap(px(5.))
                        .rounded(px(11.))
                        .bg(rgb(WHITE).opacity(0.95))
                        .border_1()
                        .border_color(rgb(if plan_bytes > 0 {
                            BRAND_ORANGE_BORDER
                        } else {
                            RING_LINE
                        }))
                        .shadow(vec![
                            BoxShadow::new(px(0.), px(6.), rgb(0x1f232b).opacity(0.05).into())
                                .blur_radius(px(14.)),
                        ])
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    row()
                                        .gap(px(4.))
                                        .child(
                                            icon(IconName::HardDrive, BRAND_ORANGE)
                                                .with_size(px(12.)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(RING_INK))
                                                .whitespace_nowrap()
                                                .child(format!("{drive_label} 实时减负")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if plan_bytes > 0 {
                                            BRAND_ORANGE_TEXT
                                        } else {
                                            RING_MUTED
                                        }))
                                        .truncate()
                                        .child(relief_text),
                                ),
                        )
                        .child(
                            row()
                                .w_full()
                                .h(px(5.))
                                .rounded_full()
                                .bg(rgb(0xefede7))
                                .overflow_hidden()
                                .child(div().h_full().w(relative(used_ratio)).bg(rgb(RING_INK)))
                                .when(gain_ratio > 0.002, |bar| {
                                    bar.child(
                                        div()
                                            .h_full()
                                            .w(relative(gain_ratio.max(0.025)))
                                            .bg(rgb(BRAND_ORANGE)),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(RING_MUTED))
                        .whitespace_nowrap()
                        .child("悬停卡片/转盘联动 · ←留 · →清 · Z撤销"),
                ),
        );

        // Layer D: Right 64% Stage — Living 2-Column Fluid Card Wall!
        let wall_w = geom.card_w;
        let wall_h = (stage_h - 24.).max(310.);
        let col_gap = 12.0_f32;
        let col_w = ((wall_w - col_gap - 6.) * 0.5).max(200.0);
        let max_card_bytes = batch_sizes.iter().copied().max().unwrap_or(1).max(1);
        let keep_all_indices = active_batch.group_indices.clone();
        let chain_indices = active_batch.group_indices.clone();

        let focused_whisper = wall_cards
            .get(local_focus_idx)
            .map(|c| {
                if !c.impact.trim().is_empty() {
                    format!("{}：{}", c.primary_name, c.impact)
                } else if !c.reason.trim().is_empty() {
                    format!("{}：{}", c.primary_name, c.reason)
                } else {
                    tr!("悬停任意卡片即可与左侧雷达环实时联动，清理决定完全由你掌控").to_owned()
                }
            })
            .unwrap_or_default();

        let mut wall_panel = column()
            .w(px(wall_w))
            .h(px(wall_h))
            .gap(px(10.))
            // Top Batch Panorama Header + Instant Chain-Swallow & Quick-Keep-All Bar
            .child(
                column()
                    .relative()
                    .w_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .px(px(15.))
                    .py(px(11.))
                    .gap(px(7.))
                    .rounded(px(15.))
                    .bg(rgb(WHITE).opacity(0.97))
                    .border_1()
                    .border_color(rgb(if rem_adopt_count > 0 {
                        BRAND_ORANGE_BORDER
                    } else {
                        RING_LINE
                    }))
                    .shadow(vec![
                        BoxShadow::new(px(0.), px(8.), rgb(0x1f232b).opacity(0.055).into())
                            .blur_radius(px(20.)),
                    ])
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, _| {
                                ai_dial::paint_border_beam(
                                    w,
                                    b,
                                    beam_phase,
                                    15.0,
                                    if rem_adopt_count > 0 {
                                        BRAND_ORANGE
                                    } else {
                                        0x229674
                                    },
                                    0.80,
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
                            .gap(px(8.))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgb(RING_INK))
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(BRAND_ORANGE_BRIGHT))
                                            .whitespace_nowrap()
                                            .child(format!("BATCH {:02}", active_batch_idx + 1)),
                                    )
                                    .child(
                                        strong(15.5)
                                            .text_color(rgb(RING_INK))
                                            .whitespace_nowrap()
                                            .child(active_batch.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .bg(rgb(0xf4f2ec))
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(RING_INK))
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "共 {} 项 · {}",
                                                batch_total_items,
                                                bytes(batch_total_bytes)
                                            )),
                                    )
                                    .when(protected_count > 0, |r| {
                                        r.child(
                                            div()
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .bg(rgb(0xecfdf5))
                                                .border_1()
                                                .border_color(rgb(0xa7f3d0))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0x047857))
                                                .whitespace_nowrap()
                                                .child(format!("已护盾避开 {protected_count} 项")),
                                        )
                                    }),
                            )
                            .child(
                                row()
                                    .gap(px(7.))
                                    .items_center()
                                    .flex_shrink_0()
                                    .when(batch_remaining > 0, |r| {
                                        r.child(
                                            self.btn("wall-keep-all", tr!("本批全保留"), cx)
                                                .h(px(30.))
                                                .px(px(10.))
                                                .rounded(px(9.))
                                                .bg(rgb(0xf4f2ec))
                                                .border_1()
                                                .border_color(rgb(RING_LINE))
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(RING_INK))
                                                .child(tr!("本批全保留"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.dial_keep_all_in_batch(
                                                        keep_all_indices.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                    })
                                    .when(rem_adopt_count >= 2, |r| {
                                        r.child(
                                            div()
                                                .relative()
                                                .rounded(px(9.))
                                                .overflow_hidden()
                                                .child(
                                                    self.btn(
                                                        "wall-chain-swallow",
                                                        tr!("灵核连环吸纳"),
                                                        cx,
                                                    )
                                                    .h(px(30.))
                                                    .px(px(12.))
                                                    .gap(px(5.))
                                                    .rounded(px(9.))
                                                    .bg(rgb(BRAND_ORANGE))
                                                    .text_color(rgb(WHITE))
                                                    .hover(|s| s.bg(rgb(BRAND_ORANGE_HOVER)))
                                                    .on_hover(cx.listener(|this, hov: &bool, _, cx| {
                                                        if *hov {
                                                            this.visual.dial.clean_btn_sheen_at =
                                                                Some(Instant::now());
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(
                                                        icon(IconName::Sparkles, WHITE)
                                                            .with_size(px(13.)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::BOLD)
                                                            .whitespace_nowrap()
                                                            .child(format!(
                                                                "灵核连环吸纳 ({rem_adopt_count}项 · {})",
                                                                bytes(rem_adopt_bytes)
                                                            )),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.dial_begin_chain_swallow(
                                                                &chain_indices,
                                                                geom,
                                                                wall_header_h,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                                .when_some(chain_sheen_t, |wrap, st| {
                                                    wrap.child(
                                                        canvas(
                                                            |_, _, _| (),
                                                            move |b, _, w, _| {
                                                                ai_dial::paint_button_sheen(
                                                                    w, b, st,
                                                                );
                                                            },
                                                        )
                                                        .absolute()
                                                        .size_full(),
                                                    )
                                                }),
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
                            .child(icon(IconName::Sparkles, BRAND_ORANGE).with_size(px(13.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(11.5))
                                    .text_color(rgb(RING_MUTED))
                                    .truncate()
                                    .child(focused_whisper),
                            ),
                    ),
            );

        // Batch-Cleared Celebratory Banner above the settled grid
        if batch_remaining == 0 {
            wall_panel = wall_panel.child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(14.))
                    .py(px(10.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(13.))
                    .bg(rgb(if next_undecided_batch.is_none() && plan_count > 0 {
                        BRAND_ORANGE_SOFT
                    } else {
                        0xf0faf6
                    }))
                    .border_1()
                    .border_color(rgb(if next_undecided_batch.is_none() && plan_count > 0 {
                        BRAND_ORANGE
                    } else {
                        0xb7ead6
                    }))
                    .child(icon(IconName::Check, 0x047857).with_size(px(16.)))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .child(
                                strong(13.)
                                    .text_color(rgb(RING_INK))
                                    .child(if next_undecided_batch.is_none() && plan_count > 0 {
                                        format!(
                                            "全部批次确认完毕 · 已吸纳 {} 项（{}）",
                                            plan_count,
                                            bytes(plan_bytes)
                                        )
                                    } else {
                                        format!(
                                            "{} · 本批已清零（已吸纳 {} 项 · {}）",
                                            active_batch.title,
                                            slot_plan_count,
                                            bytes(slot_plan_bytes)
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(RING_MUTED))
                                    .child(tr!("下方任意卡片仍可点「吐出重选 / 重选」随时反悔。")),
                            ),
                    )
                    .when_some(next_undecided_batch.clone(), |r, (_, next_title, next_gi)| {
                        r.child(
                            self.btn("guide-next", tr!("下一批"), cx)
                                .h(px(32.))
                                .px(px(13.))
                                .rounded(px(9.))
                                .bg(rgb(BRAND_ORANGE))
                                .text_color(rgb(WHITE))
                                .font_weight(FontWeight::BOLD)
                                .hover(|s| s.bg(rgb(BRAND_ORANGE_HOVER)))
                                .child(format!("下一批 · {next_title} →"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dial_jump_to_group(next_gi, true, cx);
                                })),
                        )
                    })
                    .when(next_undecided_batch.is_none() && plan_count > 0, |r| {
                        r.child(
                            self.btn("flow-preview", tr!("进入清理预览"), cx)
                                .h(px(32.))
                                .px(px(14.))
                                .rounded(px(9.))
                                .bg(rgb(BRAND_ORANGE))
                                .text_color(rgb(WHITE))
                                .font_weight(FontWeight::BOLD)
                                .hover(|s| s.bg(rgb(BRAND_ORANGE_HOVER)))
                                .child(format!("进入清理预览 · {} →", bytes(plan_bytes)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flow_open_active_preview(cx);
                                })),
                        )
                    }),
            );
        }

        // 2-Column Living Fluid Card Wall Grid (ALL items of this batch visible simultaneously!)
        let rows_count = wall_cards.len().div_ceil(2);
        let mut grid_col = column()
            .id("prod-fluid-card-wall")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .gap(px(col_gap))
            .pr(px(4.));

        for r in 0..rows_count {
            let mut row_div = row().w_full().gap(px(col_gap)).items_stretch();
            for c_idx in 0..2 {
                let pos = r * 2 + c_idx;
                let Some(card) = wall_cards.get(pos) else {
                    row_div = row_div.child(div().w(px(col_w)));
                    continue;
                };
                let gi = card.group_idx;
                let resolved = card.resolution.is_some();
                let in_plan = card.resolution == Some(true);
                let is_hov = self.visual.dial.hovered_wall_group == Some(gi)
                    || self.visual.dial.hovered_sector == Some(pos);
                let is_focused = gi == active_group_idx && !resolved;
                let share = (card.bytes as f32 / max_card_bytes as f32).clamp(0.06, 1.0);
                let (tier_text, tier_col) = match card.advice {
                    Some(Advice::Clean) => (tr!("建议清理"), BRAND_ORANGE),
                    Some(Advice::Suggested) => (tr!("按需核对"), 0xd97706),
                    Some(Advice::Review) => (tr!("人工判断"), RING_MUTED),
                    Some(Advice::Protected) | None => (tr!("依据明细"), 0x229674),
                };

                let card_rect = Self::wall_card_rect(pos, geom, wall_header_h);
                let blade_tip = (blade_tip_x, blade_tip_y);
                let ask_path = card.primary_path.clone();
                let detail_path = card.primary_path.clone();
                let include_allowed = card.include_allowed;
                let reason_text = if card.reason.trim().is_empty() {
                    tr!("AI 已根据目录结构生成依据，请由你决定保留或清理。").to_owned()
                } else {
                    card.reason.clone()
                };

                let card_bg = if in_plan {
                    0xfff8f4
                } else if resolved {
                    0xf4fbf7
                } else {
                    WHITE
                };
                let border_col = if is_hov && !resolved {
                    BRAND_ORANGE
                } else if in_plan {
                    BRAND_ORANGE_BORDER
                } else if resolved {
                    0xb7ead6
                } else if is_focused {
                    BRAND_ORANGE_BORDER
                } else {
                    RING_LINE
                };

                let wall_card = column()
                    .id(("prod-wall-card", gi))
                    .relative()
                    .w(px(col_w))
                    .min_h(px(152.))
                    .mt(px(if is_hov && !resolved { -3. } else { 0. }))
                    .overflow_hidden()
                    .rounded(px(15.))
                    .bg(rgb(card_bg).opacity(if resolved { 0.84 } else { 0.98 }))
                    .border_1()
                    .border_color(rgb(border_col))
                    .shadow(vec![
                        BoxShadow::new(
                            px(0.),
                            px(if is_hov && !resolved { 12. } else { 6. }),
                            rgb(if is_hov && !resolved {
                                BRAND_ORANGE
                            } else {
                                0x1f232b
                            })
                            .opacity(if resolved {
                                0.02
                            } else if is_hov {
                                0.13
                            } else {
                                0.055
                            })
                            .into(),
                        )
                        .blur_radius(px(if is_hov && !resolved { 24. } else { 16. })),
                    ])
                    .on_hover(cx.listener(move |this, hov: &bool, _, cx| {
                        if *hov {
                            this.visual.dial.hovered_wall_group = Some(gi);
                            if !resolved {
                                this.dial_focus_group_silent(gi);
                            }
                        } else if this.visual.dial.hovered_wall_group == Some(gi) {
                            this.visual.dial.hovered_wall_group = None;
                        }
                        cx.notify();
                    }))
                    // Top slim accent bar
                    .child(
                        div()
                            .w_full()
                            .h(px(if is_hov && !resolved {
                                3.0
                            } else if in_plan || resolved {
                                2.5
                            } else {
                                0.0
                            }))
                            .bg(rgb(if resolved && !in_plan {
                                0x229674
                            } else {
                                BRAND_ORANGE
                            })),
                    )
                    .child(
                        column()
                            .flex_1()
                            .w_full()
                            .p(px(13.))
                            .gap(px(7.))
                            // Row 1: Index + Folder Icon + Name + Huge Size & Tier
                            .child(
                                row()
                                    .w_full()
                                    .gap(px(8.))
                                    .items_center()
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgb(if is_hov && !resolved {
                                                BRAND_ORANGE
                                            } else if in_plan {
                                                BRAND_ORANGE_SOFT
                                            } else if resolved {
                                                0xecfdf5
                                            } else {
                                                0xf4f2ec
                                            }))
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(if is_hov && !resolved {
                                                WHITE
                                            } else if in_plan {
                                                BRAND_ORANGE_TEXT
                                            } else if resolved {
                                                0x047857
                                            } else {
                                                RING_MUTED
                                            }))
                                            .child(format!("{:02}", pos + 1)),
                                    )
                                    .child(
                                        div().size(px(26.)).flex_shrink_0().child(
                                            canvas(
                                                |_, _, _| (),
                                                move |b, _, w, _| {
                                                    spatial_ring::paint_folder_glyph(
                                                        w,
                                                        b,
                                                        include_allowed || is_hov,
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
                                            .gap(px(1.))
                                            .child(
                                                strong(13.5)
                                                    .text_color(rgb(RING_INK))
                                                    .truncate()
                                                    .child(card.primary_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(RING_MUTED))
                                                    .truncate()
                                                    .child(format!(
                                                        "{}{}",
                                                        card.title,
                                                        if card.item_count > 1 {
                                                            format!(" · {}项", card.item_count)
                                                        } else {
                                                            String::new()
                                                        }
                                                    )),
                                            ),
                                    )
                                    .child(
                                        column()
                                            .items_end()
                                            .flex_shrink_0()
                                            .gap(px(1.))
                                            .child(
                                                div()
                                                    .text_size(px(14.5))
                                                    .font_weight(FontWeight::EXTRA_BOLD)
                                                    .font_family("Cascadia Mono")
                                                    .text_color(rgb(if in_plan {
                                                        BRAND_ORANGE_TEXT
                                                    } else if resolved {
                                                        RING_MUTED
                                                    } else {
                                                        RING_INK
                                                    }))
                                                    .whitespace_nowrap()
                                                    .child(bytes(card.bytes)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(9.8))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(tier_col))
                                                    .whitespace_nowrap()
                                                    .child(tier_text),
                                            ),
                                    ),
                            )
                            // Row 2: Slim path + proportion bar + concise AI reason
                            .when(!card.subtitle_path.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(RING_MUTED))
                                        .truncate()
                                        .child(card.subtitle_path.clone()),
                                )
                            })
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
                                            .bg(rgb(if resolved && !in_plan {
                                                0x229674
                                            } else if is_hov || in_plan || include_allowed {
                                                BRAND_ORANGE
                                            } else {
                                                0x858a94
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(if resolved { RING_MUTED } else { RING_INK }))
                                    .truncate()
                                    .child(reason_text),
                            )
                            // Row 3: Action Strip (Clean / Keep / Detail / Ask-Orb OR Settled Spit-Back / Restore!)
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
                                            .child(
                                                icon(IconName::Check, BRAND_ORANGE)
                                                    .with_size(px(13.)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(BRAND_ORANGE_TEXT))
                                                    .child(tr!("已吸入灵核腹腔")),
                                            ),
                                    )
                                    .child(
                                        self.btn("wall-spit", tr!("吐出重选"), cx)
                                            .id(("wall-spit", gi))
                                            .h(px(26.))
                                            .px(px(9.))
                                            .rounded(px(7.))
                                            .bg(rgb(WHITE))
                                            .border_1()
                                            .border_color(rgb(BRAND_ORANGE_BORDER))
                                            .text_size(px(10.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(BRAND_ORANGE_TEXT))
                                            .child(tr!("吐出重选"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dial_restore_group(
                                                    gi,
                                                    Some((
                                                        card_rect.0 + card_rect.2 * 0.5,
                                                        card_rect.1 + card_rect.3 * 0.5,
                                                    )),
                                                    cx,
                                                );
                                            })),
                                    )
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
                                            .child(icon(IconName::Check, 0x047857).with_size(px(13.)))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0x047857))
                                                    .child(tr!("已安全保留")),
                                            ),
                                    )
                                    .child(
                                        self.btn("wall-restore", tr!("重选"), cx)
                                            .id(("wall-restore", gi))
                                            .h(px(26.))
                                            .px(px(9.))
                                            .rounded(px(7.))
                                            .bg(rgb(WHITE))
                                            .border_1()
                                            .border_color(rgb(RING_LINE))
                                            .text_size(px(10.8))
                                            .text_color(rgb(RING_MUTED))
                                            .child(tr!("重选"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dial_restore_group(gi, None, cx);
                                            })),
                                    )
                            } else {
                                row()
                                    .w_full()
                                    .pt(px(2.))
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        self.btn(
                                            if is_focused { "guide-keep" } else { "wall-keep" },
                                            tr!("保留"),
                                            cx,
                                        )
                                        .id(("wall-keep", gi))
                                        .h(px(29.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .bg(rgb(0xf4f2ec))
                                        .border_1()
                                        .border_color(rgb(RING_LINE))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(RING_INK))
                                        .on_hover(cx.listener(|this, hov: &bool, _, cx| {
                                            this.visual.dial.hover_intent = if *hov {
                                                HoverIntent::Keep
                                            } else {
                                                HoverIntent::None
                                            };
                                            cx.notify();
                                        }))
                                        .child(if include_allowed {
                                            tr!("保留")
                                        } else {
                                            tr!("留在原处")
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dial_keep_group(gi, cx);
                                        })),
                                    )
                                    .when(include_allowed, |r| {
                                        r.child(
                                            self.btn(
                                                if is_focused { "guide-add" } else { "wall-add" },
                                                tr!("加入清理"),
                                                cx,
                                            )
                                            .id(("wall-add", gi))
                                            .flex_1()
                                            .h(px(29.))
                                            .px(px(9.))
                                            .rounded(px(8.))
                                            .bg(rgb(BRAND_ORANGE))
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(WHITE))
                                            .hover(|s| s.bg(rgb(BRAND_ORANGE_HOVER)))
                                            .on_hover(cx.listener(|this, hov: &bool, _, cx| {
                                                this.visual.dial.hover_intent = if *hov {
                                                    HoverIntent::Clean
                                                } else {
                                                    HoverIntent::None
                                                };
                                                cx.notify();
                                            }))
                                            .child("加入清理 →")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dial_include_group(gi, card_rect, blade_tip, cx);
                                            })),
                                        )
                                    })
                                    .child(
                                        self.btn(
                                            if is_focused {
                                                "guide-detail"
                                            } else {
                                                "wall-detail"
                                            },
                                            tr!("明细"),
                                            cx,
                                        )
                                        .id(("wall-detail", gi))
                                        .h(px(29.))
                                        .px(px(7.))
                                        .rounded(px(8.))
                                        .bg(rgb(WHITE))
                                        .border_1()
                                        .border_color(rgb(RING_LINE))
                                        .text_size(px(10.8))
                                        .text_color(rgb(RING_MUTED))
                                        .child(tr!("明细"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(p) = detail_path.clone() {
                                                this.close_question();
                                                this.visual.inspect = None;
                                                this.visual.compare_open = Some(p);
                                                this.visual.restart_motion();
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        self.btn("wall-ask", tr!("问灵核"), cx)
                                            .id(("wall-ask", gi))
                                            .h(px(29.))
                                            .px(px(7.))
                                            .gap(px(3.))
                                            .rounded(px(8.))
                                            .bg(rgb(BRAND_ORANGE_SOFT))
                                            .border_1()
                                            .border_color(rgb(BRAND_ORANGE_BORDER))
                                            .child(
                                                icon(IconName::Sparkles, BRAND_ORANGE)
                                                    .with_size(px(11.)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.8))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(BRAND_ORANGE_TEXT))
                                                    .whitespace_nowrap()
                                                    .child(tr!("问灵核")),
                                            )
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                this.ask_here(ask_path.clone(), w, cx);
                                            })),
                                    )
                            }),
                    );

                row_div = row_div.child(wall_card);
            }
            grid_col = grid_col.child(row_div);
        }
        wall_panel = wall_panel.child(grid_col);

        stage = stage.child(
            div()
                .absolute()
                .left(px(geom.card_left))
                .top(px(14.))
                .opacity(if orb_vault_open { 0.24 } else { 1.0 })
                .child(wall_panel),
        );

        // Layer D2: Floating Spirit Orb Belly Vault Drawer (overlays cleanly when Spirit Orb clicked!)
        if orb_vault_open {
            let vault_w = (wall_w * 0.62).clamp(360., 440.);
            let vault_top = ((stage_h - 420.) * 0.42).clamp(18., 80.);
            let vault_card = column()
                .absolute()
                .left(px(geom.card_left + 12.))
                .top(px(vault_top))
                .w(px(vault_w))
                .max_h(px((stage_h - vault_top - 16.).max(260.)))
                .rounded(px(20.))
                .bg(rgb(WHITE).opacity(0.99))
                .border_1()
                .border_color(rgb(BRAND_ORANGE))
                .shadow(vec![
                    BoxShadow::new(px(0.), px(18.), rgb(0x1f232b).opacity(0.14).into())
                        .blur_radius(px(40.)),
                ])
                .overflow_hidden()
                .child(div().w_full().h(px(3.5)).bg(rgb(BRAND_ORANGE)))
                .child(
                    column()
                        .flex_1()
                        .min_h_0()
                        .p(px(18.))
                        .gap(px(12.))
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .child(
                                    column()
                                        .gap(px(2.))
                                        .child(
                                            strong(15.5)
                                                .text_color(rgb(RING_INK))
                                                .child(tr!("灵核腹腔 · 待确认清理计划")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(rgb(RING_MUTED))
                                                .child(format!(
                                                    "已吸收 {} 项 · 预计释放 {} · 执行前仍需最终确认",
                                                    plan_count,
                                                    bytes(plan_bytes)
                                                )),
                                        ),
                                )
                                .child(
                                    self.btn("vault-close", tr!("收起腹腔"), cx)
                                        .size(px(28.))
                                        .px_0()
                                        .rounded_full()
                                        .child(icon(IconName::X, RING_MUTED).with_size(px(14.)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.visual.dial.orb_vault_open = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            column()
                                .id("vault-scroll-items")
                                .flex_1()
                                .min_h_0()
                                .max_h(px(230.))
                                .overflow_y_scroll()
                                .gap(px(6.))
                                .when(plan_entries.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .py(px(26.))
                                            .flex()
                                            .justify_center()
                                            .text_size(px(12.5))
                                            .text_color(rgb(RING_MUTED))
                                            .child(tr!("腹腔还是空的，点击右侧卡片「加入清理」由灵核吸收")),
                                    )
                                })
                                .children(plan_entries.into_iter().enumerate().map(
                                    |(vi, (_, item_path, item_name, item_size))| {
                                        let spit_path = item_path.clone();
                                        let display_p = display_path(&item_path).replace('\u{200b}', "");
                                        row()
                                            .id(("vault-item", vi))
                                            .w_full()
                                            .px(px(10.))
                                            .py(px(8.))
                                            .gap(px(8.))
                                            .rounded(px(11.))
                                            .bg(rgb(0xfaf9f7))
                                            .border_1()
                                            .border_color(rgb(RING_LINE))
                                            .items_center()
                                            .child(
                                                column()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(1.))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(RING_INK))
                                                            .truncate()
                                                            .child(item_name),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(RING_MUTED))
                                                            .truncate()
                                                            .child(display_p),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(BRAND_ORANGE_TEXT))
                                                    .whitespace_nowrap()
                                                    .child(bytes(item_size)),
                                            )
                                            .child(
                                                self.btn("vault-spit", tr!("吐出"), cx)
                                                    .id(("vault-spit", vi))
                                                    .h(px(26.))
                                                    .px(px(8.))
                                                    .rounded_full()
                                                    .bg(rgb(WHITE))
                                                    .border_1()
                                                    .border_color(rgb(RING_LINE))
                                                    .text_size(px(11.))
                                                    .text_color(rgb(RING_MUTED))
                                                    .child(tr!("吐出"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.visual
                                                            .dial
                                                            .ai_agent
                                                            .begin_spit_back((dial_cx, dial_cy));
                                                        let path = spit_path.clone();
                                                        this.change_guide(
                                                            move |t| {
                                                                t.withdraw_from_plan(&path);
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    },
                                )),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(px(8.))
                                .pt(px(4.))
                                .when(plan_count > 0, |r| {
                                    r.child(
                                        self.btn("vault-clear", tr!("清空腹腔"), cx)
                                            .h(px(36.))
                                            .px(px(12.))
                                            .rounded(px(11.))
                                            .bg(rgb(0xf4f2ec))
                                            .text_color(rgb(RING_MUTED))
                                            .child(tr!("清空腹腔"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.visual.dial.orb_vault_open = false;
                                                this.change_guide(
                                                    |t| {
                                                        t.clear_plan();
                                                    },
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .child(
                                    self.btn("flow-preview", tr!("进入清理预览"), cx)
                                        .flex_1()
                                        .h(px(36.))
                                        .rounded(px(11.))
                                        .bg(rgb(if plan_count > 0 {
                                            BRAND_ORANGE
                                        } else {
                                            0xd4d2cc
                                        }))
                                        .text_color(rgb(WHITE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .when(plan_count > 0, |b| {
                                            b.hover(|s| s.bg(rgb(BRAND_ORANGE_HOVER)))
                                        })
                                        .child(if plan_count > 0 {
                                            format!("进入清理预览 · {}", bytes(plan_bytes))
                                        } else {
                                            tr!("暂无待清理项目").to_owned()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.studio_tour().is_some_and(|t| t.plan_bytes() > 0)
                                            {
                                                this.visual.dial.orb_vault_open = false;
                                                this.flow_open_active_preview(cx);
                                            }
                                        })),
                                ),
                        ),
                );
            stage = stage.child(vault_card);
        }

        // Layer E: Sovereign Floating AI Spirit Orb Overlay (renders ON TOP for Roaming & Absorption Gulp!)
        stage = stage
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        ai_dial::paint_floating_ai_entity(
                            w,
                            bounds,
                            orb_pos,
                            orb_vel,
                            &orb_trail,
                            orb_tether_draw,
                            orb_mood,
                            breath_phase,
                            orb_scan_pulse,
                            plan_count,
                            plan_bytes,
                            orb_absorb_fx,
                            orb_spit_fx,
                            orb_hovered,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            // Clickable Spirit Orb Belly Vault Toggle + Live Absorbed Counter Pill
            .child(
                div()
                    .id("ai-dial-spirit-orb-hit")
                    .absolute()
                    .left(px(orb_pos.0 - 28.))
                    .top(px(orb_pos.1 - 28.))
                    .size(px(56.))
                    .rounded_full()
                    .cursor_pointer()
                    .tooltip(|w, cx| {
                        Tooltip::new(tr!("点击展开/收起灵核腹腔（待确认清理计划）")).build(w, cx)
                    })
                    .on_hover(cx.listener(|this, hov: &bool, _, cx| {
                        this.visual.orb_hovered = *hov;
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.visual.dial.orb_vault_open = !this.visual.dial.orb_vault_open;
                        cx.notify();
                    })),
            )
            .when((plan_count > 0 || orb_hovered) && orb_absorb_fx.is_none(), |s| {
                s.child(
                    div()
                        .id("ai-dial-orb-pill")
                        .absolute()
                        .left(px((orb_pos.0 - 54.).max(8.)))
                        .top(px((orb_pos.1 + 30.).min(stage_h - 26.)))
                        .w(px(108.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .cursor_pointer()
                                .px(px(9.))
                                .py(px(3.))
                                .rounded_full()
                                .bg(rgb(if orb_vault_open {
                                    BRAND_ORANGE
                                } else {
                                    RING_INK
                                }))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(WHITE))
                                .whitespace_nowrap()
                                .child(if plan_count > 0 {
                                    format!("{} 项 · {}", plan_count, bytes(plan_bytes))
                                } else {
                                    tr!("灵核腹腔").to_owned()
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.visual.dial.orb_vault_open =
                                            !this.visual.dial.orb_vault_open;
                                        cx.notify();
                                    }),
                                ),
                        ),
                )
            });

        // 2. Bottom Panorama 2-Line Batch Sequencer (ZERO truncation, horizontal scroll when >6 batches!)
        let sequencer = row()
            .id("prod-batch-panorama-bar")
            .flex_shrink_0()
            .h(px(sequencer_h))
            .w_full()
            .px(px(22.))
            .pb(px(10.))
            .gap(px(10.))
            .items_center()
            .overflow_x_scroll()
            .bg(rgb(BG_PEARL))
            .children(batch_pills.into_iter().map(
                |(bi, title, total_cnt, done_cnt, total_b, plan_b, target_gi)| {
                    let is_active = bi == active_batch_idx;
                    let is_cleared = done_cnt >= total_cnt;
                    let rem_cnt = total_cnt.saturating_sub(done_cnt);
                    let bar_ratio = (total_b as f32 / max_batch_bytes as f32).clamp(0.12, 1.0);
                    let dot_col = if is_active {
                        BRAND_ORANGE
                    } else if plan_b > 0 {
                        BRAND_ORANGE
                    } else if is_cleared {
                        0x229674
                    } else {
                        0x9ca3af
                    };
                    let sub_text = if plan_b > 0 && is_cleared {
                        format!("已吸纳 {}", bytes(plan_b))
                    } else if plan_b > 0 {
                        format!("余 {rem_cnt}/{total_cnt} · +{}", bytes(plan_b))
                    } else if is_cleared {
                        format!("{total_cnt}项 · 已保留")
                    } else {
                        format!("{total_cnt}项 · {}", bytes(total_b))
                    };

                    column()
                        .id(("batch-seq-pill", bi))
                        .flex_1()
                        .min_w(px(148.))
                        .h(px(54.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .rounded(px(12.))
                        .bg(rgb(if is_active {
                            RING_INK
                        } else if plan_b > 0 {
                            0xfff6f1
                        } else if is_cleared {
                            0xf0faf6
                        } else {
                            WHITE
                        }))
                        .border_1()
                        .border_color(rgb(if is_active {
                            RING_INK
                        } else if plan_b > 0 {
                            BRAND_ORANGE_BORDER
                        } else if is_cleared {
                            0xb7ead6
                        } else {
                            RING_LINE
                        }))
                        .shadow(vec![
                            BoxShadow::new(
                                px(0.),
                                px(if is_active { 8. } else { 4. }),
                                rgb(0x1f232b)
                                    .opacity(if is_active { 0.16 } else { 0.045 })
                                    .into(),
                            )
                            .blur_radius(px(if is_active { 18. } else { 10. })),
                        ])
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dial_jump_to_group(target_gi, true, cx);
                        }))
                        .when(is_active, |c| {
                            c.child(div().w_full().h(px(2.5)).bg(rgb(BRAND_ORANGE)))
                        })
                        .child(
                            column()
                                .flex_1()
                                .w_full()
                                .px(px(11.))
                                .py(px(6.))
                                .justify_center()
                                .gap(px(3.))
                                .child(
                                    row()
                                        .w_full()
                                        .gap(px(5.))
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(6.))
                                                .rounded_full()
                                                .bg(rgb(dot_col))
                                                .flex_shrink_0(),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::BOLD)
                                                .font_family("Cascadia Mono")
                                                .text_color(rgb(if is_active {
                                                    BRAND_ORANGE_BRIGHT
                                                } else if plan_b > 0 {
                                                    BRAND_ORANGE_TEXT
                                                } else if is_cleared {
                                                    0x047857
                                                } else {
                                                    RING_MUTED
                                                }))
                                                .whitespace_nowrap()
                                                .child(format!("{:02}", bi + 1)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(if is_active {
                                                    WHITE
                                                } else if is_cleared && plan_b == 0 {
                                                    0x047857
                                                } else {
                                                    RING_INK
                                                }))
                                                .whitespace_nowrap()
                                                .child(title),
                                        ),
                                )
                                .child(
                                    row()
                                        .w_full()
                                        .justify_between()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_family("Cascadia Mono")
                                                .text_color(rgb(if is_active {
                                                    if plan_b > 0 {
                                                        BRAND_ORANGE_BRIGHT
                                                    } else {
                                                        0xd0cec6
                                                    }
                                                } else if plan_b > 0 {
                                                    BRAND_ORANGE_TEXT
                                                } else if is_cleared {
                                                    0x047857
                                                } else {
                                                    RING_MUTED
                                                }))
                                                .whitespace_nowrap()
                                                .child(sub_text),
                                        )
                                        .child(
                                            div()
                                                .w(px(30.))
                                                .h(px(3.5))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(rgb(if is_active {
                                                    0x323338
                                                } else {
                                                    0xebe9e2
                                                }))
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(relative(bar_ratio))
                                                        .rounded_full()
                                                        .bg(rgb(if is_cleared && plan_b == 0 {
                                                            0x229674
                                                        } else if is_active || plan_b > 0 {
                                                            BRAND_ORANGE
                                                        } else {
                                                            0x9ca3af
                                                        })),
                                                ),
                                        ),
                                ),
                        )
                },
            ));

        column()
            .id("overview-ai-dial")
            .size_full()
            .overflow_hidden()
            .relative()
            .top(px(offset.y))
            .opacity(1. - offset.fade)
            .bg(rgb(BG_PEARL))
            .when(inline_ask, |s| s.child(self.question_bar(cx)))
            .child(stage)
            .child(sequencer)
            .into_any_element()
    }
}
