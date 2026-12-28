//! Production Living Mechanical Batch Dial Ring & Sovereign Floating AI Spirit Orb:
//! - Strictly Ceramic Warm-White + DashaoHuo Brand Orange (`#FF4D00`) light theme.
//! - Chunks real `proactive::Tour` groups by risk tier (`Clean` -> `Suggested` -> `Review`
//!   -> evidence details) into sculptural 1..=6 sector mechanical dial rounds where every
//!   sector's arc is proportional to its real byte size (`group.bytes`).
//! - Renders the machined recessed bezel cavity ("退膛空槽"), 60-tick Swiss chronograph
//!   markings, protruding 3 o'clock Brand-Orange Logo Blade, hover pre-lift & hover pre-cock,
//!   cursor specular catch-light, 0.50s Radar Slice sweep, Time-Rewind Undo fly-in,
//!   AIMRAN hover micro-interactions (Button Sheen, Border Beam, Card Spotlight), and
//!   the Sovereign Floating AI Spirit Orb (Absorption Gulp suck-in, elastic bounce, orbiting
//!   accretion motes, live orb growth, Spit-Back reverse ejection).
use super::spatial_ring::{BRAND_ORANGE, BRAND_ORANGE_BRIGHT, RING_INK};
use super::*;
use crate::proactive::{Choice, Tour, TourGroup};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::time::Instant as Clock;

const TRAIL_LEN: usize = 20;
pub(super) const ABSORB_ANIM_SECS: f32 = 0.50;
pub(super) const SPIT_ANIM_SECS: f32 = 0.42;
pub(super) const DIAL_ROT_SECS: f32 = 0.44;
pub(super) const BLADE_POP_SECS: f32 = 0.36;
pub(super) const DEPART_SLICE_SECS: f32 = 0.36;
pub(super) const REWIND_SLICE_SECS: f32 = 0.34;
pub(super) const RADAR_SLICE_SECS: f32 = 0.50;
pub(super) const CLEARED_PULSE_SECS: f32 = 0.58;
pub(super) const SHEEN_SECS: f32 = 0.56;

const MAX_SECTORS_PER_BATCH: usize = 6;

// =============================================================================
// 1. Real Tour -> Mechanical Dial Batch Projection
// =============================================================================

#[derive(Clone, Debug)]
pub(super) struct DialBatch {
    pub title: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub tier: Option<Advice>,
    /// Indices into `tour.groups`.
    pub group_indices: Vec<usize>,
}

/// Group real `Tour.groups` by risk tier (`Clean`, `Suggested`, `Review`, `None`),
/// chunking large tiers into sculptural rounds of at most 6 sectors each so every
/// sector on the mechanical dial stays bold, readable, and effortless to click.
pub(super) fn build_dial_batches(tour: &Tour) -> Vec<DialBatch> {
    let mut tier_runs: Vec<(Option<Advice>, Vec<usize>)> = Vec::new();
    for (idx, g) in tour.groups.iter().enumerate() {
        if let Some(last) = tier_runs.last_mut()
            && last.0 == g.advice
        {
            last.1.push(idx);
        } else {
            tier_runs.push((g.advice, vec![idx]));
        }
    }

    let mut out = Vec::new();
    for (tier, indices) in tier_runs {
        let base_label = match tier {
            Some(Advice::Clean) => tr!("建议清理"),
            Some(Advice::Suggested) => tr!("按需核对"),
            Some(Advice::Review) => tr!("人工判断"),
            Some(Advice::Protected) | None => tr!("依据明细"),
        };
        let chunks: Vec<&[usize]> = indices.chunks(MAX_SECTORS_PER_BATCH).collect();
        let multi = chunks.len() > 1;
        for (ci, chunk) in chunks.into_iter().enumerate() {
            let title = if multi {
                format!("{base_label} · {}", ci + 1)
            } else {
                base_label.to_owned()
            };
            out.push(DialBatch {
                title,
                tier,
                group_indices: chunk.to_vec(),
            });
        }
    }
    out
}

/// Find which `DialBatch` owns `tour.index` (falling back to 0).
pub(super) fn batch_index_for_group(batches: &[DialBatch], group_idx: usize) -> usize {
    batches
        .iter()
        .position(|b| b.group_indices.contains(&group_idx))
        .unwrap_or(0)
}

/// Whether a `TourGroup` has an explicit user decision (`Include` / `Keep`) or
/// all of its items have been explicitly decided.
pub(super) fn group_resolution(tour: &Tour, group: &TourGroup) -> Option<bool> {
    match tour.choice(&group.key) {
        Some(Choice::Include) => Some(true),
        Some(Choice::Keep) => Some(false),
        _ => None,
    }
}

/// Proportional clockwise sector spans `(start_deg, end_deg)` starting at `-90°`
/// (12 o'clock) and summing to `360.0°`. Every group receives at least a clickable
/// `min_deg` floor while remaining angular pool is distributed strictly by real bytes.
pub(super) fn compute_dial_sectors(sizes_bytes: &[u64]) -> Vec<(f32, f32)> {
    let n = sizes_bytes.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![(-90.0, 270.0)];
    }
    let min_deg = (36.0_f32).min(300.0 / n as f32);
    let extra_pool = (360.0 - min_deg * n as f32).max(0.0);
    let total: f64 = sizes_bytes
        .iter()
        .map(|&b| b.max(1) as f64)
        .sum::<f64>()
        .max(1.0);

    let mut out = Vec::with_capacity(n);
    let mut cursor = -90.0_f32;
    for (i, &b) in sizes_bytes.iter().enumerate() {
        let span = if i + 1 == n {
            (270.0 - cursor).max(min_deg)
        } else {
            min_deg + extra_pool * (b.max(1) as f64 / total) as f32
        };
        out.push((cursor, cursor + span));
        cursor += span;
    }
    out
}

// =============================================================================
// 2. Sovereign Floating AI Spirit Orb Kinematics
// =============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum AiMood {
    #[default]
    BrandOrange,
    ShieldEmerald,
    AbsorbingGold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum AiBehavior {
    DockOnDial,
    AbsorbGulp {
        started: Clock,
        source_rect: (f32, f32, f32, f32),
        sector_origin: (f32, f32),
        item_count: usize,
    },
}

pub(super) struct FloatingAi {
    pub pos: (f32, f32),
    pub vel: (f32, f32),
    pub target: (f32, f32),
    pub tether_anchor: Option<(f32, f32)>,
    pub trail: VecDeque<(f32, f32)>,
    pub mood: AiMood,
    pub behavior: AiBehavior,
    pub last_step_at: Clock,
    pub born_at: Clock,
    pub scan_pulse_at: Option<Clock>,
    pub spit_fx: Option<(Clock, f32, f32)>,
    pub absorbed_count: usize,
    pub absorbed_bytes: u64,
    initialized: bool,
}

impl Default for FloatingAi {
    fn default() -> Self {
        Self::new((520., 320.))
    }
}

impl FloatingAi {
    pub(super) fn new(start_pos: (f32, f32)) -> Self {
        let now = Clock::now();
        let mut trail = VecDeque::with_capacity(TRAIL_LEN);
        trail.push_back(start_pos);
        Self {
            pos: start_pos,
            vel: (0., 0.),
            target: start_pos,
            tether_anchor: None,
            trail,
            mood: AiMood::BrandOrange,
            behavior: AiBehavior::DockOnDial,
            last_step_at: now,
            born_at: now,
            scan_pulse_at: None,
            spit_fx: None,
            absorbed_count: 0,
            absorbed_bytes: 0,
            initialized: false,
        }
    }

    pub(super) fn sync_absorbed(&mut self, count: usize, total_bytes: u64) {
        self.absorbed_count = count;
        self.absorbed_bytes = total_bytes;
    }

    pub(super) fn set_target(&mut self, x: f32, y: f32, tether: Option<(f32, f32)>) {
        if !self.initialized {
            self.pos = (x, y);
            self.trail.clear();
            self.trail.push_back((x, y));
            self.initialized = true;
        }
        self.target = (x, y);
        self.tether_anchor = tether;
    }

    pub(super) fn bob_offset_y(&self) -> f32 {
        let t = self.born_at.elapsed().as_secs_f32();
        (t * 2.15).sin() * 3.4
    }

    #[cfg(test)]
    pub(super) fn visual_radius(&self) -> f32 {
        let gb = self.absorbed_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
        let growth = (gb / 12.0).clamp(0., 1.) * 8.5;
        15.5 + growth
    }

    pub(super) fn begin_absorb(
        &mut self,
        source_rect: (f32, f32, f32, f32),
        sector_origin: (f32, f32),
        item_count: usize,
    ) {
        let now = Clock::now();
        self.behavior = AiBehavior::AbsorbGulp {
            started: now,
            source_rect,
            sector_origin,
            item_count: item_count.max(1),
        };
        self.mood = AiMood::AbsorbingGold;
        self.scan_pulse_at = Some(now);
        self.vel.0 += 65.0;
        self.vel.1 -= 35.0;
    }

    pub(super) fn begin_shield_pulse(&mut self) {
        self.behavior = AiBehavior::DockOnDial;
        self.mood = AiMood::ShieldEmerald;
        self.scan_pulse_at = Some(Clock::now());
        self.vel.0 -= 26.0;
    }

    pub(super) fn begin_spit_back(&mut self, target_pos: (f32, f32)) {
        let now = Clock::now();
        self.spit_fx = Some((now, target_pos.0, target_pos.1));
        self.scan_pulse_at = Some(now);
        self.vel.0 += 48.0;
    }

    pub(super) fn absorb_state(&self) -> Option<(f32, (f32, f32, f32, f32), (f32, f32), usize)> {
        if let AiBehavior::AbsorbGulp {
            started,
            source_rect,
            sector_origin,
            item_count,
        } = self.behavior
        {
            let p = (started.elapsed().as_secs_f32() / ABSORB_ANIM_SECS).clamp(0., 1.);
            (p < 1.0).then_some((p, source_rect, sector_origin, item_count))
        } else {
            None
        }
    }

    pub(super) fn spit_progress(&self) -> Option<(f32, f32, f32)> {
        let (t0, tx, ty) = self.spit_fx?;
        let p = t0.elapsed().as_secs_f32() / SPIT_ANIM_SECS;
        (p < 1.0).then_some((p.clamp(0., 1.), tx, ty))
    }

    pub(super) fn scan_pulse_progress(&self) -> Option<f32> {
        let t0 = self.scan_pulse_at?;
        let p = t0.elapsed().as_secs_f32() / 0.65;
        (p < 1.0).then_some(p.clamp(0., 1.))
    }

    pub(super) fn step(&mut self, dt_override: Option<f32>) {
        let now = Clock::now();
        let dt = dt_override.unwrap_or_else(|| {
            now.duration_since(self.last_step_at)
                .as_secs_f32()
                .clamp(0.001, 0.045)
        });
        self.last_step_at = now;

        if let AiBehavior::AbsorbGulp { started, .. } = self.behavior
            && started.elapsed().as_secs_f32() >= ABSORB_ANIM_SECS
        {
            self.behavior = AiBehavior::DockOnDial;
            self.mood = AiMood::BrandOrange;
        }
        if self.mood == AiMood::ShieldEmerald
            && self
                .scan_pulse_at
                .is_none_or(|t0| t0.elapsed().as_secs_f32() >= 0.72)
        {
            self.mood = AiMood::BrandOrange;
        }

        let (stiffness, damping) = match self.behavior {
            AiBehavior::AbsorbGulp { .. } => (180.0_f32, 20.0_f32),
            AiBehavior::DockOnDial => (125.0, 20.5),
        };
        let ax = (self.target.0 - self.pos.0) * stiffness - self.vel.0 * damping;
        let ay = (self.target.1 - self.pos.1) * stiffness - self.vel.1 * damping;
        self.vel.0 += ax * dt;
        self.vel.1 += ay * dt;
        self.pos.0 += self.vel.0 * dt;
        self.pos.1 += self.vel.1 * dt;

        let should_push = self
            .trail
            .back()
            .map(|&(lx, ly)| {
                let dx = self.pos.0 - lx;
                let dy = self.pos.1 - ly;
                dx * dx + dy * dy > 9.0
            })
            .unwrap_or(true);
        if should_push {
            if self.trail.len() >= TRAIL_LEN {
                self.trail.pop_front();
            }
            self.trail.push_back(self.pos);
        } else {
            let speed = (self.vel.0 * self.vel.0 + self.vel.1 * self.vel.1).sqrt();
            if speed < 18.0 && self.trail.len() > 2 {
                self.trail.pop_front();
            }
        }
    }
}

// =============================================================================
// 3. Shared Dial Geometry & Vector Painters (Ceramic Warm-White Light Theme)
// =============================================================================

#[derive(Clone, Copy)]
pub(super) struct AiDialGeometry {
    pub center: Point<Pixels>,
    pub outer_r: f32,
    pub inner_r: f32,
    pub protrude_extra: f32,
    pub orb_pos: Point<Pixels>,
    pub card_left: f32,
    pub card_w: f32,
}

impl AiDialGeometry {
    pub(super) fn for_bounds(bounds: Bounds<Pixels>) -> Self {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        // Plan C: Compact sculptural 32% Precision Radar Dial on the left +
        // wide 64% Living 2-Column Fluid Card Wall on the right (all batch items visible at once!).
        let outer_r = (h * 0.252).min(w * 0.130).clamp(112., 160.);
        let inner_r = outer_r * 0.615;
        let protrude_extra = (outer_r * 0.125).clamp(14., 20.);
        let cx = (w * 0.185).clamp(outer_r + 34., w * 0.225);
        let cy = (h * 0.425).clamp(outer_r + 28., (h - outer_r - 118.).max(outer_r + 28.));
        let card_left = (cx + outer_r + protrude_extra + 54.).clamp(w * 0.34, w * 0.41);
        let card_w = (w - card_left - 26.).max(440.);
        let orb_x = card_left - 26.;
        Self {
            center: bounds.origin + point(px(cx), px(cy)),
            outer_r,
            inner_r,
            protrude_extra,
            orb_pos: bounds.origin + point(px(orb_x), px(cy)),
            card_left,
            card_w,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum HoverIntent {
    #[default]
    None,
    Clean,
    Keep,
}

#[derive(Clone, Copy)]
pub(super) struct DialSectorDraw {
    pub a0: f32,
    pub a1: f32,
    pub resolved: bool,
    pub cleaned: bool,
    pub focused: bool,
    pub hover_lift: f32,
    pub review_only: bool,
    pub shade_idx: usize,
}

#[derive(Clone, Copy)]
pub(super) struct DepartingSector {
    pub a0: f32,
    pub a1: f32,
    pub t: f32,
    pub cleaned: bool,
}

fn paint_path(window: &mut Window, path: PathBuilder, color: Rgba) {
    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

fn disc(window: &mut Window, center: Point<Pixels>, radius: f32, color: Rgba) {
    window.paint_quad(
        fill(
            Bounds::new(
                center - point(px(radius), px(radius)),
                size(px(radius * 2.), px(radius * 2.)),
            ),
            color,
        )
        .corner_radii(px(radius)),
    );
}

fn ellipse_glow(window: &mut Window, center: Point<Pixels>, rx: f32, ry: f32, color: Rgba) {
    let steps = 44usize;
    let mut path = PathBuilder::fill();
    for i in 0..=steps {
        let a = i as f32 * TAU / steps as f32;
        let p = center + point(px(rx * a.cos()), px(ry * a.sin()));
        if i == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
    path.close();
    paint_path(window, path, color);
}

fn polar(center: Point<Pixels>, radius: f32, deg: f32) -> Point<Pixels> {
    let (s, c) = deg.to_radians().sin_cos();
    center + point(px(radius * c), px(radius * s))
}

fn push_arc(
    path: &mut PathBuilder,
    center: Point<Pixels>,
    radius: f32,
    from_deg: f32,
    to_deg: f32,
    move_first: bool,
) {
    let span = (to_deg - from_deg).abs();
    let steps = ((span * 0.9).ceil() as usize).max(4);
    for i in 0..=steps {
        let deg = from_deg + (to_deg - from_deg) * (i as f32 / steps as f32);
        let p = polar(center, radius, deg);
        if i == 0 && move_first {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
}

fn smoothstep_art(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn ease_out_back_soft(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let c1 = 1.35;
    let c3 = c1 + 1.0;
    let u = t - 1.0;
    1.0 + c3 * u * u * u + c1 * u * u
}

fn mix_pt(a: Point<Pixels>, b: Point<Pixels>, t: f32) -> Point<Pixels> {
    point(
        px(f32::from(a.x) + (f32::from(b.x) - f32::from(a.x)) * t),
        px(f32::from(a.y) + (f32::from(b.y) - f32::from(a.y)) * t),
    )
}

fn partial_cubic(
    p0: Point<Pixels>,
    c1: Point<Pixels>,
    c2: Point<Pixels>,
    p3: Point<Pixels>,
    t: f32,
) -> (Point<Pixels>, Point<Pixels>, Point<Pixels>) {
    let t = t.clamp(0., 1.);
    let p01 = mix_pt(p0, c1, t);
    let p12 = mix_pt(c1, c2, t);
    let p23 = mix_pt(c2, p3, t);
    let p012 = mix_pt(p01, p12, t);
    let p123 = mix_pt(p12, p23, t);
    let p0123 = mix_pt(p012, p123, t);
    (p01, p012, p0123)
}

fn eval_cubic(
    p0: Point<Pixels>,
    c1: Point<Pixels>,
    c2: Point<Pixels>,
    p3: Point<Pixels>,
    t: f32,
) -> Point<Pixels> {
    let t = t.clamp(0., 1.);
    let u = 1. - t;
    let x = u * u * u * f32::from(p0.x)
        + 3. * u * u * t * f32::from(c1.x)
        + 3. * u * t * t * f32::from(c2.x)
        + t * t * t * f32::from(p3.x);
    let y = u * u * u * f32::from(p0.y)
        + 3. * u * u * t * f32::from(c1.y)
        + 3. * u * t * t * f32::from(c2.y)
        + t * t * t * f32::from(p3.y);
    point(px(x), px(y))
}

/// Hit-test a point inside the stage bounds against the Mechanical Dial's sectors,
/// returning `Some(sector_index)` if the pointer lands inside the donut ring.
pub(super) fn hit_test_dial_sector(
    bounds: Bounds<Pixels>,
    pos: Point<Pixels>,
    sectors: &[(f32, f32)],
    dial_rot_deg: f32,
) -> Option<usize> {
    let geom = AiDialGeometry::for_bounds(bounds);
    let dx = f32::from(pos.x - geom.center.x);
    let dy = f32::from(pos.y - geom.center.y);
    let r = (dx * dx + dy * dy).sqrt();
    if r < geom.inner_r - 4.0 || r > geom.outer_r + geom.protrude_extra + 14.0 {
        return None;
    }
    let click_deg = dy.atan2(dx).to_degrees();
    let local_deg = ((click_deg - dial_rot_deg + 90.0).rem_euclid(360.0)) - 90.0;
    sectors
        .iter()
        .position(|&(a0, a1)| local_deg >= a0 && local_deg <= a1)
}

/// Paints the Ceramic Warm-White Living Mechanical Batch Dial Ring.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_ai_dial_stage(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    sectors: &[DialSectorDraw],
    dial_rot_deg: f32,
    blade_pop_t: f32,
    radar_t: Option<f32>,
    cleared_pulse_t: Option<f32>,
    done_ratio: f32,
    hover_intent: HoverIntent,
    light_deg: f32,
    breath_phase: f32,
    departing: Option<DepartingSector>,
    rewinding: Option<DepartingSector>,
) {
    super::spatial_ring::paint_atmosphere_layers(window, bounds, 1.0);

    let geom = AiDialGeometry::for_bounds(bounds);
    let c = geom.center;
    let out_r = geom.outer_r;
    let in_r = geom.inner_r;
    let mid_r = (in_r + out_r) * 0.5;

    // 0. Outer concentric precision hairlines & rotating crosshairs
    for (extra_r, a) in [(32.0, 0.048_f32), (56.0, 0.028)] {
        let mut hairline = PathBuilder::stroke(px(1.0));
        push_arc(&mut hairline, c, out_r + extra_r, -90., 270., true);
        paint_path(window, hairline, rgb(RING_INK).opacity(a));
    }
    for k in 0..4 {
        let deg = k as f32 * 90.0 + dial_rot_deg * 0.25;
        let mut cross = PathBuilder::stroke(px(1.1));
        cross.move_to(polar(c, out_r + 27.0, deg));
        cross.line_to(polar(c, out_r + 37.0, deg));
        paint_path(window, cross, rgb(RING_INK).opacity(0.16));
    }

    // 1. 60-tick Swiss Precision Chronograph Markings
    for tick in 0..60 {
        let deg = -90.0 + tick as f32 * 6.0 + dial_rot_deg;
        let is_major = tick % 5 == 0;
        let r0 = out_r + 10.0;
        let r1 = out_r + if is_major { 18.5 } else { 14.0 };
        let mut line = PathBuilder::stroke(px(if is_major { 1.35 } else { 0.85 }));
        line.move_to(polar(c, r0, deg));
        line.line_to(polar(c, r1, deg));
        paint_path(
            window,
            line,
            rgb(RING_INK).opacity(if is_major { 0.25 } else { 0.11 }),
        );
    }

    // 2. Machined Recessed Bezel Well ("退膛空槽")
    {
        let mut well = PathBuilder::fill();
        push_arc(&mut well, c, out_r + 2.5, -90., 270., true);
        push_arc(&mut well, c, in_r - 2.0, 270., -90., false);
        well.close();
        paint_path(window, well, rgb(0xefede7).opacity(0.96));

        let mut well_shadow = PathBuilder::stroke(px(2.4));
        push_arc(
            &mut well_shadow,
            c,
            out_r + 1.5,
            light_deg + 100.0,
            light_deg + 260.0,
            true,
        );
        paint_path(window, well_shadow, rgb(0x000000).opacity(0.085));

        let mut well_light = PathBuilder::stroke(px(1.8));
        push_arc(
            &mut well_light,
            c,
            out_r + 2.0,
            light_deg - 65.0,
            light_deg + 65.0,
            true,
        );
        paint_path(window, well_light, rgb(0xffffff).opacity(0.78));

        for k in 0..30 {
            let deg = k as f32 * 12.0 + dial_rot_deg;
            let mut rib = PathBuilder::stroke(px(0.9));
            rib.move_to(polar(c, in_r + 8.0, deg));
            rib.line_to(polar(c, out_r - 8.0, deg));
            paint_path(window, rib, rgb(RING_INK).opacity(0.055));
        }

        let mut center_groove = PathBuilder::stroke(px(1.0)).dash_array(&[px(3.0), px(5.0)]);
        push_arc(&mut center_groove, c, mid_r, -90., 270., true);
        paint_path(window, center_groove, rgb(RING_INK).opacity(0.09));
    }

    let any_solid = sectors.iter().any(|s| !s.resolved);
    if any_solid {
        let shadow_bounds = Bounds::new(
            c - point(px(out_r), px(out_r - 10.)),
            size(px(out_r * 2.), px(out_r * 2.)),
        );
        window.paint_drop_shadows(
            shadow_bounds,
            Corners::all(px(out_r)),
            &[BoxShadow::new(px(0.), px(16.), rgb(0x000000).opacity(0.085).into())
                .blur_radius(px(28.))],
        );
    }

    let gray_palette: [u32; 5] = [0x3b3e44, 0x62666d, 0x878a91, 0xb2b4b9, 0xc9c8c3];
    let gap = 1.3_f32;
    let mut has_active_blade = false;
    let mut is_active_review = false;

    // 3. Unfocused remaining sectors + consumed chamber pips
    for sec in sectors {
        let ra0 = sec.a0 + dial_rot_deg;
        let ra1 = sec.a1 + dial_rot_deg;
        if sec.resolved {
            let mid_deg = (ra0 + ra1) * 0.5;
            let pip_pt = polar(c, mid_r, mid_deg);
            let pip_col = if sec.cleaned { BRAND_ORANGE } else { 0x229674 };
            disc(window, pip_pt, 6.8, rgb(pip_col).opacity(0.14));
            disc(window, pip_pt, 3.5, rgb(pip_col).opacity(0.92));
            let rail_dot = polar(c, out_r + 14.0, mid_deg);
            disc(window, rail_dot, 2.7, rgb(pip_col).opacity(0.62));
            continue;
        }
        if sec.focused {
            continue;
        }
        let draw_a0 = ra0 + gap;
        let draw_a1 = ra1 - gap;
        if draw_a1 <= draw_a0 + 0.5 {
            continue;
        }
        let hl = sec.hover_lift.clamp(0., 1.);
        let sec_out_r = out_r + 7.5 * hl;

        let mut seg = PathBuilder::fill();
        push_arc(&mut seg, c, sec_out_r, draw_a0, draw_a1, true);
        push_arc(&mut seg, c, in_r, draw_a1, draw_a0, false);
        seg.close();

        let col = if sec.review_only {
            0xc7c6c0
        } else {
            gray_palette[sec.shade_idx % gray_palette.len()]
        };
        paint_path(window, seg, rgb(col));

        let mut rim = PathBuilder::stroke(px(1.3 + 0.8 * hl));
        push_arc(&mut rim, c, sec_out_r - 1.1, draw_a0 + 0.6, draw_a1 - 0.6, true);
        paint_path(
            window,
            rim,
            if hl > 0.08 {
                rgb(BRAND_ORANGE_BRIGHT).opacity(0.25 + 0.60 * hl)
            } else {
                rgb(0xffffff).opacity(0.24)
            },
        );
    }

    // 4. Departing sector radially peeling out from 3 o'clock
    if let Some(dep) = departing {
        let ease_d = smoothstep_art(dep.t.clamp(0., 1.));
        let alpha = 1.0 - ease_d;
        if alpha > 0.01 {
            let mid_deg = (dep.a0 + dep.a1) * 0.5;
            let shifted_c = c + polar(Point::default(), 20.0 + ease_d * 46.0, mid_deg);
            let mut seg = PathBuilder::fill();
            push_arc(
                &mut seg,
                shifted_c,
                out_r + geom.protrude_extra,
                dep.a0 + gap,
                dep.a1 - gap,
                true,
            );
            push_arc(
                &mut seg,
                shifted_c,
                in_r + 8.0 * ease_d,
                dep.a1 - gap,
                dep.a0 + gap,
                false,
            );
            seg.close();
            paint_path(
                window,
                seg,
                rgb(if dep.cleaned { BRAND_ORANGE } else { 0x229674 }).opacity(alpha),
            );
        }
    }

    // 4b. Time-Rewind Undo reverse fly-in sector
    if let Some(rew) = rewinding {
        let inv = 1.0 - smoothstep_art(rew.t.clamp(0., 1.));
        let alpha = 0.35 + 0.65 * (1.0 - inv);
        let mid_deg = (rew.a0 + rew.a1) * 0.5;
        let shifted_c = c + polar(Point::default(), 48.0 * inv, mid_deg);
        let mut seg = PathBuilder::fill();
        push_arc(
            &mut seg,
            shifted_c,
            out_r + geom.protrude_extra * (1.0 - inv * 0.2),
            rew.a0 + gap,
            rew.a1 - gap,
            true,
        );
        push_arc(
            &mut seg,
            shifted_c,
            in_r + 10.0 * inv,
            rew.a1 - gap,
            rew.a0 + gap,
            false,
        );
        seg.close();
        paint_path(
            window,
            seg,
            rgb(if rew.cleaned {
                BRAND_ORANGE_BRIGHT
            } else {
                0x229674
            })
            .opacity(alpha),
        );
    }

    // 5. Focused Protruding Brand-Orange Logo Blade
    let intent_extra = match hover_intent {
        HoverIntent::Clean => 7.0,
        HoverIntent::Keep => -3.5,
        HoverIntent::None => 0.0,
    };
    if let Some(sec) = sectors.iter().find(|s| s.focused && !s.resolved) {
        let draw_a0 = sec.a0 + gap + dial_rot_deg;
        let draw_a1 = sec.a1 - gap + dial_rot_deg;
        if draw_a1 > draw_a0 + 0.5 {
            let pop = ease_out_back_soft(blade_pop_t.clamp(0., 1.)).max(0.);
            let breath = (breath_phase * TAU).sin() * 0.5 + 0.5;
            let breath_lift = if hover_intent == HoverIntent::None {
                breath * 2.4
            } else {
                0.0
            };
            let blade_out = out_r + (geom.protrude_extra + intent_extra + breath_lift) * pop;
            let mid_deg = (draw_a0 + draw_a1) * 0.5;
            has_active_blade = true;
            is_active_review = sec.review_only;

            let keep_tint = hover_intent == HoverIntent::Keep;
            let clean_cock = hover_intent == HoverIntent::Clean && !sec.review_only;
            let primary_col = if keep_tint {
                0x229674
            } else if sec.review_only {
                0xd97706
            } else if clean_cock {
                0xff5a0d
            } else {
                BRAND_ORANGE
            };
            let highlight_col = if keep_tint {
                0x7ee0bf
            } else if sec.review_only {
                0xfcd34d
            } else {
                0xffb082
            };
            let edge_col = if keep_tint {
                0x156b51
            } else if sec.review_only {
                0x92400e
            } else {
                0xbe3400
            };

            for (sh_off, sh_a) in [(9.0, 0.065_f32), (4.5, 0.085)] {
                let sc = c + point(px(sh_off * 0.45), px(sh_off));
                let mut sh = PathBuilder::fill();
                push_arc(&mut sh, sc, blade_out, draw_a0, draw_a1, true);
                push_arc(&mut sh, sc, in_r, draw_a1, draw_a0, false);
                sh.close();
                paint_path(window, sh, rgb(0x000000).opacity(sh_a * pop.min(1.0)));
            }

            let glow_boost = (if clean_cock { 1.45 } else { 1.0 }) * (0.88 + 0.30 * breath);
            let glow_pt = polar(c, (blade_out + in_r) * 0.52, mid_deg);
            let base_g = blade_out - in_r;
            for (scale_g, a_g) in [(1.30_f32, 0.022_f32), (1.05, 0.032), (0.82, 0.044)] {
                ellipse_glow(
                    window,
                    glow_pt,
                    base_g * scale_g,
                    base_g * scale_g,
                    rgb(primary_col).opacity((a_g * glow_boost).min(0.20) * pop.min(1.0)),
                );
            }

            let mut seg = PathBuilder::fill();
            push_arc(&mut seg, c, blade_out, draw_a0, draw_a1, true);
            push_arc(&mut seg, c, in_r, draw_a1, draw_a0, false);
            seg.close();
            paint_path(window, seg, rgb(primary_col));

            let mut sheen = PathBuilder::stroke(px(4.2));
            push_arc(&mut sheen, c, blade_out - 4.2, draw_a0 + 2.0, draw_a1 - 2.0, true);
            paint_path(window, sheen, rgb(highlight_col).opacity(0.65));

            let glint_deg = mid_deg + ((light_deg - mid_deg).to_radians().sin() * 14.0);
            if glint_deg > draw_a0 + 6.0 && glint_deg < draw_a1 - 6.0 {
                let mut glint = PathBuilder::stroke(px(3.0));
                push_arc(
                    &mut glint,
                    c,
                    blade_out - 3.5,
                    (glint_deg - 7.0).max(draw_a0 + 2.0),
                    (glint_deg + 7.0).min(draw_a1 - 2.0),
                    true,
                );
                paint_path(window, glint, rgb(0xffffff).opacity(0.52));
            }

            let mut lip = PathBuilder::stroke(px(2.0));
            push_arc(&mut lip, c, blade_out - 0.9, draw_a0, draw_a1, true);
            paint_path(window, lip, rgb(edge_col).opacity(0.75));
        }
    }

    // 5b. 0.50s Brand-Orange Radar Slice Beam
    if let Some(rt) = radar_t {
        let rt = rt.clamp(0., 1.);
        if rt > 0.005 && rt < 0.995 {
            let fade = if rt < 0.12 {
                rt / 0.12
            } else if rt > 0.78 {
                (1.0 - rt) / 0.22
            } else {
                1.0
            };
            let beam_deg = -90.0 + smoothstep_art(rt) * 360.0;
            for (tail_deg, alpha_s) in [(36.0_f32, 0.045_f32), (24.0, 0.075), (14.0, 0.115)] {
                let mut fan = PathBuilder::fill();
                push_arc(&mut fan, c, out_r + 14.0, beam_deg - tail_deg, beam_deg, true);
                push_arc(&mut fan, c, in_r - 4.0, beam_deg, beam_deg - tail_deg, false);
                fan.close();
                paint_path(window, fan, rgb(BRAND_ORANGE_BRIGHT).opacity(alpha_s * fade));
            }
            let mut ray = PathBuilder::stroke(px(2.4));
            ray.move_to(polar(c, in_r - 2.0, beam_deg));
            ray.line_to(polar(c, out_r + 18.0, beam_deg));
            paint_path(window, ray, rgb(BRAND_ORANGE).opacity(0.96 * fade));
            let tip = polar(c, out_r + 18.0, beam_deg);
            disc(window, tip, 8.0, rgb(BRAND_ORANGE_BRIGHT).opacity(0.32 * fade));
            disc(window, tip, 3.4, rgb(0xffffff).opacity(0.95 * fade));
        }
    }

    // 5c. Concentric Batch-Cleared Pulse Wave
    if let Some(pt) = cleared_pulse_t {
        let pt = pt.clamp(0., 1.);
        if pt > 0.005 && pt < 0.995 {
            let ease_p = smoothstep_art(pt);
            let p_alpha = 1.0 - ease_p;
            let mut wave = PathBuilder::stroke(px(2.6 * (1.0 - ease_p * 0.5)));
            push_arc(&mut wave, c, out_r + 4.0 + ease_p * 56.0, -90., 270., true);
            paint_path(window, wave, rgb(BRAND_ORANGE).opacity(0.66 * p_alpha));
            let mut wave2 = PathBuilder::stroke(px(1.5));
            push_arc(&mut wave2, c, out_r - 6.0 + ease_p * 32.0, -90., 270., true);
            paint_path(window, wave2, rgb(0x229674).opacity(0.48 * p_alpha));
        }
    }

    // 6. Sculpted Center Dial Face + Inner Progress Arc
    let center_bounds = Bounds::new(
        c - point(px(in_r), px(in_r)),
        size(px(in_r * 2.), px(in_r * 2.)),
    );
    window.paint_drop_shadows(
        center_bounds,
        Corners::all(px(in_r)),
        &[BoxShadow::new(px(0.), px(10.), rgb(0x000000).opacity(0.095).into())
            .blur_radius(px(22.))],
    );
    window.paint_quad(
        fill(center_bounds, rgb(0xffffff))
            .corner_radii(px(in_r))
            .border_widths(px(1.5))
            .border_color(rgb(0xdedad0)),
    );
    let mut bezel_glint = PathBuilder::stroke(px(2.0));
    push_arc(&mut bezel_glint, c, in_r - 0.8, light_deg - 38.0, light_deg + 38.0, true);
    paint_path(window, bezel_glint, rgb(0xffffff).opacity(0.65));

    let arc_r = in_r - 7.5;
    let mut inner_track = PathBuilder::stroke(px(2.4));
    push_arc(&mut inner_track, c, arc_r, -90., 270., true);
    paint_path(window, inner_track, rgb(0xf1efe9));

    let clamped_done = done_ratio.clamp(0., 1.);
    if clamped_done > 0.01 {
        let mut prog = PathBuilder::stroke(px(2.6));
        push_arc(&mut prog, c, arc_r, -90., -90. + clamped_done * 360., true);
        let arc_col = if clamped_done >= 0.999 {
            0x229674
        } else {
            BRAND_ORANGE
        };
        paint_path(window, prog, rgb(arc_col).opacity(0.88));
    }

    // 7. Fixed 3 o'clock precision reticle
    if has_active_blade {
        let line_col = if hover_intent == HoverIntent::Keep {
            0x229674
        } else if is_active_review {
            0xd97706
        } else {
            BRAND_ORANGE
        };
        let pop = ease_out_back_soft(blade_pop_t.clamp(0., 1.)).clamp(0., 1.15);
        let lock_r = out_r + (geom.protrude_extra + intent_extra) * pop + 7.5;
        let mut lock_arc = PathBuilder::stroke(px(1.8));
        push_arc(&mut lock_arc, c, lock_r + 4.0, -11.0, 11.0, true);
        paint_path(window, lock_arc, rgb(line_col).opacity(0.68));

        let tip = polar(c, lock_r + 2.0, 0.0);
        let mut tri = PathBuilder::fill();
        tri.move_to(tip);
        tri.line_to(tip + point(px(8.0), px(-4.8)));
        tri.line_to(tip + point(px(8.0), px(4.8)));
        tri.close();
        paint_path(window, tri, rgb(line_col).opacity(0.96));
    }
}

/// Paints the Sovereign Floating AI Spirit Orb + Gravity Singularity Card Absorption +
/// Orbiting Accretion Motes + Spit-Back Reverse Ejection + Luminous Filament Tether.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_floating_ai_entity(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    orb_pos: (f32, f32),
    orb_vel: (f32, f32),
    trail: &[(f32, f32)],
    tether_anchor: Option<(f32, f32)>,
    mood: AiMood,
    phase: f32,
    scan_pulse: Option<f32>,
    absorbed_count: usize,
    absorbed_bytes: u64,
    absorb_fx: Option<(f32, (f32, f32, f32, f32), (f32, f32), usize)>,
    spit_fx: Option<(f32, f32, f32)>,
    orb_hovered: bool,
) {
    let o = bounds.origin;
    let p = o + point(px(orb_pos.0), px(orb_pos.1));
    let (primary, bright) = match mood {
        AiMood::BrandOrange => (BRAND_ORANGE, 0xff8a47),
        AiMood::ShieldEmerald => (0x229674, 0x6ee7c2),
        AiMood::AbsorbingGold => (0xff580a, 0xffb347),
    };
    let breath = (phase * TAU).sin() * 0.5 + 0.5;

    // 0. Card + Sector Gravity Singularity Suck-In!
    let mut gulp_scale = 1.0_f32;
    if let Some((raw_t, (rx, ry, rw, rh), (sx, sy), count)) = absorb_fx {
        let t = raw_t.clamp(0., 1.);
        if t < 0.68 {
            let pull = smoothstep_art((t / 0.64).clamp(0., 1.));
            let inv = 1.0 - pull;
            let card_cx = rx + rw * 0.5;
            let card_cy = ry + rh * 0.5;
            let ghost_cx = card_cx + (orb_pos.0 - card_cx) * pull * pull;
            let ghost_cy = card_cy + (orb_pos.1 - card_cy) * pull - (pull * (1.0 - pull) * 44.0);
            let gw = (rw * (inv * inv * 0.92 + 0.04)).max(14.0);
            let gh = (rh * (inv * inv * 0.92 + 0.04)).max(10.0);
            let ga = (inv * 0.92).clamp(0., 0.92);

            let corners = [
                (ghost_cx - gw * 0.48, ghost_cy - gh * 0.45),
                (ghost_cx + gw * 0.48, ghost_cy - gh * 0.45),
                (ghost_cx - gw * 0.48, ghost_cy + gh * 0.45),
                (ghost_cx + gw * 0.48, ghost_cy + gh * 0.45),
            ];
            for (ci, &(cx0, cy0)) in corners.iter().enumerate() {
                let c_pt = o + point(px(cx0), px(cy0));
                let ctrl = o + point(
                    px((cx0 + orb_pos.0) * 0.5),
                    px((cy0 + orb_pos.1) * 0.5 + if ci < 2 { -26. } else { 26. }),
                );
                let mut stream = PathBuilder::stroke(px(1.8 + 1.4 * pull));
                stream.move_to(c_pt);
                stream.cubic_bezier_to(p, ctrl, p);
                paint_path(window, stream, rgb(BRAND_ORANGE_BRIGHT).opacity(0.62 * ga));
            }

            let ghost_rect = Bounds::new(
                o + point(px(ghost_cx - gw * 0.5), px(ghost_cy - gh * 0.5)),
                size(px(gw), px(gh)),
            );
            let corner_r = (18.0 * inv + 14.0 * pull).min(gh * 0.5);
            window.paint_quad(
                fill(ghost_rect, rgb(0xffffff).opacity(0.92 * ga))
                    .corner_radii(px(corner_r))
                    .border_widths(px(2.0))
                    .border_color(rgb(BRAND_ORANGE_BRIGHT).opacity(0.95 * ga)),
            );
            if gh > 18.0 {
                window.paint_quad(
                    fill(
                        Bounds::new(
                            ghost_rect.origin + point(px(4. * inv), px(4. * inv)),
                            size(px((gw - 8. * inv).max(4.)), px((6. * inv).max(2.5))),
                        ),
                        rgb(BRAND_ORANGE).opacity(0.95 * ga),
                    )
                    .corner_radii(px(3.)),
                );
            }

            let sec_pt = o + point(px(sx), px(sy));
            let beads = count.clamp(1, 4);
            for b in 0..beads {
                let bt = ((t - b as f32 * 0.06) / 0.56).clamp(0., 1.);
                if bt > 0.01 && bt < 0.99 {
                    let bp = smoothstep_art(bt);
                    let arc_ctrl = o + point(
                        px((sx + orb_pos.0) * 0.5),
                        px((sy + orb_pos.1) * 0.5 + (b as f32 - 1.0) * 28.0),
                    );
                    let bead_pos = eval_cubic(sec_pt, arc_ctrl, p, p, bp);
                    let b_alpha = (1.0 - bp * 0.45).clamp(0., 1.);
                    disc(
                        window,
                        bead_pos,
                        9.0 * (1.0 - bp * 0.4),
                        rgb(BRAND_ORANGE_BRIGHT).opacity(0.32 * b_alpha),
                    );
                    disc(
                        window,
                        bead_pos,
                        5.2 * (1.0 - bp * 0.3),
                        rgb(BRAND_ORANGE).opacity(b_alpha),
                    );
                    disc(window, bead_pos, 2.4, rgb(0xffffff).opacity(0.9 * b_alpha));
                }
            }
        }

        if t > 0.36 {
            let gt = ((t - 0.36) / 0.64).clamp(0., 1.);
            gulp_scale =
                1.0 + (gt * std::f32::consts::PI * 1.35).sin().max(-0.14) * (1.0 - gt) * 0.52;
            let ew = smoothstep_art(gt);
            let wa = 1.0 - ew;
            let mut ring1 = PathBuilder::stroke(px(3.2 * (1.0 - ew * 0.5)));
            push_arc(&mut ring1, p, 20.0 + ew * 58.0, -90., 270., true);
            paint_path(window, ring1, rgb(BRAND_ORANGE).opacity(0.78 * wa));
            let mut ring2 = PathBuilder::stroke(px(1.6));
            push_arc(&mut ring2, p, 14.0 + ew * 36.0, -90., 270., true);
            paint_path(window, ring2, rgb(0xffb347).opacity(0.68 * wa));
        }
    }

    // 1. Luminous Filament Tether -> 3 o'clock protruding blade
    if let Some((ax, ay)) = tether_anchor {
        let a = o + point(px(ax), px(ay));
        let dx = orb_pos.0 - ax;
        let dy = orb_pos.1 - ay;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist > 14.0 && dist < 420.0 {
            let tether_alpha = (1.0 - (dist / 420.0)).clamp(0.32, 0.92);
            let mid_y = (ay + orb_pos.1) * 0.5 - 8.0;
            let c1 = o + point(px(ax + dx * 0.35), px(mid_y));
            let c2 = o + point(px(orb_pos.0 - dx * 0.35), px(mid_y));
            let mut fil = PathBuilder::stroke(px(1.8)).dash_array(&[px(4.5), px(4.0)]);
            fil.move_to(a);
            fil.cubic_bezier_to(p, c1, c2);
            paint_path(window, fil, rgb(primary).opacity(0.75 * tether_alpha));

            let sp = eval_cubic(a, c1, c2, p, (phase * 1.45).fract());
            disc(window, sp, 5.2, rgb(bright).opacity(0.28 * tether_alpha));
            disc(window, sp, 2.4, rgb(primary).opacity(0.96 * tether_alpha));
            disc(window, a, 4.0, rgb(primary).opacity(0.88 * tether_alpha));
        }
    }

    // 2. Liquid-energy comet trail
    if trail.len() >= 2 {
        let n = trail.len();
        for i in 1..n {
            let f = i as f32 / (n - 1) as f32;
            let p0 = o + point(px(trail[i - 1].0), px(trail[i - 1].1));
            let p1 = o + point(px(trail[i].0), px(trail[i].1));
            let seg_a = (f * f * f) * 0.32;
            if seg_a > 0.01 {
                let mut seg = PathBuilder::stroke(px(2.0 + 10.0 * f * f));
                seg.move_to(p0);
                seg.line_to(p1);
                paint_path(window, seg, rgb(primary).opacity(seg_a));
            }
        }
    }

    // 3. Expanding Scan / Shield Ripple + Spit-Back Chip Flight
    if let Some(sp) = scan_pulse {
        let ep = smoothstep_art(sp);
        let mut wave = PathBuilder::stroke(px(2.4 * (1.0 - ep * 0.4)));
        push_arc(&mut wave, p, 18.0 + ep * 54.0, -90., 270., true);
        paint_path(window, wave, rgb(primary).opacity(0.75 * (1.0 - ep)));
    }

    if let Some((st, tx, ty)) = spit_fx {
        let ep = smoothstep_art(st);
        let target = o + point(px(tx), px(ty));
        let ctrl = o + point(px((orb_pos.0 + tx) * 0.5), px((orb_pos.1 + ty) * 0.5 - 46.0));
        let pos = eval_cubic(p, ctrl, target, target, ep);
        let a = (1.0 - (ep - 0.75).max(0.0) * 4.0).clamp(0., 1.);

        let mut arc = PathBuilder::stroke(px(1.8)).dash_array(&[px(4.), px(4.)]);
        arc.move_to(p);
        let (tc1, tc2, tend) = partial_cubic(p, ctrl, target, target, ep);
        arc.cubic_bezier_to(tend, tc1, tc2);
        paint_path(window, arc, rgb(BRAND_ORANGE_BRIGHT).opacity(0.55 * a));

        let cw = 44.0 * (0.45 + 0.55 * ep);
        let ch = 26.0 * (0.45 + 0.55 * ep);
        let rect = Bounds::new(pos - point(px(cw * 0.5), px(ch * 0.5)), size(px(cw), px(ch)));
        window.paint_quad(
            fill(rect, rgb(0xffffff).opacity(0.95 * a))
                .corner_radii(px(6.))
                .border_widths(px(1.8))
                .border_color(rgb(BRAND_ORANGE).opacity(a)),
        );
    }

    // 4. Living Spirit Blade. The overview uses a pure posture mark: no face,
    // eyes, or circular mascot body. During movement it points in its travel
    // direction; at rest it returns to the approved 319° parking angle.
    let speed = (orb_vel.0 * orb_vel.0 + orb_vel.1 * orb_vel.1).sqrt();
    let rest_angle = 319.0_f32.to_radians();
    let (dir_x, dir_y) = if speed > 18.0 {
        (orb_vel.0 / speed, orb_vel.1 / speed)
    } else {
        (rest_angle.cos(), rest_angle.sin())
    };
    let perp = (-dir_y, dir_x);
    let charge = (absorbed_bytes as f32 / (1024.0 * 1024.0 * 1024.0)).clamp(0.0, 8.0);
    let length =
        (44.0 + charge * 0.35 + breath * 2.0 + if orb_hovered { 2.0 } else { 0.0 }) * gulp_scale;
    let half = 10.0;
    let tip = p + point(px(dir_x * length), px(dir_y * length));
    let base = p - point(px(dir_x * 8.0), px(dir_y * 8.0));
    let left = base + point(px(perp.0 * half), px(perp.1 * half));
    let right = base - point(px(perp.0 * half), px(perp.1 * half));
    let mut blade_shadow = PathBuilder::fill();
    blade_shadow.move_to(tip + point(px(2.0), px(3.0)));
    blade_shadow.line_to(left + point(px(2.0), px(3.0)));
    blade_shadow.line_to(right + point(px(2.0), px(3.0)));
    blade_shadow.close();
    paint_path(window, blade_shadow, rgb(RING_INK).opacity(0.28));
    let mut blade = PathBuilder::fill();
    blade.move_to(tip);
    blade.line_to(left);
    blade.line_to(right);
    blade.close();
    paint_path(window, blade, rgb(primary));
    let mut blade_highlight = PathBuilder::stroke(px(1.6));
    blade_highlight.move_to(tip);
    blade_highlight.line_to(left);
    paint_path(window, blade_highlight, rgb(bright).opacity(0.85));
    let orb_r = 12.0 + (absorbed_count.min(8) as f32 * 0.55);

    // 5. Orbiting Planetary Accretion Motes (1 per absorbed item, up to 12)
    let mote_count = absorbed_count.min(12);
    if mote_count > 0 {
        let orbit_r = orb_r + 8.5;
        let mut orbit_rail = PathBuilder::stroke(px(1.0));
        push_arc(&mut orbit_rail, p, orbit_r, -90., 270., true);
        paint_path(window, orbit_rail, rgb(BRAND_ORANGE_BRIGHT).opacity(0.28));
        for m in 0..mote_count {
            let deg = phase * 360.0 * 0.95 + (m as f32 / mote_count as f32) * 360.0;
            let mp = polar(p, orbit_r, deg);
            disc(window, mp, 4.4, rgb(BRAND_ORANGE_BRIGHT).opacity(0.28));
            disc(window, mp, 2.3, rgb(BRAND_ORANGE));
            disc(window, mp, 1.1, rgb(0xffffff).opacity(0.95));
        }
    } else {
        let orbit_pt = polar(p, orb_r + 6.5, phase * 360.0 * 1.8);
        disc(window, orbit_pt, 3.6, rgb(bright).opacity(0.32));
        disc(window, orbit_pt, 1.9, rgb(0xffffff).opacity(0.95));
    }
}

// =============================================================================
// 4. AIMRAN Hover Micro-Interactions (Button Sheen, Border Beam, Card Spotlight)
// =============================================================================

/// Diagonal specular light sheen sweeping smoothly across a hovered CTA button (`t: 0..1`).
pub(super) fn paint_button_sheen(window: &mut Window, bounds: Bounds<Pixels>, t: f32) {
    let t = t.clamp(0., 1.);
    if t <= 0.005 || t >= 0.995 {
        return;
    }
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;
    let ease = smoothstep_art(t);
    let fade = (t * 5.0).min(1.0) * ((1.0 - t) * 4.5).min(1.0);
    let band_w = (w * 0.24).clamp(32.0, 68.0);
    let slant = h * 0.42;
    let x_center = -band_w + (w + band_w * 2.0 + slant) * ease;

    for (scale_w, alpha) in [(1.0_f32, 0.14_f32), (0.48, 0.26)] {
        let hw = band_w * 0.5 * scale_w;
        let x0_top = (x_center - hw).clamp(0.0, w);
        let x1_top = (x_center + hw).clamp(0.0, w);
        let x0_bot = (x_center - hw - slant).clamp(0.0, w);
        let x1_bot = (x_center + hw - slant).clamp(0.0, w);
        if (x1_top - x0_top) > 1.0 || (x1_bot - x0_bot) > 1.0 {
            let mut beam = PathBuilder::fill();
            beam.move_to(o + point(px(x0_top), px(0.)));
            beam.line_to(o + point(px(x1_top), px(0.)));
            beam.line_to(o + point(px(x1_bot), px(h)));
            beam.line_to(o + point(px(x0_bot), px(h)));
            beam.close();
            paint_path(window, beam, rgb(0xffffff).opacity(alpha * fade));
        }
    }
}

/// Orbiting luminous comet beam gliding smoothly along a rounded rectangle's perimeter.
pub(super) fn paint_border_beam(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    phase: f32,
    radius: f32,
    color: u32,
    alpha: f32,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 12.0 || h < 12.0 || alpha <= 0.01 {
        return;
    }
    let r = radius.min(w * 0.48).min(h * 0.48);
    let o = bounds.origin;
    let straight_w = (w - 2.0 * r).max(0.0);
    let straight_h = (h - 2.0 * r).max(0.0);
    let corner_arc = 0.25 * TAU * r;
    let perim = 2.0 * (straight_w + straight_h) + 4.0 * corner_arc;
    if perim < 1.0 {
        return;
    }

    let sample_perim = |dist_in: f32| -> Point<Pixels> {
        let mut d = dist_in.rem_euclid(perim);
        if d <= straight_w {
            return o + point(px(r + d), px(0.5));
        }
        d -= straight_w;
        if d <= corner_arc {
            return polar(o + point(px(w - r), px(r)), r - 0.5, -90.0 + (d / corner_arc) * 90.0);
        }
        d -= corner_arc;
        if d <= straight_h {
            return o + point(px(w - 0.5), px(r + d));
        }
        d -= straight_h;
        if d <= corner_arc {
            return polar(o + point(px(w - r), px(h - r)), r - 0.5, (d / corner_arc) * 90.0);
        }
        d -= corner_arc;
        if d <= straight_w {
            return o + point(px(w - r - d), px(h - 0.5));
        }
        d -= straight_w;
        if d <= corner_arc {
            return polar(o + point(px(r), px(h - r)), r - 0.5, 90.0 + (d / corner_arc) * 90.0);
        }
        d -= corner_arc;
        if d <= straight_h {
            return o + point(px(0.5), px(h - r - d));
        }
        d -= straight_h;
        polar(
            o + point(px(r), px(r)),
            r - 0.5,
            180.0 + (d / corner_arc).clamp(0., 1.) * 90.0,
        )
    };

    let head_dist = phase.fract() * perim;
    let tail_len = (perim * 0.16).clamp(48.0, 140.0);
    let steps = 18usize;
    for i in 0..steps {
        let f0 = i as f32 / steps as f32;
        let f1 = (i + 1) as f32 / steps as f32;
        let p0 = sample_perim(head_dist - tail_len * (1.0 - f0));
        let p1 = sample_perim(head_dist - tail_len * (1.0 - f1));
        let mut seg = PathBuilder::stroke(px(1.6 + 1.1 * f1));
        seg.move_to(p0);
        seg.line_to(p1);
        paint_path(window, seg, rgb(color).opacity((f1 * f1) * 0.88 * alpha));
    }
    let head = sample_perim(head_dist);
    disc(window, head, 4.0, rgb(color).opacity(0.32 * alpha));
    disc(window, head, 1.8, rgb(0xffffff).opacity(0.88 * alpha));
}

/// Cursor-following soft radial spotlight glow on hovered Decision Card.
pub(super) fn paint_card_spotlight(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    cursor_local: Option<(f32, f32)>,
    color: u32,
) {
    let Some((lx, ly)) = cursor_local else {
        return;
    };
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if lx < -60.0 || lx > w + 60.0 || ly < -60.0 || ly > h + 60.0 {
        return;
    }
    let center = bounds.origin + point(px(lx), px(ly));
    for (r, a) in [(175.0_f32, 0.022_f32), (118.0, 0.032), (68.0, 0.045)] {
        ellipse_glow(window, center, r, r, rgb(color).opacity(a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dashao_huo::ai::Decision;
    use dashao_huo::model::{Advice, Entry, Kind};
    use dashao_huo::scan::Update;

    #[core::prelude::v1::test]
    fn dial_sectors_sum_to_360_and_preserve_real_byte_order() {
        let sizes = [10_000_000_000u64, 4_000_000_000, 1_500_000_000, 200_000_000];
        let spans = compute_dial_sectors(&sizes);
        assert_eq!(spans.len(), 4);
        assert!((spans[0].0 - (-90.0)).abs() < 1e-3);
        assert!((spans[3].1 - 270.0).abs() < 1e-3);
        let widths: Vec<f32> = spans.iter().map(|(a, b)| b - a).collect();
        let total: f32 = widths.iter().sum();
        assert!((total - 360.0).abs() < 1e-2);
        assert!(widths[0] > widths[1] && widths[1] > widths[2] && widths[2] > widths[3]);
    }

    #[core::prelude::v1::test]
    fn build_dial_batches_chunks_real_tour_by_risk_tier_max_6() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        let mut entries = Vec::new();
        let mut decisions = HashMap::new();
        for i in 0..8 {
            let name = format!("cache-{i}");
            let path = root.join(&name);
            entries.push(Entry {
                name: name.clone(),
                path: path.clone(),
                is_dir: true,
                size: (i as u64 + 1) * 1024,
                complete: true,
                modified: None,
                kind: Kind::Other,
                advice: Advice::Review,
            });
            decisions.insert(
                path,
                Decision {
                    purpose: format!("缓存类型 {i}"),
                    advice: Some(Advice::Clean),
                    reason: "临时缓存".into(),
                    impact: "无影响".into(),
                    ..Default::default()
                },
            );
        }
        let review_path = root.join("project-data");
        entries.push(Entry {
            name: "project-data".into(),
            path: review_path.clone(),
            is_dir: true,
            size: 9_000,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        });
        decisions.insert(
            review_path,
            Decision {
                purpose: "项目数据".into(),
                advice: Some(Advice::Review),
                reason: "需确认".into(),
                impact: "影响工程".into(),
                ..Default::default()
            },
        );
        let keep = dashao_huo::keep::KeepList::default();
        page.apply(Update::Listed(entries));
        page.apply(Update::Done);
        page.apply_recognition(&decisions, &keep);

        let tour = crate::proactive::build_tour(root, 1, &[&page]).expect("tour");
        let batches = build_dial_batches(&tour);
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0].group_indices.len(), 6);
        assert_eq!(batches[1].group_indices.len(), 2);
        assert_eq!(batches[2].group_indices.len(), 1);
        assert_eq!(batches[0].tier, Some(Advice::Suggested));
        assert_eq!(batches[1].tier, Some(Advice::Suggested));
        assert_eq!(batches[2].tier, Some(Advice::Review));
    }

    #[core::prelude::v1::test]
    fn floating_ai_absorbs_and_grows_with_real_bytes() {
        let mut ai = FloatingAi::new((520., 340.));
        let r0 = ai.visual_radius();
        ai.begin_absorb((560., 180., 380., 360.), (460., 340.), 2);
        assert_eq!(ai.mood, AiMood::AbsorbingGold);
        assert!(ai.absorb_state().is_some());
        ai.sync_absorbed(4, 9 * 1024 * 1024 * 1024);
        assert!(ai.visual_radius() > r0 + 5.0);
        ai.begin_spit_back((420., 340.));
        assert!(ai.spit_progress().is_some());
    }

    #[core::prelude::v1::test]
    fn plan_c_geometry_and_clear_group_choice_round_trip() {
        let g = AiDialGeometry::for_bounds(Bounds::new(
            Point::default(),
            size(px(1280.), px(760.)),
        ));
        assert!(g.card_w >= 640.0, "expected spacious 2-col card wall, got {}", g.card_w);
        assert!(g.outer_r >= 112.0 && g.outer_r <= 160.0);
        let orb_x: f32 = g.orb_pos.x.into();
        let center_x: f32 = g.center.x.into();
        assert!(orb_x > center_x + g.outer_r && orb_x < g.card_left);

        let root = PathBuf::from(r"R:\");
        let mut page = Page::new(root.clone());
        let p = root.join("temp-cache");
        page.apply(Update::Listed(vec![Entry {
            name: "temp-cache".into(),
            path: p.clone(),
            is_dir: true,
            size: 4096,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(
            p.clone(),
            Decision {
                purpose: "测试缓存".into(),
                advice: Some(Advice::Clean),
                reason: "临时缓存".into(),
                impact: "无影响".into(),
                ..Default::default()
            },
        );
        page.apply_recognition(&decisions, &dashao_huo::keep::KeepList::default());

        let mut tour = crate::proactive::build_tour(root, 1, &[&page]).expect("tour");
        let key = tour.groups[0].key.clone();
        tour.choose(&key, crate::proactive::Choice::Include);
        assert_eq!(tour.choice(&key), Some(crate::proactive::Choice::Include));
        assert_eq!(tour.plan_items().len(), 1);

        tour.clear_group_choice(&key);
        assert_eq!(tour.choice(&key), None);
        assert_eq!(tour.plan_items().len(), 0);
        assert!(tour.can_undo());
    }
}
