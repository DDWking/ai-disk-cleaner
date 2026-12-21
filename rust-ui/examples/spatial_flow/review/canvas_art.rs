//! Vector painting for the warm pearl-white luminous atmosphere, subtle brand-orange
//! bottom silk ribbons, Scene 1 MFT segmented ring + content-driven extraction streams,
//! minimalist folder icon, subtle stage horizon, and adopt-to-plan flight arcs.
//! Zero simulated mouse cursors (native Windows cursor only).
use super::state::MFT_DIRS;
use gpui_kit::*;
use std::f32::consts::TAU;

// Official shipped DashaoHuo Swiss light + brand orange palette (App.xaml & theme.rs)
pub const BG_PEARL: u32 = 0xfaf9f7;
pub const GOLD_BRIGHT: u32 = 0xff5000;
pub const GOLD_BRAND: u32 = 0xff4d00;
pub const GOLD_SOFT: u32 = 0xffc7ab;
pub const INK_DARK: u32 = 0x161615;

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

fn ellipse_glow(
    window: &mut Window,
    center: Point<Pixels>,
    rx: f32,
    ry: f32,
    color: Rgba,
) {
    let steps = 48usize;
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

/// Paints the warm pearl-white canvas with refined brand-orange bottom silk ribbons
/// and restrained central warmth (no distracting concentric circles).
pub fn paint_atmosphere(window: &mut Window, bounds: Bounds<Pixels>, ai_stage: bool) {
    paint_atmosphere_layers(window, bounds, ai_stage, 1.0, 1.0);
}

/// Shared atmosphere painter with independent base & glow/wave opacity so MorphBridge's
/// final frame is pixel-identical to ReviewDemo's frame 0.
pub fn paint_atmosphere_layers(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    ai_stage: bool,
    base_alpha: f32,
    wave_alpha: f32,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;

    if base_alpha > 0.005 {
        window.paint_quad(fill(bounds, rgb(BG_PEARL).opacity(base_alpha)));
    }

    if wave_alpha <= 0.005 {
        return;
    }

    // 1. Precision Swiss/Braun micro dot-matrix drafting field (whisper-quiet tactile depth)
    let pitch = 32.0_f32;
    let dot_col = rgb(INK_DARK).opacity(0.045 * wave_alpha);
    let mut y = 26.0;
    while y < h - 18.0 {
        let mut x = 28.0;
        while x < w - 18.0 {
            window.paint_quad(fill(
                Bounds::new(o + point(px(x), px(y)), size(px(1.5), px(1.5))),
                dot_col,
            ));
            x += pitch;
        }
        y += pitch;
    }

    // 2. Subtle architectural corner registration marks (Precision Instrument framing)
    let mark_col = rgb(INK_DARK).opacity(0.12 * wave_alpha);
    let pad = 16.0;
    let arm = 10.0;
    for (cx, cy, dx, dy) in [
        (pad, pad, 1.0, 1.0),
        (w - pad, pad, -1.0, 1.0),
        (pad, h - pad, 1.0, -1.0),
        (w - pad, h - pad, -1.0, -1.0),
    ] {
        let mut m = PathBuilder::stroke(px(1.2));
        m.move_to(o + point(px(cx + dx * arm), px(cy)));
        m.line_to(o + point(px(cx), px(cy)));
        m.line_to(o + point(px(cx), px(cy + dy * arm)));
        paint_path(window, m, mark_col);
    }

    // 3. Restrained warm coral-orange stage glow
    let glow_center = o + point(px(w * 0.50), px(h * if ai_stage { 0.38 } else { 0.40 }));
    ellipse_glow(
        window,
        glow_center,
        w * if ai_stage { 0.30 } else { 0.25 },
        h * if ai_stage { 0.24 } else { 0.22 },
        rgb(GOLD_SOFT).opacity(if ai_stage { 0.08 } else { 0.09 } * wave_alpha),
    );

    // Subtle bottom-left brand-orange silk corner ribbon
    let ribbon_scale = if ai_stage { 0.65 } else { 1.0 };
    let mut wave_l1 = PathBuilder::fill();
    wave_l1.move_to(o + point(px(0.), px(h * 0.78)));
    wave_l1.cubic_bezier_to(
        o + point(px(w * 0.36), px(h)),
        o + point(px(w * 0.10), px(h * 0.88)),
        o + point(px(w * 0.23), px(h * 0.97)),
    );
    wave_l1.line_to(o + point(px(0.), px(h)));
    wave_l1.close();
    paint_path(
        window,
        wave_l1,
        rgb(0xff8a57).opacity(0.11 * ribbon_scale * wave_alpha),
    );

    // Subtle bottom-right brand-orange silk corner ribbon
    let mut wave_r1 = PathBuilder::fill();
    wave_r1.move_to(o + point(px(w), px(h * 0.75)));
    wave_r1.cubic_bezier_to(
        o + point(px(w * 0.64), px(h)),
        o + point(px(w * 0.90), px(h * 0.87)),
        o + point(px(w * 0.76), px(h * 0.97)),
    );
    wave_r1.line_to(o + point(px(w), px(h)));
    wave_r1.close();
    paint_path(
        window,
        wave_r1,
        rgb(0xff8a57).opacity(0.12 * ribbon_scale * wave_alpha),
    );
}

/// Minimalist clean warm-gray folder icon for ordinary folders without app icons.
pub fn paint_folder_icon(window: &mut Window, bounds: Bounds<Pixels>, highlight: bool) {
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

#[derive(Clone, Copy)]
pub struct RingGeometry {
    pub center: Point<Pixels>,
    pub outer_r: f32,
    pub inner_r: f32,
}

impl RingGeometry {
    pub fn for_bounds(bounds: Bounds<Pixels>) -> Self {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        let outer_r = (h * 0.228).min(w * 0.145).clamp(112., 162.);
        let inner_r = outer_r * 0.685;
        let center = bounds.origin + point(px(w * 0.5), px(h * 0.375));
        Self {
            center,
            outer_r,
            inner_r,
        }
    }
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

fn smoothstep_art(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Shared MFT 6-segment disk ring painter used by BOTH MorphBridge and Scene 1
/// so the handoff frame is 100% pixel-identical (zero visual jump).
pub fn paint_mft_ring_core(
    window: &mut Window,
    center: Point<Pixels>,
    outer_r: f32,
    inner_r: f32,
    selected_dir: usize,
    rot_offset_deg: f32,
    alpha: f32,
) {
    if alpha <= 0.005 {
        return;
    }

    let seg_spans: [(f32, f32); 6] = [
        (-90.0, 132.0),  // 0: Users (brand orange)
        (132.0, 174.0), // 1: Program Files
        (174.0, 206.0), // 2: Games
        (206.0, 232.0), // 3: ProgramData
        (232.0, 254.0), // 4: Windows
        (254.0, 270.0), // 5: Others
    ];

    let shadow_bounds = Bounds::new(
        center - point(px(outer_r), px(outer_r - 8.)),
        size(px(outer_r * 2.), px(outer_r * 2.)),
    );
    window.paint_drop_shadows(
        shadow_bounds,
        Corners::all(px(outer_r)),
        &[
            BoxShadow::new(px(0.), px(14.), rgb(0x27272a).opacity(0.11 * alpha).into())
                .blur_radius(px(28.)),
            BoxShadow::new(px(8.), px(6.), rgb(GOLD_BRAND).opacity(0.16 * alpha).into())
                .blur_radius(px(28.)),
        ],
    );

    // Precision 60-tick Swiss mechanical dial ring around the MFT disk gauge
    for tick in 0..60 {
        let deg = -90.0 + tick as f32 * 6.0 + rot_offset_deg;
        let is_major = tick % 5 == 0;
        let r0 = outer_r + 7.5;
        let r1 = outer_r + if is_major { 14.5 } else { 11.0 };
        let mut line = PathBuilder::stroke(px(if is_major { 1.4 } else { 0.9 }));
        line.move_to(polar(center, r0, deg));
        line.line_to(polar(center, r1, deg));
        let col = if tick == 0 {
            rgb(GOLD_BRAND).opacity(0.85 * alpha)
        } else if is_major {
            rgb(INK_DARK).opacity(0.24 * alpha)
        } else {
            rgb(INK_DARK).opacity(0.10 * alpha)
        };
        paint_path(window, line, col);
    }

    for (idx, &(a0, a1)) in seg_spans.iter().enumerate() {
        let is_sel = idx == selected_dir;
        let r_out = outer_r + if is_sel { 3.5 * alpha } else { 0. };
        let gap = 0.75;

        let mut seg = PathBuilder::fill();
        push_arc(
            &mut seg,
            center,
            r_out,
            a0 + gap + rot_offset_deg,
            a1 - gap + rot_offset_deg,
            true,
        );
        push_arc(
            &mut seg,
            center,
            inner_r,
            a1 - gap + rot_offset_deg,
            a0 + gap + rot_offset_deg,
            false,
        );
        seg.close();

        let base_col = if is_sel && idx != 0 {
            rgb(0x272a30).opacity(alpha)
        } else {
            rgb(MFT_DIRS[idx].ring_color).opacity(alpha)
        };
        paint_path(window, seg, base_col);

        if idx == 0 {
            let mut sheen = PathBuilder::stroke(px(4.5));
            push_arc(
                &mut sheen,
                center,
                r_out - 5.5,
                a0 + 4. + rot_offset_deg,
                a1 - 4. + rot_offset_deg,
                true,
            );
            paint_path(window, sheen, rgb(0xff9c70).opacity(0.42 * alpha));
        }
    }

    disc(
        window,
        center,
        inner_r + 1.5,
        rgb(0xffffff).opacity(0.96 * alpha),
    );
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

/// Paints Scene 1's segmented MFT Disk Ring, curved dashed connectors, and content-driven
/// file extraction packets flowing from highlighted directories into the ring (zero fake cursor).
pub fn paint_mft_ring_scene(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    selected_dir: usize,
    analyzing_scan: Option<f32>,
    exit_t: f32,
    connector_draw: f32,
    intro: f32,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;
    let geom = RingGeometry::for_bounds(bounds);

    let card_margin_x = (w * 0.042).clamp(28., 64.);
    let card_w = (w * 0.255).clamp(260., 360.);
    let left_edge_x = card_margin_x + card_w;
    let right_edge_x = w - card_margin_x - card_w;

    let left_ys = [h * 0.215, h * 0.455, h * 0.655];
    let right_ys = [h * 0.215, h * 0.440, h * 0.650];

    let connector_angles: [f32; 6] = [214.0, 176.0, 142.0, -42.0, 4.0, 48.0];
    let inspect_order: [usize; 6] = [0, 3, 4, 1, 2, 5];
    let inspect_slot = analyzing_scan.and_then(|p| {
        if p < 0.999 {
            Some(((p * 6.0).floor() as usize).min(5))
        } else {
            None
        }
    });
    let active_inspect_dir = inspect_slot.map(|s| inspect_order[s]);

    let exit_fast = smoothstep_art((exit_t / 0.42).clamp(0., 1.));
    let effective_conn = (connector_draw * (1. - exit_fast)).clamp(0., 1.);
    let is_scanning = analyzing_scan.is_some();

    let card_anchor_for = |idx: usize| -> Point<Pixels> {
        if MFT_DIRS[idx].is_left {
            o + point(px(left_edge_x + 4.), px(left_ys[idx]))
        } else {
            o + point(px(right_edge_x - 4.), px(right_ys[idx - 3]))
        }
    };

    if effective_conn > 0.01 {
        for idx in 0..6 {
            let row_delay = if exit_t > 0.01 {
                0.0
            } else {
                (idx % 3) as f32 * 0.14
            };
            let seg_t = ((effective_conn - row_delay)
                / (1.0 - if exit_t > 0.01 { 0.0 } else { 0.28 }))
            .clamp(0., 1.);
            if seg_t <= 0.01 {
                continue;
            }
            let is_inspected = active_inspect_dir == Some(idx);
            let is_sel = idx == selected_dir || is_inspected;
            let is_warm = idx == 0 || idx == 3 || idx == 5 || is_sel || is_scanning;

            let card_anchor = card_anchor_for(idx);
            let ring_anchor = polar(geom.center, geom.outer_r + 1.5, connector_angles[idx]);

            let dx = f32::from(card_anchor.x - ring_anchor.x);
            let ctrl1 =
                ring_anchor + point(px(dx * 0.32), px(if idx % 3 == 2 { 10. } else { -4. }));
            let ctrl2 =
                card_anchor - point(px(dx * 0.45), px(if idx % 3 == 0 { -8. } else { 4. }));
            let (t_c1, t_c2, t_end) =
                partial_cubic(ring_anchor, ctrl1, ctrl2, card_anchor, seg_t);

            let line_color = if is_inspected {
                rgb(GOLD_BRAND).opacity(0.95 * (1. - exit_fast))
            } else if is_sel || is_scanning {
                rgb(GOLD_BRAND).opacity(0.68 * (1. - exit_fast))
            } else if is_warm {
                rgb(GOLD_BRAND).opacity(0.54)
            } else {
                rgb(0x6b7280).opacity(0.46)
            };

            let mut dash = PathBuilder::stroke(px(if is_inspected {
                2.5
            } else if is_sel {
                1.8
            } else {
                1.3
            }))
            .dash_array(&[px(4.2), px(4.0)]);
            dash.move_to(ring_anchor);
            dash.cubic_bezier_to(t_end, t_c1, t_c2);
            paint_path(window, dash, line_color);

            let dot_color = if is_sel || is_scanning || idx == 0 || idx == 3 {
                rgb(GOLD_BRAND)
            } else {
                rgb(0x9ca3af)
            };
            disc(
                window,
                ring_anchor,
                if is_inspected { 4.8 } else if is_sel { 3.6 } else { 2.6 },
                dot_color.opacity(1. - exit_fast),
            );
            if seg_t > 0.85 {
                let tip_alpha = ((seg_t - 0.85) / 0.15).clamp(0., 1.) * (1. - exit_fast);
                disc(
                    window,
                    card_anchor,
                    if is_inspected { 5.4 } else if is_sel { 4.2 } else { 3.2 },
                    dot_color.opacity(tip_alpha),
                );
            }

            // Content-driven extraction: mini file-card chips stream inward from highlighted directory -> ring!
            if is_inspected && exit_t <= 0.01 {
                if let Some(p) = analyzing_scan {
                    let local = (p * 6.0).fract();
                    for k in 0..3 {
                        let phase = ((local + k as f32 * 0.24) % 1.0).clamp(0., 1.);
                        let pos =
                            eval_cubic(ring_anchor, ctrl1, ctrl2, card_anchor, 1.0 - phase);
                        let chip_alpha =
                            (1.0 - (phase - 0.5).abs() * 1.7).clamp(0.15, 1.0);
                        let cw = 18. - k as f32 * 2.5;
                        let ch = 12. - k as f32 * 1.5;
                        let rect = Bounds::new(
                            pos - point(px(cw * 0.5), px(ch * 0.5)),
                            size(px(cw), px(ch)),
                        );
                        window.paint_quad(
                            fill(rect, rgb(0xffffff).opacity(0.96 * chip_alpha))
                                .corner_radii(px(4.))
                                .border_widths(px(1.4))
                                .border_color(rgb(GOLD_BRIGHT).opacity(0.95 * chip_alpha)),
                        );
                    }
                }
            }
        }
    }

    // Subtle calibration ring once right after splash handoff
    if intro > 0.01 && intro < 0.65 && exit_t <= 0.01 {
        let cal_t = (intro / 0.65).clamp(0., 1.);
        let cal_r = geom.outer_r + 6. + cal_t * 24.;
        let cal_alpha = (1. - cal_t) * (1. - cal_t) * 0.38;
        let mut cal = PathBuilder::stroke(px(1.5)).dash_array(&[px(10.), px(6.)]);
        push_arc(&mut cal, geom.center, cal_r, -90., 270., true);
        paint_path(window, cal, rgb(GOLD_BRAND).opacity(cal_alpha));
    }

    // MFT Ring smoothly glides left & EXPANDS while rotating into the AI Mechanical Batch Dial!
    if exit_t <= 0.005 {
        paint_mft_ring_core(
            window,
            geom.center,
            geom.outer_r,
            geom.inner_r,
            active_inspect_dir.unwrap_or(selected_dir),
            0.0,
            1.0,
        );
    } else {
        let ai_geom = AiDialGeometry::for_bounds(bounds);
        let morph = smoothstep_art((exit_t / 0.72).clamp(0., 1.));
        let ring_alpha =
            (1.0 - smoothstep_art(((exit_t - 0.50) / 0.28).clamp(0., 1.))).clamp(0., 1.);
        if ring_alpha > 0.005 {
            let morphed_center = mix_pt(geom.center, ai_geom.center, morph);
            let morphed_out = geom.outer_r + (ai_geom.outer_r - geom.outer_r) * morph;
            let morphed_in = geom.inner_r + (ai_geom.inner_r - geom.inner_r) * morph;
            paint_mft_ring_core(
                window,
                morphed_center,
                morphed_out,
                morphed_in,
                active_inspect_dir.unwrap_or(selected_dir),
                morph * 42.0,
                ring_alpha,
            );
        }
    }

    // Animated verification sweep arc around ring during Phase 1 extraction
    if let Some(p) = analyzing_scan {
        let sweep_alpha = (1. - smoothstep_art((exit_t / 0.26).clamp(0., 1.))).clamp(0., 1.);
        if sweep_alpha > 0.01 {
            let sweep_end = -90. + p * 360.;
            let r = geom.outer_r + 10.;
            let mut sweep = PathBuilder::stroke(px(6.0));
            push_arc(&mut sweep, geom.center, r, -90., sweep_end, true);
            paint_path(window, sweep, rgb(GOLD_BRIGHT).opacity(0.92 * sweep_alpha));

            let head = polar(geom.center, r, sweep_end);
            disc(window, head, 8.0, rgb(GOLD_BRIGHT).opacity(0.32 * sweep_alpha));
            disc(window, head, 4.0, rgb(INK_DARK).opacity(sweep_alpha));
        }
    }
}

/// Shared geometry for the Living Mechanical Batch Dial Ring (Scene 2)
/// so both vector canvas painting and pointer click hit-testing match to the exact pixel.
#[derive(Clone, Copy)]
pub struct AiDialGeometry {
    pub center: Point<Pixels>,
    pub outer_r: f32,
    pub inner_r: f32,
    pub protrude_extra: f32,
    pub card_left: f32,
    pub card_w: f32,
    pub card_anchor_y: f32,
}

impl AiDialGeometry {
    pub fn for_bounds(bounds: Bounds<Pixels>) -> Self {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        let outer_r = (h * 0.295).min(w * 0.160).clamp(148., 208.);
        let inner_r = outer_r * 0.615;
        let protrude_extra = (outer_r * 0.105).clamp(15., 22.);
        let card_w = (w * 0.345).clamp(400., 496.);
        let right_margin = (w * 0.055).clamp(32., 76.);
        let card_left = w - right_margin - card_w;
        // Center the ring gracefully in the left stage area
        let left_stage_w = card_left - 24.;
        let cx = (left_stage_w * 0.52).clamp(outer_r + 56., w * 0.34);
        let cy = (h * 0.455).clamp(outer_r + 44., h - outer_r - 86.);
        let card_anchor_y = (cy - 10.).clamp(180., h - 220.);
        Self {
            center: bounds.origin + point(px(cx), px(cy)),
            outer_r,
            inner_r,
            protrude_extra,
            card_left,
            card_w,
            card_anchor_y,
        }
    }
}

/// Compute proportional clockwise sector spans `(start_deg, end_deg)` starting at `-90°` (12 o'clock)
/// so every file fills a sculptural, clickable slice of the 360° mechanical dial.
pub fn compute_dial_sectors(sizes_mb: &[u32]) -> Vec<(f32, f32)> {
    let n = sizes_mb.len();
    if n == 0 {
        return Vec::new();
    }
    let min_deg = (36.0_f32).min(300.0 / n as f32);
    let extra_pool = (360.0 - min_deg * n as f32).max(0.0);
    let total_mb: f32 = sizes_mb.iter().map(|&m| m.max(1) as f32).sum::<f32>().max(1.0);

    let mut out = Vec::with_capacity(n);
    let mut cursor = -90.0_f32;
    for (i, &mb) in sizes_mb.iter().enumerate() {
        let span = if i + 1 == n {
            (270.0 - cursor).max(min_deg)
        } else {
            min_deg + extra_pool * (mb.max(1) as f32 / total_mb)
        };
        out.push((cursor, cursor + span));
        cursor += span;
    }
    out
}

#[derive(Clone, Copy)]
pub struct DialSectorDraw {
    pub a0: f32,
    pub a1: f32,
    pub resolved: bool,
    pub focused: bool,
    pub protected: bool,
    pub shade_idx: usize,
}

#[derive(Clone, Copy)]
pub struct DepartingSector {
    pub a0: f32,
    pub a1: f32,
    pub t: f32,       // 0.0 -> 1.0
    pub cleaned: bool, // true = orange glow clean, false = calm emerald keep
}

fn ease_out_back_soft(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let c1 = 1.35;
    let c3 = c1 + 1.0;
    let u = t - 1.0;
    1.0 + c3 * u * u * u + c1 * u * u
}

/// Paints the Living Mechanical Batch Dial Ring:
/// - Full 360° 60-tick Swiss chronograph precision dial
/// - Empty consumed sectors reveal clean faint dashed arc tracks + midpoint dot
/// - Unfocused remaining sectors in matte Swiss charcoal/gray scale
/// - Focused sector pops outward (+20px) in vivid Brand Orange (#FF4D00) echoing the Logo blade!
/// - Curved orange dashed connector from protruding blade to Right Decision Card
/// - Departing consumed slice animation + topbar Plan Vault flight chips!
#[allow(clippy::too_many_arguments)]
pub fn paint_ai_dial_stage(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    sectors: &[DialSectorDraw],
    blade_pop_t: f32,
    recharge_t: f32,
    ring_alpha: f32,
    connector_draw: f32,
    departing: Option<DepartingSector>,
    adopt_flight_t: Option<f32>,
    adopt_card_count: usize,
) {
    let w = f32::from(bounds.size.width);
    let o = bounds.origin;
    let geom = AiDialGeometry::for_bounds(bounds);
    let ra = ring_alpha.clamp(0., 1.);
    if ra <= 0.005 {
        return;
    }

    let c = geom.center;
    let out_r = geom.outer_r;
    let in_r = geom.inner_r;
    let sweep_limit = -90.0 + 360.0 * smoothstep_art(recharge_t.clamp(0., 1.));

    // 1. Full 60-tick Swiss precision chronograph markings around the entire 360° dial
    //    (Remains crisp even where sectors have been consumed so empty space looks intentional & tactile!)
    for tick in 0..60 {
        let deg = -90.0 + tick as f32 * 6.0;
        let is_major = tick % 5 == 0;
        let r0 = out_r + 12.0;
        let r1 = out_r + if is_major { 21.0 } else { 16.5 };
        let mut line = PathBuilder::stroke(px(if is_major { 1.4 } else { 0.9 }));
        line.move_to(polar(c, r0, deg));
        line.line_to(polar(c, r1, deg));
        let col = if is_major {
            rgb(INK_DARK).opacity(0.24 * ra)
        } else {
            rgb(INK_DARK).opacity(0.11 * ra)
        };
        paint_path(window, line, col);
    }

    // 2. Subtle empty-ring baseline track & consumed-sector processed dots
    let mid_r = (in_r + out_r) * 0.5;
    let mut base_track = PathBuilder::stroke(px(1.2)).dash_array(&[px(3.5), px(5.5)]);
    push_arc(&mut base_track, c, out_r + 2.0, -90., 270., true);
    paint_path(window, base_track, rgb(INK_DARK).opacity(0.09 * ra));

    // Soft diffused shadow beneath solid sectors
    let any_solid = sectors.iter().any(|s| !s.resolved);
    if any_solid {
        let shadow_bounds = Bounds::new(
            c - point(px(out_r), px(out_r - 10.)),
            size(px(out_r * 2.), px(out_r * 2.)),
        );
        window.paint_drop_shadows(
            shadow_bounds,
            Corners::all(px(out_r)),
            &[BoxShadow::new(px(0.), px(16.), rgb(0x161615).opacity(0.09 * ra).into())
                .blur_radius(px(30.))],
        );
    }

    // Swiss matte grayscale palette for unfocused remaining sectors (matches approved concept art!)
    let gray_palette: [u32; 5] = [0x3b3e44, 0x6f7278, 0x93959b, 0xc3c4c8, 0xd7d6d1];
    let gap = 1.15_f32;
    let mut active_blade_mid: Option<(f32, f32)> = None;

    // 3. Paint unfocused remaining sectors first, and mark processed dot on consumed sectors
    for sec in sectors {
        if sec.resolved {
            // Consumed! Leave subtle processed dot along the outer chronograph rail (just like Image 2)
            let mid_deg = (sec.a0 + sec.a1) * 0.5;
            let dot_pt = polar(c, out_r + 16.0, mid_deg);
            disc(window, dot_pt, 3.0, rgb(INK_DARK).opacity(0.26 * ra));
            continue;
        }
        if sec.focused {
            continue; // Paint protruding orange blade on top!
        }
        let clipped_end = sec.a1.min(sweep_limit);
        if clipped_end <= sec.a0 + gap * 2.0 {
            continue;
        }

        let mut seg = PathBuilder::fill();
        push_arc(&mut seg, c, out_r, sec.a0 + gap, clipped_end - gap, true);
        push_arc(&mut seg, c, in_r, clipped_end - gap, sec.a0 + gap, false);
        seg.close();

        let col = if sec.protected {
            0xbfd6cc
        } else {
            gray_palette[sec.shade_idx % gray_palette.len()]
        };
        paint_path(window, seg, rgb(col).opacity(ra));

        // Subtle inner edge rim for physical sculptural depth
        let mut rim = PathBuilder::stroke(px(1.2));
        push_arc(&mut rim, c, out_r - 1.0, sec.a0 + gap, clipped_end - gap, true);
        paint_path(window, rim, rgb(0xffffff).opacity(0.18 * ra));
    }

    // 4. Departing consumed sector flying radially outward & dissolving smoothly!
    if let Some(dep) = departing {
        let dt = dep.t.clamp(0., 1.);
        let ease_d = smoothstep_art(dt);
        let alpha = (1.0 - ease_d) * ra;
        if alpha > 0.01 {
            let mid_deg = (dep.a0 + dep.a1) * 0.5;
            let radial_push = 18.0 + ease_d * 34.0;
            let offset = polar(Point::default(), radial_push, mid_deg);
            let shifted_c = c + offset;
            let mut seg = PathBuilder::fill();
            push_arc(&mut seg, shifted_c, out_r + geom.protrude_extra, dep.a0 + gap, dep.a1 - gap, true);
            push_arc(&mut seg, shifted_c, in_r + 6.0 * ease_d, dep.a1 - gap, dep.a0 + gap, false);
            seg.close();
            let col = if dep.cleaned { GOLD_BRAND } else { 0x229674 };
            paint_path(window, seg, rgb(col).opacity(alpha));
        }
    }

    // 5. Focused Protruding Brand-Orange Logo Blade (pops outward +20px with dimensional bevel + glow!)
    if let Some(sec) = sectors.iter().find(|s| s.focused && !s.resolved) {
        let clipped_end = sec.a1.min(sweep_limit);
        if clipped_end > sec.a0 + gap * 2.0 {
            let pop = ease_out_back_soft(blade_pop_t.clamp(0., 1.)).max(0.);
            let blade_out = out_r + geom.protrude_extra * pop;
            let mid_deg = (sec.a0 + clipped_end) * 0.5;
            active_blade_mid = Some((mid_deg, blade_out));

            let primary_col = if sec.protected { 0x229674 } else { GOLD_BRAND };
            let highlight_col = if sec.protected { 0x6dd5b4 } else { 0xff9a66 };
            let edge_col = if sec.protected { 0x167357 } else { 0xc93b00 };

            // Soft multi-layered feathering orange glow behind protruding blade (zero hard circle edge!)
            let glow_pt = polar(c, (blade_out + in_r) * 0.50, mid_deg);
            let base_g = blade_out - in_r;
            for (scale_g, a_g) in [(1.25, 0.025), (1.02, 0.035), (0.80, 0.045), (0.58, 0.055)] {
                ellipse_glow(
                    window,
                    glow_pt,
                    base_g * scale_g,
                    base_g * scale_g,
                    rgb(primary_col).opacity(a_g * ra * pop.min(1.0)),
                );
            }

            // Main sculpted protruding sector
            let mut seg = PathBuilder::fill();
            push_arc(&mut seg, c, blade_out, sec.a0 + gap, clipped_end - gap, true);
            push_arc(&mut seg, c, in_r, clipped_end - gap, sec.a0 + gap, false);
            seg.close();
            paint_path(window, seg, rgb(primary_col).opacity(ra));

            // Tactile specular inner rim (gives it physical industrial-plastic / anodized depth!)
            let mut sheen = PathBuilder::stroke(px(4.5));
            push_arc(
                &mut sheen,
                c,
                blade_out - 4.5,
                sec.a0 + gap + 1.8,
                clipped_end - gap - 1.8,
                true,
            );
            paint_path(window, sheen, rgb(highlight_col).opacity(0.55 * ra));

            // Crisp darker outer lip bevel
            let mut lip = PathBuilder::stroke(px(1.8));
            push_arc(&mut lip, c, blade_out - 0.8, sec.a0 + gap, clipped_end - gap, true);
            paint_path(window, lip, rgb(edge_col).opacity(0.65 * ra));
        }
    }

    // 6. Sculpted Pure-White Center Dial Face (with soft floating elevation shadow)
    let center_bounds = Bounds::new(
        c - point(px(in_r), px(in_r)),
        size(px(in_r * 2.), px(in_r * 2.)),
    );
    window.paint_drop_shadows(
        center_bounds,
        Corners::all(px(in_r)),
        &[BoxShadow::new(px(0.), px(10.), rgb(0x161615).opacity(0.085 * ra).into())
            .blur_radius(px(22.))],
    );
    window.paint_quad(
        fill(center_bounds, rgb(0xffffff).opacity(ra))
            .corner_radii(px(in_r))
            .border_widths(px(1.))
            .border_color(rgb(0xefede7).opacity(ra)),
    );

    // 7. Curved Orange Dashed Connector from Protruding Blade -> Right Decision Card!
    let conn_t = smoothstep_art(connector_draw.clamp(0., 1.));
    if let Some((mid_deg, blade_out)) = active_blade_mid
        && conn_t > 0.01
    {
        let start = polar(c, blade_out + 5.0, mid_deg);
        let end = o + point(px(geom.card_left - 8.0), px(geom.card_anchor_y));
        let start_x = f32::from(start.x);
        let start_y = f32::from(start.y);
        let cx_f = f32::from(c.x);
        let cy_f = f32::from(c.y);

        // Route gracefully OUTSIDE the ring (never slicing across the white center readout!)
        let normal_out = polar(Point::default(), 32.0, mid_deg);
        let (c1, c2) = if start_x >= cx_f - 10.0 {
            // Blade is on the right half: clean direct gentle curve to card
            let dx = f32::from(end.x) - start_x;
            (
                start + point(px(dx * 0.42), px(-14.)),
                end - point(px(dx * 0.36), px(4.)),
            )
        } else if start_y >= cy_f {
            // Blade is on the lower-left: leave radially outward, then sweep smoothly under ring up to card!
            (
                start + normal_out + point(px(82.), px(42.)),
                point(px(cx_f + out_r + 36.), px(f32::from(end.y) + 56.)),
            )
        } else {
            // Blade is on the upper-left: leave radially outward, then sweep smoothly over ring down to card!
            (
                start + normal_out + point(px(82.), px(-42.)),
                point(px(cx_f + out_r + 36.), px(f32::from(end.y) - 48.)),
            )
        };

        let (tc1, tc2, tend) = partial_cubic(start, c1, c2, end, conn_t);
        let is_prot = sectors.iter().any(|s| s.focused && s.protected);
        let line_col = if is_prot { 0x229674 } else { GOLD_BRAND };

        let mut dash = PathBuilder::stroke(px(1.8)).dash_array(&[px(4.5), px(4.5)]);
        dash.move_to(start);
        dash.cubic_bezier_to(tend, tc1, tc2);
        paint_path(window, dash, rgb(line_col).opacity(0.88 * ra));

        disc(window, start, 3.8, rgb(line_col).opacity(ra));
        if conn_t > 0.86 {
            let dot_a = ((conn_t - 0.86) / 0.14).clamp(0., 1.) * ra;
            disc(window, end, 4.4, rgb(line_col).opacity(dot_a));
        }
    }

    // 8. Adopt-to-plan flight chips racing cleanly into the topbar `待清理计划` pill!
    if let Some(raw_t) = adopt_flight_t {
        let count = adopt_card_count.clamp(1, 4);
        let target = o + point(px((w * 0.415).clamp(450., 610.)), px(2.));

        for i in 0..count {
            let delay = i as f32 * 0.05;
            let t = ((raw_t - delay) / (1.0 - delay).max(0.2)).clamp(0., 1.);
            if t <= 0.005 || t >= 0.995 {
                continue;
            }
            let ease_t = smoothstep_art(t);
            let start = active_blade_mid
                .map(|(deg, r)| polar(c, r, deg))
                .unwrap_or(c + point(px(mid_r), px(0.)));
            let spread = (i as f32 - (count as f32 - 1.) * 0.5) * 42.;
            let c1 = start + point(px(spread + 40.), px(-90.));
            let c2 = target + point(px(spread * 0.4), px(68.));
            let pos = eval_cubic(start, c1, c2, target, ease_t);

            let trail_alpha = (1.0 - ease_t) * 0.42;
            let mut trail = PathBuilder::stroke(px(1.6)).dash_array(&[px(4.), px(4.)]);
            trail.move_to(start);
            let (tc1, tc2, tend) = partial_cubic(start, c1, c2, target, ease_t);
            trail.cubic_bezier_to(tend, tc1, tc2);
            paint_path(window, trail, rgb(GOLD_BRAND).opacity(trail_alpha));

            let scale = 1.0 - 0.56 * ease_t;
            let cw = 52. * scale;
            let ch = 32. * scale;
            let alpha = if ease_t > 0.84 {
                (1.0 - (ease_t - 0.84) / 0.16).clamp(0., 1.)
            } else {
                0.96
            };
            let rect = Bounds::new(
                pos - point(px(cw * 0.5), px(ch * 0.5)),
                size(px(cw), px(ch)),
            );
            window.paint_quad(
                fill(rect, rgb(INK_DARK).opacity(0.95 * alpha))
                    .corner_radii(px(6. * scale))
                    .border_widths(px(1.5))
                    .border_color(rgb(GOLD_BRIGHT).opacity(alpha)),
            );
            window.paint_quad(
                fill(
                    Bounds::new(
                        rect.origin + point(px(5. * scale), px(6. * scale)),
                        size(px(cw - 10. * scale), px(4.5 * scale)),
                    ),
                    rgb(GOLD_BRAND).opacity(alpha),
                )
                .corner_radii(px(2. * scale)),
            );
        }

        if raw_t > 0.55 {
            let ripple = ((raw_t - 0.55) / 0.45).clamp(0., 1.);
            let r_alpha = (1.0 - ripple) * 0.52;
            let mut ring = PathBuilder::stroke(px(2.0));
            push_arc(
                &mut ring,
                target + point(px(0.), px(6.)),
                10. + ripple * 28.,
                0.,
                360.,
                true,
            );
            paint_path(window, ring, rgb(GOLD_BRAND).opacity(r_alpha));
        }
    }
}
