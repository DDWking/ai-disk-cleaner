//! Production Spatial MFT Disk Ring & 6-Card Overview Canvas:
//! - Segment arc lengths are strictly proportional to the real byte sizes of the
//!   current scope's direct children (from `atlas::collect_items`, never invented).
//! - Renders the warm pearl studio atmosphere, precision 60-tick chronograph ring,
//!   proportional segmented donut (brand orange `#FF4D00` for largest + Swiss gray
//!   ramp), curved dashed Bezier connectors anchored to each segment's true arc,
//!   and the living Floating AI Spirit Orb.
use super::*;
use std::path::{Path, PathBuf};

pub(super) const BG_PEARL: u32 = 0xfcfbf8;
pub(super) const BRAND_ORANGE: u32 = 0xff4d00;
pub(super) const BRAND_ORANGE_BRIGHT: u32 = 0xff5000;
pub(super) const BRAND_ORANGE_HOVER: u32 = 0xe64500;
pub(super) const BRAND_ORANGE_SOFT: u32 = 0xfff1eb;
pub(super) const BRAND_ORANGE_BORDER: u32 = 0xffd6c2;
pub(super) const BRAND_ORANGE_TEXT: u32 = 0xc43b08;
pub(super) const RING_INK: u32 = 0x161615;
pub(super) const RING_MUTED: u32 = 0x6e6d68;
pub(super) const RING_LINE: u32 = 0xe6e3dc;

const SEGMENT_PALETTE: [u32; 6] = [
    0x181817, // charcoal
    0x4b2818, // warm dark brown
    0x252423, // graphite
    0x151514, // near black
    0x95897a, // warm stone
    0x302e2b, // soft graphite
];
const RING_SEAM_DEG: f64 = -20.5;

#[derive(Clone, Debug)]
pub(super) struct RingSlot {
    pub index: Option<usize>,
    pub path: PathBuf,
    pub title: String,
    pub subtitle: String,
    pub size: u64,
    pub percent: f32,
    pub is_dir: bool,
    pub summary_line: Option<String>,
    pub ring_color: u32,
    pub is_left: bool,
}

#[derive(Clone, Copy)]
pub(super) struct RingGeometry {
    pub center: Point<Pixels>,
    pub outer_r: f32,
    pub inner_r: f32,
}

impl RingGeometry {
    pub(super) fn for_bounds(bounds: Bounds<Pixels>) -> Self {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        // The approved 1280x800 frame uses a 208px outer radius. Keep that
        // proportion as the window changes, while leaving enough room for
        // radial labels and the fixed bottom action capsule.
        let outer_r = (h * 0.30).min(w * 0.1625).clamp(150., 230.);
        let inner_r = outer_r * 0.606;
        let center = bounds.origin + point(px(w * 0.5), px(h * 0.473));
        Self {
            center,
            outer_r,
            inner_r,
        }
    }
}

/// Build up to 5 real direct-child slots sorted descending by byte size.
/// When more than 5 direct children exist, items 5..N aggregate into the
/// final ("其他") sector with the exact byte sum.
pub(super) fn build_ring_slots(page: &Page) -> (Vec<RingSlot>, u64) {
    let items = atlas::collect_items(page);
    let logical_total = items
        .iter()
        .fold(0u64, |acc, item| acc.saturating_add(item.size));

    if items.is_empty() {
        return (Vec::new(), 0);
    }

    let pct_of = |sz: u64| -> f32 {
        if logical_total == 0 {
            0.0
        } else {
            ((sz as f64 / logical_total as f64) * 100.0).clamp(0.0, 100.0) as f32
        }
    };

    let mut slots = Vec::with_capacity(items.len().min(5));
    let direct_limit = if items.len() > 5 { 4 } else { items.len() };

    for (slot_idx, item) in items.iter().take(direct_limit).enumerate() {
        let summary_line = if item.is_dir && !item.remainder {
            top_children_summary(page, &item.entry_path)
        } else {
            None
        };
        let subtitle = if item.remainder {
            tr!("其余聚合项").to_owned()
        } else {
            display_path(&item.entry_path).replace('\u{200b}', "")
        };
        slots.push(RingSlot {
            index: item.index,
            path: item.entry_path.clone(),
            title: item.name.clone(),
            subtitle,
            size: item.size,
            percent: pct_of(item.size),
            is_dir: item.is_dir,
            summary_line,
            ring_color: SEGMENT_PALETTE[slot_idx % SEGMENT_PALETTE.len()],
            is_left: slot_idx < 3,
        });
    }

    if items.len() > 5 {
        let rest = &items[4..];
        let rest_size = rest
            .iter()
            .fold(0u64, |acc, item| acc.saturating_add(item.size));
        slots.push(RingSlot {
            index: None,
            path: page.path.clone(),
            title: tr!("其他").to_owned(),
            subtitle: tr!("含 {} 个项目", rest.len()),
            size: rest_size,
            percent: pct_of(rest_size),
            is_dir: false,
            summary_line: None,
            ring_color: SEGMENT_PALETTE[4],
            is_left: false,
        });
    }

    (slots, logical_total)
}

/// Real immediate-child summary (top 3 largest recorded children in `page.entries`),
/// returning `None` if no children were recorded for this folder.
fn top_children_summary(page: &Page, folder: &Path) -> Option<String> {
    let mut children: Vec<(&str, u64)> = page
        .entries
        .iter()
        .filter(|e| e.path != folder && e.path.parent() == Some(folder) && e.size > 0)
        .map(|e| (e.name.as_str(), e.size))
        .collect();
    if children.is_empty() {
        return None;
    }
    children.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    children.truncate(3);
    let joined = children
        .into_iter()
        .map(|(name, sz)| format!("{name} {}", bytes(sz)))
        .collect::<Vec<_>>()
        .join(" · ");
    Some(joined)
}

/// Compute strictly proportional clockwise arc spans `(start_deg, end_deg)` starting at
/// the demo's 339.5° seam and summing to exactly `360.0°`.
/// Every positive slice gets its true `size / total * 360°` angle; only slices smaller
/// than `3.5°` are lifted to a `3.5°` minimum visibility floor with the tiny deficit
/// deducted proportionally from the largest slices (`> 20°`) so visual proportionality
/// stays mathematically faithful.
pub(super) fn compute_proportional_spans(sizes: &[u64]) -> Vec<(f32, f32)> {
    let n = sizes.len();
    if n == 0 {
        return Vec::new();
    }
    let total: u128 = sizes.iter().map(|&s| u128::from(s)).sum();
    if total == 0 {
        let step = 360.0 / n as f32;
        return (0..n)
            .map(|i| {
                (
                    RING_SEAM_DEG as f32 + i as f32 * step,
                    RING_SEAM_DEG as f32 + (i + 1) as f32 * step,
                )
            })
            .collect();
    }

    let mut degs: Vec<f64> = sizes
        .iter()
        .map(|&s| (s as f64 / total as f64) * 360.0)
        .collect();

    const MIN_VISIBLE_DEG: f64 = 3.5;
    let mut deficit = 0.0_f64;
    for (&sz, d) in sizes.iter().zip(degs.iter_mut()) {
        if sz > 0 && *d < MIN_VISIBLE_DEG {
            deficit += MIN_VISIBLE_DEG - *d;
            *d = MIN_VISIBLE_DEG;
        }
    }
    if deficit > 0.0 {
        let donor_pool: f64 = degs
            .iter()
            .filter(|&&d| d > 20.0)
            .map(|&d| d - 20.0)
            .sum();
        if donor_pool > 0.0 {
            let take = deficit.min(donor_pool);
            for d in degs.iter_mut() {
                if *d > 20.0 {
                    *d -= take * ((*d - 20.0) / donor_pool);
                }
            }
        }
    }

    // Normalize sum strictly to 360.0°
    let sum: f64 = degs.iter().sum();
    if sum > 0.0 {
        let scale = 360.0 / sum;
        for d in degs.iter_mut() {
            *d *= scale;
        }
    }

    let mut out = Vec::with_capacity(n);
    let mut cursor = RING_SEAM_DEG;
    for (i, d) in degs.into_iter().enumerate() {
        let next = if i + 1 == n {
            RING_SEAM_DEG + 360.0
        } else {
            cursor + d
        };
        out.push((cursor as f32, next as f32));
        cursor = next;
    }
    out
}

fn polar(center: Point<Pixels>, radius: f32, angle_deg: f32) -> Point<Pixels> {
    let (s, c) = angle_deg.to_radians().sin_cos();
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
    let steps = ((span * 1.15).ceil() as usize).max(2);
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

fn paint_path(window: &mut Window, path: PathBuilder, color: Rgba) {
    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

fn disc(window: &mut Window, center: Point<Pixels>, radius: f32, color: Rgba) {
    if radius <= 0.2 {
        return;
    }
    let bounds = Bounds::new(
        center - point(px(radius), px(radius)),
        size(px(radius * 2.), px(radius * 2.)),
    );
    window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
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

/// Compute real proportional `(a0, a1, rgb_color)` segments for `MorphBridge` so the
/// circular splash morphs straight into the user's real scanned disk proportions!
pub(crate) fn morph_ring_segments(page: &Page) -> Vec<(f32, f32, u32)> {
    let (slots, _) = build_ring_slots(page);
    if slots.is_empty() {
        return Vec::new();
    }
    let sizes: Vec<u64> = slots.iter().map(|s| s.size).collect();
    let spans = compute_proportional_spans(&sizes);
    slots
        .iter()
        .enumerate()
        .map(|(i, s)| (spans[i].0, spans[i].1, s.ring_color))
        .collect()
}

/// Exact target ring `(center, outer_r, inner_r)` for the Overview stage bounds below topbar.
pub(crate) fn morph_target_ring(content_bounds: Bounds<Pixels>) -> (Point<Pixels>, f32, f32) {
    let g = RingGeometry::for_bounds(content_bounds);
    (g.center, g.outer_r, g.inner_r)
}

/// Paints the real proportional MFT ring core during `MorphBridge` handoff (100% matched to Overview).
pub(crate) fn paint_morph_ring_core(
    window: &mut Window,
    center: Point<Pixels>,
    outer_r: f32,
    inner_r: f32,
    segments: &[(f32, f32, u32)],
    rot_offset_deg: f32,
    alpha: f32,
) {
    if alpha <= 0.005 {
        return;
    }
    let shadow_bounds = Bounds::new(
        center - point(px(outer_r), px(outer_r - 8.)),
        size(px(outer_r * 2.), px(outer_r * 2.)),
    );
    window.paint_drop_shadows(
        shadow_bounds,
        Corners::all(px(outer_r)),
        &[
            BoxShadow::new(px(0.), px(14.), rgb(0x27272a).opacity(0.10 * alpha).into())
                .blur_radius(px(28.)),
            BoxShadow::new(
                px(6.),
                px(6.),
                rgb(BRAND_ORANGE).opacity(0.14 * alpha).into(),
            )
            .blur_radius(px(26.)),
        ],
    );

    for tick in 0..60 {
        let deg = -90.0 + tick as f32 * 6.0 + rot_offset_deg;
        let is_major = tick % 5 == 0;
        let r0 = outer_r + 7.5;
        let r1 = outer_r + if is_major { 14.5 } else { 11.0 };
        let mut line = PathBuilder::stroke(px(if is_major { 1.4 } else { 0.9 }));
        line.move_to(polar(center, r0, deg));
        line.line_to(polar(center, r1, deg));
        let col = if tick == 0 {
            rgb(BRAND_ORANGE).opacity(0.88 * alpha)
        } else if is_major {
            rgb(RING_INK).opacity(0.22 * alpha)
        } else {
            rgb(RING_INK).opacity(0.09 * alpha)
        };
        paint_path(window, line, col);
    }

    if segments.is_empty() {
        let mut track = PathBuilder::fill();
        push_arc(&mut track, center, outer_r, -90., 270., true);
        push_arc(&mut track, center, inner_r, 270., -90., false);
        track.close();
        paint_path(window, track, rgb(0xeeece6).opacity(alpha));
    } else {
        for (idx, &(a0, a1, color)) in segments.iter().enumerate() {
            let span = (a1 - a0).abs();
            let gap = if segments.len() == 1 {
                0.0
            } else {
                0.75_f32.min(span * 0.18)
            };
            let r_out = outer_r + if idx == 0 { 4.2 * alpha } else { 0.0 };
            let mut path = PathBuilder::fill();
            push_arc(
                &mut path,
                center,
                r_out,
                a0 + gap + rot_offset_deg,
                a1 - gap + rot_offset_deg,
                true,
            );
            push_arc(
                &mut path,
                center,
                inner_r,
                a1 - gap + rot_offset_deg,
                a0 + gap + rot_offset_deg,
                false,
            );
            path.close();
            paint_path(window, path, rgb(color).opacity(alpha));

            if idx == 0 && span > 10.0 {
                let mut sheen = PathBuilder::stroke(px(4.2));
                push_arc(
                    &mut sheen,
                    center,
                    r_out - 5.2,
                    a0 + 3.5 + rot_offset_deg,
                    a1 - 3.5 + rot_offset_deg,
                    true,
                );
                paint_path(window, sheen, rgb(0xff9c70).opacity(0.40 * alpha));
            }
        }
    }

    disc(window, center, inner_r + 1.5, rgb(0xffffff).opacity(0.96 * alpha));
    let inner_bounds = Bounds::new(
        center - point(px(inner_r), px(inner_r)),
        size(px(inner_r * 2.), px(inner_r * 2.)),
    );
    window.paint_quad(
        fill(inner_bounds, rgb(0xffffff).opacity(alpha))
            .corner_radii(px(inner_r))
            .border_widths(px(1.))
            .border_color(rgb(0xf0ece2).opacity(alpha)),
    );
}

/// Paints the warm-pearl studio atmosphere waves/glow with controllable `wave_alpha`
/// so `MorphBridge` and `Overview` share the exact same backdrop with zero handoff pop.
pub(crate) fn paint_atmosphere_layers(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    wave_alpha: f32,
) {
    let a_mul = wave_alpha.clamp(0.0, 1.0);
    if a_mul <= 0.005 {
        return;
    }
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;

    // Soft central warm radial glow behind the ring
    let glow_center = o + point(px(w * 0.50), px(h * 0.425));
    for (rx, ry, a) in [
        (w * 0.28, h * 0.34, 0.065_f32),
        (w * 0.19, h * 0.24, 0.055_f32),
        (w * 0.11, h * 0.15, 0.045_f32),
    ] {
        let rect = Bounds::new(
            glow_center - point(px(rx), px(ry)),
            size(px(rx * 2.), px(ry * 2.)),
        );
        window.paint_quad(
            fill(rect, rgb(0xff8c5a).opacity(a * a_mul)).corner_radii(px(rx.min(ry))),
        );
    }

    // Soft lower organic apricot wave
    let mut wave = PathBuilder::fill();
    wave.move_to(o + point(px(0.), px(h)));
    wave.line_to(o + point(px(0.), px(h * 0.87)));
    wave.cubic_bezier_to(
        o + point(px(w * 0.56), px(h * 0.96)),
        o + point(px(w * 0.18), px(h * 0.99)),
        o + point(px(w * 0.38), px(h * 0.98)),
    );
    wave.cubic_bezier_to(
        o + point(px(w), px(h * 0.72)),
        o + point(px(w * 0.78), px(h * 0.93)),
        o + point(px(w * 0.92), px(h * 0.82)),
    );
    wave.line_to(o + point(px(w), px(h)));
    wave.close();
    paint_path(window, wave, rgb(0xff8a57).opacity(0.11 * a_mul));
}

/// Paints the warm-pearl studio atmosphere with soft orange-peach organic bottom/top waves.
#[allow(dead_code)]
pub(crate) fn paint_atmosphere(window: &mut Window, bounds: Bounds<Pixels>) {
    window.paint_quad(fill(bounds, rgb(BG_PEARL)));
    paint_atmosphere_layers(window, bounds, 1.0);

    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;

    // Delicate corner registration brackets
    let pad = 16.0;
    let len = 10.0;
    let col = rgb(RING_INK).opacity(0.12);
    let corners = [
        (
            o + point(px(pad), px(pad + len)),
            o + point(px(pad), px(pad)),
            o + point(px(pad + len), px(pad)),
        ),
        (
            o + point(px(w - pad - len), px(pad)),
            o + point(px(w - pad), px(pad)),
            o + point(px(w - pad), px(pad + len)),
        ),
        (
            o + point(px(pad), px(h - pad - len)),
            o + point(px(pad), px(h - pad)),
            o + point(px(pad + len), px(h - pad)),
        ),
        (
            o + point(px(w - pad - len), px(h - pad)),
            o + point(px(w - pad), px(h - pad)),
            o + point(px(w - pad), px(h - pad - len)),
        ),
    ];
    for (a, b, c) in corners {
        let mut p = PathBuilder::stroke(px(1.2));
        p.move_to(a);
        p.line_to(b);
        p.line_to(c);
        paint_path(window, p, col);
    }
}

/// Paints the sculpted vector folder glyph used on directory cards.
pub(super) fn paint_folder_glyph(window: &mut Window, bounds: Bounds<Pixels>, highlight: bool) {
    let o = bounds.origin;
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let back_color = if highlight { 0xd1d5db } else { 0xc7cbd3 };
    let front_color = if highlight { 0xe2e5eb } else { 0xd8dce3 };

    let mut tab = PathBuilder::fill();
    tab.move_to(o + point(px(w * 0.08), px(h * 0.18)));
    tab.line_to(o + point(px(w * 0.42), px(h * 0.18)));
    tab.line_to(o + point(px(w * 0.52), px(h * 0.30)));
    tab.line_to(o + point(px(w * 0.92), px(h * 0.30)));
    tab.line_to(o + point(px(w * 0.92), px(h * 0.84)));
    tab.line_to(o + point(px(w * 0.08), px(h * 0.84)));
    tab.close();
    paint_path(window, tab, rgb(back_color));

    let front = Bounds::new(
        o + point(px(w * 0.07), px(h * 0.34)),
        size(px(w * 0.86), px(h * 0.52)),
    );
    window.paint_quad(fill(front, rgb(front_color)).corner_radii(px(w * 0.12)));
}

/// Pick a natural visual attachment angle inside `[a0, a1]` (or facing the card's side
/// when the arc spans wide across both halves) so dashed connectors always attach to
/// the segment's real arc without awkwardly crossing through the center!
fn connector_anchor_angle(a0: f32, a1: f32, is_left: bool, row_in_col: usize) -> f32 {
    let desired = if is_left {
        match row_in_col {
            0 => 205.0,
            1 => 176.0,
            _ => 145.0,
        }
    } else {
        match row_in_col {
            0 => -38.0,
            1 => 4.0,
            _ => 46.0,
        }
    };
    let mid = (a0 + a1) * 0.5;
    let span = (a1 - a0).abs();
    if span <= 42.0 {
        return mid;
    }
    // Check if `desired` (or `desired +/- 360`) falls comfortably inside `[a0 + 8, a1 - 8]`.
    let lo = a0 + 8.0;
    let hi = a1 - 8.0;
    for shift in [-360.0_f32, 0.0, 360.0] {
        let cand = desired + shift;
        if cand >= lo && cand <= hi {
            return cand;
        }
    }
    // Otherwise clamp toward whichever end of `[lo, hi]` is angularly closer to `desired`.
    let ang_dist = |a: f32, b: f32| (((a - b + 540.0).rem_euclid(360.0)) - 180.0).abs();
    if ang_dist(lo, desired) < ang_dist(hi, desired) {
        lo
    } else {
        hi
    }
}

/// Compute the Spirit Orb anchor coordinate (gracefully below-left of the center ring with clean breathing room).
pub(super) fn spirit_orb_center(geom: RingGeometry) -> Point<Pixels> {
    let cx = f32::from(geom.center.x);
    let cy = f32::from(geom.center.y);
    let rest = 319.0_f32.to_radians();
    let radius = geom.outer_r + 22.0;
    point(
        px(cx + radius * rest.cos()),
        px(cy + radius * rest.sin()),
    )
}

#[derive(Clone, Copy)]
pub(super) struct RingDrawSpec {
    pub a0: f32,
    pub a1: f32,
    pub color: u32,
    pub is_left: bool,
    pub row_in_col: usize,
}

/// Paints the full production MFT Spatial Ring scene:
/// - Warm pearl atmosphere
/// - Precision 60-tick chronograph ring
/// - Strictly proportional segmented donut (or serene unscanned ring track)
/// - Curved dashed Bezier connectors to each visible card
/// - Glowing Floating AI Spirit Orb with gentle pulse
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

#[derive(Clone, Copy)]
pub(super) struct AnalyzingRingOverlay {
    pub progress: f32,
    pub active_block: Option<usize>,
    pub block_absorbed_t: [Option<f32>; 6],
    pub phase: f32,
}

/// Hit-test a pointer position against the MFT proportional ring sectors so hovering
/// the ring highlights both that slice AND its matching directory card!
pub(super) fn hit_test_mft_ring(
    bounds: Bounds<Pixels>,
    pos: Point<Pixels>,
    slots: &[RingDrawSpec],
) -> Option<usize> {
    if slots.is_empty() {
        return None;
    }
    let geom = RingGeometry::for_bounds(bounds);
    let dx = f32::from(pos.x - geom.center.x);
    let dy = f32::from(pos.y - geom.center.y);
    let r = (dx * dx + dy * dy).sqrt();
    if r < geom.inner_r - 2.0 || r > geom.outer_r + 12.0 {
        return None;
    }
    let deg = dy.atan2(dx).to_degrees();
    let norm = RING_SEAM_DEG as f32
        + (deg - RING_SEAM_DEG as f32).rem_euclid(360.0);
    slots.iter().position(|s| norm >= s.a0 && norm <= s.a1)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_spatial_ring_scene(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    slots: &[RingDrawSpec],
    selected_slot: Option<usize>,
    hovered_slot: Option<usize>,
    analyzing: Option<AnalyzingRingOverlay>,
    card_margin_x: f32,
    card_w: f32,
    intro: f32,
    pulse: f32,
    busy: bool,
) {
    // The approved first frame is a flat warm ceramic surface. The richer
    // atmosphere remains available to splash/morph scenes, but not this page.
    window.paint_quad(fill(bounds, rgb(BG_PEARL)));

    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;
    let geom = RingGeometry::for_bounds(bounds);
    let c = geom.center;
    let outer_r = geom.outer_r;
    let inner_r = geom.inner_r;
    let mid_r = (outer_r + inner_r) * 0.5;
    let conn_alpha = intro.clamp(0.0, 1.0);
    let alpha = 1.0_f32;

    let left_edge_x = card_margin_x + card_w;
    let right_edge_x = w - card_margin_x - card_w;
    let row_ys = [h * 0.22, h * 0.48, h * 0.72];

    let card_anchor_for = |seg: &RingDrawSpec| -> Point<Pixels> {
        let y = row_ys[seg.row_in_col.min(2)];
        if seg.is_left {
            o + point(px(left_edge_x + 6.), px(y))
        } else {
            o + point(px(right_edge_x - 6.), px(y))
        }
    };
    let card_center_for = |seg: &RingDrawSpec| -> Point<Pixels> {
        let y = row_ys[seg.row_in_col.min(2)];
        if seg.is_left {
            o + point(px(card_margin_x + card_w * 0.5), px(y))
        } else {
            o + point(px(w - card_margin_x - card_w * 0.5), px(y))
        }
    };

    // The home view is intentionally quiet: radial leaders replace the old
    // side-card tethers. Keep the stream implementation for the AI dial, but
    // do not paint it on the spatial overview.
    if false && !slots.is_empty() && conn_alpha > 0.05 {
        let progress_tip_deg = analyzing.map(|an| -90.0 + an.progress.clamp(0., 1.) * 360.0);

        for (idx, seg) in slots.iter().enumerate() {
            let absorbed_t = analyzing.and_then(|an| an.block_absorbed_t[idx.min(5)]);
            let is_absorbed_done = absorbed_t.is_some_and(|t| t >= 0.99);
            let is_active_scan = analyzing.and_then(|an| an.active_block) == Some(idx);
            let is_hov = hovered_slot == Some(idx);
            let is_sel = selected_slot == Some(idx) || is_hov || is_active_scan;

            let card_anchor = card_anchor_for(seg);
            let attach_deg = if is_active_scan && let Some(tip_deg) = progress_tip_deg {
                tip_deg
            } else {
                connector_anchor_angle(seg.a0, seg.a1, seg.is_left, seg.row_in_col)
            };
            let ring_anchor = polar(c, outer_r + 2.0, attach_deg);

            let dx = f32::from(card_anchor.x - ring_anchor.x);
            let ctrl1 = ring_anchor + point(px(dx * 0.42), px(0.));
            let ctrl2 = card_anchor - point(px(dx * 0.34), px(0.));
            let (tc1, tc2, tend) = partial_cubic(ring_anchor, ctrl1, ctrl2, card_anchor, conn_alpha);

            if is_absorbed_done {
                // Whisper-quiet emerald/pearl completed tether once this block is absorbed!
                let mut done_dash = PathBuilder::stroke(px(1.1)).dash_array(&[px(3.0), px(5.5)]);
                done_dash.move_to(ring_anchor);
                done_dash.cubic_bezier_to(tend, tc1, tc2);
                paint_path(window, done_dash, rgb(0x229674).opacity(0.26));
                continue;
            }

            let warm = idx == 0 || is_sel;
            let stroke_col = if is_active_scan || is_hov {
                rgb(BRAND_ORANGE).opacity(0.95)
            } else if analyzing.is_some() {
                rgb(0x8e939e).opacity(0.28)
            } else if warm {
                rgb(BRAND_ORANGE).opacity(if is_sel { 0.82 } else { 0.50 })
            } else {
                rgb(0x8e939e).opacity(0.40)
            };

            let mut dash = PathBuilder::stroke(px(if is_active_scan || is_hov {
                2.3
            } else if is_sel {
                1.7
            } else {
                1.25
            }))
            .dash_array(&[px(4.0), px(4.0)]);
            dash.move_to(ring_anchor);
            dash.cubic_bezier_to(tend, tc1, tc2);
            paint_path(window, dash, stroke_col);

            if conn_alpha > 0.65 {
                let dot_a = ((conn_alpha - 0.65) / 0.35).clamp(0., 1.);
                disc(
                    window,
                    card_anchor,
                    if is_active_scan || is_hov {
                        5.0
                    } else if is_sel {
                        3.8
                    } else {
                        2.9
                    },
                    if warm || is_active_scan || is_hov {
                        rgb(BRAND_ORANGE).opacity(0.94 * dot_a)
                    } else {
                        rgb(0x8e939e).opacity(0.75 * dot_a)
                    },
                );
                disc(
                    window,
                    ring_anchor,
                    if is_active_scan || is_hov { 4.2 } else { 2.6 },
                    if warm || is_active_scan || is_hov {
                        rgb(BRAND_ORANGE).opacity(0.88 * dot_a)
                    } else {
                        rgb(0x8e939e).opacity(0.65 * dot_a)
                    },
                );
            }

            // Live hover traveling spark gliding smoothly along the hovered card's tether!
            if is_hov && analyzing.is_none() {
                let sp = eval_cubic(ring_anchor, ctrl1, ctrl2, card_anchor, pulse.fract());
                disc(window, sp, 6.2, rgb(BRAND_ORANGE_BRIGHT).opacity(0.28));
                disc(window, sp, 3.0, rgb(BRAND_ORANGE));
                disc(window, sp, 1.3, rgb(0xffffff));
            }

            // Active scanning block: energy chips stream from card straight INTO the growing progress arc tip!
            if is_active_scan && let Some(an) = analyzing {
                for k in 0..3 {
                    let phase = ((an.phase * 1.45 + k as f32 * 0.31) % 1.0).clamp(0., 1.);
                    let pos = eval_cubic(ring_anchor, ctrl1, ctrl2, card_anchor, 1.0 - phase);
                    let chip_a = (1.0 - (phase - 0.5).abs() * 1.65).clamp(0.20, 1.0);
                    let cw = 18.0 - k as f32 * 2.4;
                    let ch = 12.0 - k as f32 * 1.4;
                    let rect = Bounds::new(
                        pos - point(px(cw * 0.5), px(ch * 0.5)),
                        size(px(cw), px(ch)),
                    );
                    window.paint_quad(
                        fill(rect, rgb(0xffffff).opacity(0.96 * chip_a))
                            .corner_radii(px(4.))
                            .border_widths(px(1.6))
                            .border_color(rgb(BRAND_ORANGE_BRIGHT).opacity(0.95 * chip_a)),
                    );
                }
            }
        }
    }

    // 2. Soft diffused drop shadow behind the circular ring
    let shadow_bounds = Bounds::new(
        c - point(px(outer_r), px(outer_r - 8.)),
        size(px(outer_r * 2.), px(outer_r * 2.)),
    );
    window.paint_drop_shadows(
        shadow_bounds,
        Corners::all(px(outer_r)),
        &[
            BoxShadow::new(px(0.), px(14.), rgb(0x27272a).opacity(0.10 * alpha).into())
                .blur_radius(px(28.)),
        ],
    );

    // 3. The demo uses a clean ceramic ring without a chronograph tick halo.
    let rot_busy = if busy { pulse * 360.0 } else { 0.0 };

    // 4. Ring Core:
    //    - When `analyzing` is Some(an): transforms into a machined 360° Progress Ring!
    //      Every scanned block physically gets absorbed straight into the growing orange progress bar!
    //    - Otherwise: displays the proportional MFT segmented disk ring with vivid hover expansion!
    if false && let Some(an) = analyzing {
        // Recessed machined progress groove
        let mut groove = PathBuilder::fill();
        push_arc(&mut groove, c, outer_r, -90., 270., true);
        push_arc(&mut groove, c, inner_r, 270., -90., false);
        groove.close();
        paint_path(window, groove, rgb(0xefede7));

        // Subtle radial calibration ribs inside empty progress groove
        for k in 0..30 {
            let deg = k as f32 * 12.0;
            let mut rib = PathBuilder::stroke(px(0.9));
            rib.move_to(polar(c, inner_r + 6.0, deg));
            rib.line_to(polar(c, outer_r - 6.0, deg));
            paint_path(window, rib, rgb(RING_INK).opacity(0.055));
        }

        // Growing Brand-Orange Progress Arc (-90° -> -90° + progress * 360°)
        let prog = an.progress.clamp(0.0, 1.0);
        let tip_deg = -90.0 + prog * 360.0;
        let tip_pt = polar(c, mid_r, tip_deg);

        if prog > 0.004 {
            let mut fill_arc = PathBuilder::fill();
            push_arc(&mut fill_arc, c, outer_r + 2.5, -90.0, tip_deg, true);
            push_arc(&mut fill_arc, c, inner_r, tip_deg, -90.0, false);
            fill_arc.close();
            paint_path(window, fill_arc, rgb(BRAND_ORANGE));

            // Specular warm sheen ribbon along the growing progress arc
            if prog > 0.025 {
                let mut sheen = PathBuilder::stroke(px(4.5));
                push_arc(&mut sheen, c, outer_r - 3.5, -88.0, tip_deg - 2.0, true);
                paint_path(window, sheen, rgb(0xffa67a).opacity(0.55));
            }
        }

        // Glowing molten leading bead right at the progress bar tip
        let tip_outer = polar(c, outer_r + 2.5, tip_deg);
        disc(window, tip_pt, 14.0, rgb(BRAND_ORANGE_BRIGHT).opacity(0.24));
        disc(window, tip_pt, 7.2, rgb(BRAND_ORANGE_BRIGHT));
        disc(window, tip_pt, 3.2, rgb(0xffffff));
        disc(window, tip_outer, 3.5, rgb(RING_INK).opacity(0.85));

        // Subtle faint live scanner shimmer just ahead of the progress tip
        let shimmer_end = (tip_deg + 24.0).min(270.0);
        if shimmer_end > tip_deg + 2.0 {
            let mut ahead = PathBuilder::stroke(px(3.2));
            push_arc(&mut ahead, c, outer_r + 5.0, tip_deg, shimmer_end, true);
            paint_path(window, ahead, rgb(BRAND_ORANGE_BRIGHT).opacity(0.55));
        }

        // Physical Block-by-Block Absorption Ghosts flying into the growing progress bar tip!
        for (idx, seg) in slots.iter().enumerate() {
            let Some(raw_t) = an.block_absorbed_t[idx.min(5)] else {
                continue;
            };
            if raw_t <= 0.005 || raw_t >= 0.995 {
                continue;
            }
            let pull = (raw_t / 0.65).clamp(0., 1.);
            let pull_e = pull * pull * (3. - 2. * pull);
            let inv = 1.0 - pull_e;
            let src = card_center_for(seg);
            let arc_ctrl = point(
                px((f32::from(src.x) + f32::from(tip_pt.x)) * 0.5),
                px((f32::from(src.y) + f32::from(tip_pt.y)) * 0.5 - 38.0),
            );

            if raw_t < 0.72 {
                let ghost_pt = eval_cubic(src, arc_ctrl, tip_pt, tip_pt, pull_e);
                let gw = (card_w * (inv * inv * 0.68 + 0.06)).max(16.0);
                let gh = (94.0 * (inv * inv * 0.68 + 0.06)).max(12.0);
                let ga = (inv * 0.94).clamp(0., 0.94);

                // Luminous gravity stream pulling the finished block straight into the progress tip!
                let mut stream = PathBuilder::stroke(px(2.0 + 1.5 * pull_e));
                stream.move_to(ghost_pt);
                stream.cubic_bezier_to(tip_pt, arc_ctrl, tip_pt);
                paint_path(window, stream, rgb(BRAND_ORANGE_BRIGHT).opacity(0.68 * ga));

                let rect = Bounds::new(
                    ghost_pt - point(px(gw * 0.5), px(gh * 0.5)),
                    size(px(gw), px(gh)),
                );
                window.paint_quad(
                    fill(rect, rgb(0xffffff).opacity(0.95 * ga))
                        .corner_radii(px((14.0 * inv + 10.0 * pull_e).min(gh * 0.5)))
                        .border_widths(px(2.0))
                        .border_color(rgb(BRAND_ORANGE).opacity(ga)),
                );

                // 3 trailing golden energy beads feeding into the growing bar
                for b in 0..3 {
                    let bt = ((raw_t - b as f32 * 0.07) / 0.60).clamp(0., 1.);
                    if bt > 0.02 && bt < 0.98 {
                        let bp = eval_cubic(src, arc_ctrl, tip_pt, tip_pt, bt * bt * (3. - 2. * bt));
                        disc(window, bp, 6.5 * (1.0 - bt * 0.4), rgb(BRAND_ORANGE_BRIGHT).opacity(0.35));
                        disc(window, bp, 3.2, rgb(BRAND_ORANGE));
                    }
                }
            }

            // Impact absorption shockwave right at the growing progress bar tip as the block merges in!
            if raw_t > 0.42 {
                let st = ((raw_t - 0.42) / 0.58).clamp(0., 1.);
                let se = st * st * (3. - 2. * st);
                let sa = 1.0 - se;
                let mut shock = PathBuilder::stroke(px(3.0 * (1.0 - se * 0.5)));
                push_arc(&mut shock, tip_pt, 10.0 + se * 42.0, -90., 270., true);
                paint_path(window, shock, rgb(BRAND_ORANGE).opacity(0.85 * sa));

                let mut ring_pulse = PathBuilder::stroke(px(2.2));
                push_arc(&mut ring_pulse, c, outer_r + 6.0 + se * 24.0, -90., tip_deg, true);
                paint_path(window, ring_pulse, rgb(BRAND_ORANGE_BRIGHT).opacity(0.55 * sa));
            }
        }
    } else if slots.is_empty() {
        let mut track = PathBuilder::fill();
        push_arc(&mut track, c, outer_r, -90., 270., true);
        push_arc(&mut track, c, inner_r, 270., -90., false);
        track.close();
        paint_path(window, track, rgb(0xeeece6).opacity(alpha));

        let (sa0, sa1) = if busy {
            (-90.0 + rot_busy, -90.0 + rot_busy + 84.0)
        } else {
            (-90.0, -32.0)
        };
        let mut accent = PathBuilder::fill();
        push_arc(&mut accent, c, outer_r, sa0, sa1, true);
        push_arc(&mut accent, c, inner_r, sa1, sa0, false);
        accent.close();
        paint_path(
            window,
            accent,
            rgb(BRAND_ORANGE).opacity((if busy { 0.92 } else { 0.42 }) * alpha),
        );
    } else {
        for (idx, seg) in slots.iter().enumerate() {
            let is_scan_active = analyzing.and_then(|an| an.active_block) == Some(idx);
            let is_hov = hovered_slot == Some(idx) || is_scan_active;
            let is_sel = selected_slot == Some(idx);
            let span = (seg.a1 - seg.a0).abs();
            let gap = if slots.len() == 1 {
                0.0
            } else {
                0.75_f32.min(span * 0.18)
            };
            let r_out = outer_r
                + if is_hov {
                    7.5 * alpha
                } else if is_sel {
                    4.2 * alpha
                } else {
                    0.0
                };

            let mut path = PathBuilder::fill();
            push_arc(&mut path, c, r_out, seg.a0 + gap, seg.a1 - gap, true);
            push_arc(&mut path, c, inner_r, seg.a1 - gap, seg.a0 + gap, false);
            path.close();

            let col = if is_hov {
                rgb(seg.color).opacity(alpha)
            } else if is_sel && idx != 0 {
                rgb(0x23262e).opacity(alpha)
            } else {
                rgb(seg.color).opacity(alpha)
            };
            paint_path(window, path, col);

            if is_hov && span > 10.0 {
                let mut sheen = PathBuilder::stroke(px(4.2));
                push_arc(
                    &mut sheen,
                    c,
                    r_out - 5.2,
                    seg.a0 + 3.5,
                    seg.a1 - 3.5,
                    true,
                );
                paint_path(window, sheen, rgb(0xffffff).opacity(0.10 * alpha));
            }
        }
        if busy {
            let mut sweep = PathBuilder::stroke(px(3.0));
            push_arc(
                &mut sweep,
                c,
                outer_r + 3.5,
                -90.0 + rot_busy,
                -90.0 + rot_busy + 58.0,
                true,
            );
            paint_path(window, sweep, rgb(BRAND_ORANGE_BRIGHT).opacity(0.92));
        }
    }

    // 5. Crisp ceramic center dial face
    disc(window, c, inner_r + 1.5, rgb(0xffffff).opacity(0.96 * alpha));
    let inner_bounds = Bounds::new(
        c - point(px(inner_r), px(inner_r)),
        size(px(inner_r * 2.), px(inner_r * 2.)),
    );
    window.paint_quad(
        fill(inner_bounds, rgb(0xffffff).opacity(alpha))
            .corner_radii(px(inner_r))
            .border_widths(px(1.))
            .border_color(rgb(0xf0ece2).opacity(alpha)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn proportional_spans_sum_to_360_and_preserve_size_ordering() {
        let sizes = [168_400_u64, 82_600, 58_200, 39_400, 31_800, 7_600];
        let spans = compute_proportional_spans(&sizes);
        assert_eq!(spans.len(), 6);
        assert!((spans[0].0 - RING_SEAM_DEG as f32).abs() < 1e-3);
        assert!((spans[5].1 - (RING_SEAM_DEG as f32 + 360.0)).abs() < 1e-3);

        let lengths: Vec<f32> = spans.iter().map(|(a, b)| b - a).collect();
        let total_deg: f32 = lengths.iter().sum();
        assert!((total_deg - 360.0).abs() < 1e-2);

        // Strictly decreasing arc lengths for strictly decreasing sizes!
        for w in lengths.windows(2) {
            assert!(
                w[0] > w[1],
                "expected larger segment {} > smaller segment {}",
                w[0],
                w[1]
            );
        }

        // Exact mathematical proportion check on clean ratios
        let exact = compute_proportional_spans(&[500, 250, 250]);
        assert!(((exact[0].1 - exact[0].0) - 180.0).abs() < 0.05);
        assert!(((exact[1].1 - exact[1].0) - 90.0).abs() < 0.05);
        assert!(((exact[2].1 - exact[2].0) - 90.0).abs() < 0.05);
    }

    #[core::prelude::v1::test]
    fn tiny_remainder_remains_visible_while_preserving_360_total() {
        let spans = compute_proportional_spans(&[1_000_000_000, 100]);
        assert_eq!(spans.len(), 2);
        let small = spans[1].1 - spans[1].0;
        let large = spans[0].1 - spans[0].0;
        assert!(small >= 3.4, "tiny slice vanished: {small}");
        assert!((small + large - 360.0).abs() < 0.05);
    }

    #[core::prelude::v1::test]
    fn build_ring_slots_aggregates_past_five_without_double_counting() {
        let root = PathBuf::from(r"C:\");
        let mut page = Page::new(root.clone());
        let rows = (0..8)
            .map(|i| model::Entry {
                name: format!("Dir{i}"),
                path: root.join(format!("Dir{i}")),
                is_dir: true,
                size: (8 - i as u64) * 100,
                complete: true,
                modified: None,
                kind: Kind::Other,
                advice: Advice::Review,
            })
            .collect();
        page.apply(Update::Listed(rows));
        page.apply(Update::Done);

        let (slots, total) = build_ring_slots(&page);
        assert_eq!(slots.len(), 5);
        assert_eq!(total, 800 + 700 + 600 + 500 + 400 + 300 + 200 + 100);
        assert_eq!(slots[0].size, 800);
        assert_eq!(slots[4].size, 500 + 400 + 300 + 200 + 100);
        assert!(slots[4].index.is_none());
        let sum_slots: u64 = slots.iter().map(|s| s.size).sum();
        assert_eq!(sum_slots, total);
    }
}
