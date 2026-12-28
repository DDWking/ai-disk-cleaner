//! Vector painting for the warm pearl-white luminous atmosphere, subtle brand-orange
//! bottom silk ribbons, Scene 1 MFT segmented ring + content-driven extraction streams,
//! minimalist folder icon, subtle stage horizon, and adopt-to-plan flight arcs.
//! Zero simulated mouse cursors (native Windows cursor only).
use super::agent::AiMood;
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

/// Paints the warm pearl-white (or Obsidian Titanium Lava dark) canvas with refined
/// brand-orange silk ribbons and Swiss precision drafting grid.
#[allow(dead_code)]
pub fn paint_atmosphere(window: &mut Window, bounds: Bounds<Pixels>, ai_stage: bool) {
    paint_atmosphere_layers(window, bounds, ai_stage, 1.0, 1.0);
}

/// Themed atmosphere supporting instant toggle between Ceramic Pearl & Obsidian Titanium Lava!
pub fn paint_atmosphere_themed(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    ai_stage: bool,
    dark_mode: bool,
) {
    if !dark_mode {
        paint_atmosphere_layers(window, bounds, ai_stage, 1.0, 1.0);
        return;
    }
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;

    // Deep machined Obsidian Titanium chassis
    window.paint_quad(fill(bounds, rgb(0x101114)));

    // Precision titanium micro dot-matrix drafting field
    let pitch = 32.0_f32;
    let dot_col = rgb(0xffffff).opacity(0.055);
    let mut y = 26.0;
    while y < h - 18.0 {
        let mut x = 28.0;
        while x < w - 18.0 {
            window.paint_quad(fill(
                Bounds::new(o + point(px(x), px(y)), size(px(1.4), px(1.4))),
                dot_col,
            ));
            x += pitch;
        }
        y += pitch;
    }

    // Precision titanium corner registration marks
    let mark_col = rgb(0xffffff).opacity(0.16);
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

    // Restrained molten-lava brand orange under-glow behind the dial stage
    let glow_center = o + point(px(w * if ai_stage { 0.34 } else { 0.50 }), px(h * 0.45));
    ellipse_glow(
        window,
        glow_center,
        w * 0.28,
        h * 0.26,
        rgb(GOLD_BRAND).opacity(0.065),
    );

    // Subtle dark-titanium molten corner silk ribbons
    let mut wave_l1 = PathBuilder::fill();
    wave_l1.move_to(o + point(px(0.), px(h * 0.78)));
    wave_l1.cubic_bezier_to(
        o + point(px(w * 0.36), px(h)),
        o + point(px(w * 0.10), px(h * 0.88)),
        o + point(px(w * 0.23), px(h * 0.97)),
    );
    wave_l1.line_to(o + point(px(0.), px(h)));
    wave_l1.close();
    paint_path(window, wave_l1, rgb(GOLD_BRAND).opacity(0.09));

    let mut wave_r1 = PathBuilder::fill();
    wave_r1.move_to(o + point(px(w), px(h * 0.75)));
    wave_r1.cubic_bezier_to(
        o + point(px(w * 0.64), px(h)),
        o + point(px(w * 0.90), px(h * 0.87)),
        o + point(px(w * 0.76), px(h * 0.97)),
    );
    wave_r1.line_to(o + point(px(w), px(h)));
    wave_r1.close();
    paint_path(window, wave_r1, rgb(GOLD_BRAND).opacity(0.10));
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
}

impl AiDialGeometry {
    pub fn for_bounds(bounds: Bounds<Pixels>) -> Self {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        // Plan C (v16): Compact sculptural 32% Precision Radar Dial on the left +
        // wide 64% Living Fluid Card Wall on the right (all batch items visible at once!).
        let outer_r = (h * 0.252).min(w * 0.130).clamp(116., 162.);
        let inner_r = outer_r * 0.615;
        let protrude_extra = (outer_r * 0.125).clamp(15., 21.);
        let cx = (w * 0.185).clamp(outer_r + 36., w * 0.225);
        let cy = (h * 0.425).clamp(outer_r + 36., (h - outer_r - 135.).max(outer_r + 36.));
        let card_left = (cx + outer_r + protrude_extra + 58.).clamp(w * 0.34, w * 0.41);
        let card_w = (w - card_left - 34.).max(480.);
        Self {
            center: bounds.origin + point(px(cx), px(cy)),
            outer_r,
            inner_r,
            protrude_extra,
            card_left,
            card_w,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HoverIntent {
    None,
    Clean,
    Keep,
}

#[derive(Clone, Copy)]
pub struct DialSectorDraw {
    pub a0: f32,
    pub a1: f32,
    pub resolved: bool,
    pub cleaned: bool,
    pub focused: bool,
    pub hover_lift: f32, // 0.0 -> 1.0 smooth spring pre-lift
    pub protected: bool,
    pub shade_idx: usize,
}

#[derive(Clone, Copy)]
pub struct DepartingSector {
    pub a0: f32,
    pub a1: f32,
    pub t: f32,        // 0.0 -> 1.0 (for rewind, pass 1.0 -> 0.0!)
    pub cleaned: bool, // true = orange glow clean, false = calm emerald keep
}

fn ease_out_back_soft(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let c1 = 1.35;
    let c3 = c1 + 1.0;
    let u = t - 1.0;
    1.0 + c3 * u * u * u + c1 * u * u
}

/// Paints the v11 Living Mechanical Batch Dial Ring:
/// - Ceramic Pearl (Light) OR Obsidian Titanium Lava (Dark) precision hardware aesthetic
/// - Machined recessed bezel cavity ("退膛空槽") so peeled-out sectors visibly leave empty chambers
/// - Hand-spinnable / scroll-spinnable bezel locking focused sector at 3 o'clock (0°)
/// - Hover pre-lift (+6.5px) on gray sectors + Hover Pre-Cock (+7px tension glow) on Clean/Keep buttons
/// - Dynamic cursor-driven specular metallic light glint rotating smoothly on bezel & blade
/// - Time-Rewind Undo reverse fly-in animation (`rewinding`)
/// - 0.48s Brand-Orange Radar Slice sweep + Batch-Cleared concentric pulse wave
#[allow(clippy::too_many_arguments)]
pub fn paint_ai_dial_stage(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    sectors: &[DialSectorDraw],
    dial_rot_deg: f32,
    blade_pop_t: f32,
    recharge_t: f32,
    ring_alpha: f32,
    connector_draw: f32,
    radar_t: Option<f32>,
    cleared_pulse_t: Option<f32>,
    signal_phase: f32,
    done_ratio: f32,
    dark_mode: bool,
    hover_intent: HoverIntent,
    light_deg: f32,
    breath_phase: f32,
    departing: Option<DepartingSector>,
    rewinding: Option<DepartingSector>,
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
    let mid_r = (in_r + out_r) * 0.5;
    let recharge_ease = smoothstep_art(recharge_t.clamp(0., 1.));
    let sweep_limit_local = -90.0 + 360.0 * recharge_ease;

    let ink_col = if dark_mode { 0xf5f4f0 } else { INK_DARK };
    let well_bg = if dark_mode { 0x17191e } else { 0xefede7 };
    let face_bg = if dark_mode { 0x181a1f } else { 0xffffff };
    let bezel_border = if dark_mode { 0x353942 } else { 0xdedad0 };
    let inner_track_col = if dark_mode { 0x262932 } else { 0xf1efe9 };

    // 0. Whisper-quiet Precision Instrument Outer Concentric Hairlines & Rotating Crosshairs
    for (extra_r, a) in [(34.0, if dark_mode { 0.09 } else { 0.048 }), (60.0, if dark_mode { 0.05 } else { 0.028 })] {
        let mut hairline = PathBuilder::stroke(px(1.0));
        push_arc(&mut hairline, c, out_r + extra_r, -90., 270., true);
        paint_path(window, hairline, rgb(ink_col).opacity(a * ra));
    }
    for k in 0..4 {
        let deg = k as f32 * 90.0 + dial_rot_deg * 0.25;
        let p0 = polar(c, out_r + 29.0, deg);
        let p1 = polar(c, out_r + 39.0, deg);
        let mut cross = PathBuilder::stroke(px(1.1));
        cross.move_to(p0);
        cross.line_to(p1);
        paint_path(window, cross, rgb(ink_col).opacity((if dark_mode { 0.26 } else { 0.16 }) * ra));
    }

    // 1. Full 60-tick Swiss Precision Chronograph Markings (rotate gently with bezel!)
    for tick in 0..60 {
        let deg = -90.0 + tick as f32 * 6.0 + dial_rot_deg;
        let is_major = tick % 5 == 0;
        let r0 = out_r + 10.5;
        let r1 = out_r + if is_major { 19.5 } else { 15.0 };
        let mut line = PathBuilder::stroke(px(if is_major { 1.35 } else { 0.85 }));
        line.move_to(polar(c, r0, deg));
        line.line_to(polar(c, r1, deg));
        let col = if is_major {
            rgb(ink_col).opacity((if dark_mode { 0.34 } else { 0.25 }) * ra)
        } else {
            rgb(ink_col).opacity((if dark_mode { 0.15 } else { 0.11 }) * ra)
        };
        paint_path(window, line, col);
    }

    // 2. Machined Recessed Bezel Well ("退膛空槽") — gives peeled-out sectors tangible empty depth!
    {
        let mut well = PathBuilder::fill();
        push_arc(&mut well, c, out_r + 2.5, -90., 270., true);
        push_arc(&mut well, c, in_r - 2.0, 270., -90., false);
        well.close();
        paint_path(window, well, rgb(well_bg).opacity(0.95 * ra));

        // Recessed inner shadow rim + dynamic cursor-driven metallic catch-light!
        let mut well_shadow = PathBuilder::stroke(px(2.4));
        push_arc(&mut well_shadow, c, out_r + 1.5, light_deg + 100.0, light_deg + 260.0, true);
        paint_path(window, well_shadow, rgb(0x000000).opacity((if dark_mode { 0.38 } else { 0.085 }) * ra));

        let mut well_light = PathBuilder::stroke(px(1.8));
        push_arc(&mut well_light, c, out_r + 2.0, light_deg - 65.0, light_deg + 65.0, true);
        paint_path(window, well_light, rgb(0xffffff).opacity((if dark_mode { 0.18 } else { 0.78 }) * ra));

        // Fine machined radial calibration ribs inside the empty well
        for k in 0..30 {
            let deg = k as f32 * 12.0 + dial_rot_deg;
            let mut rib = PathBuilder::stroke(px(0.9));
            rib.move_to(polar(c, in_r + 8.0, deg));
            rib.line_to(polar(c, out_r - 8.0, deg));
            paint_path(window, rib, rgb(ink_col).opacity((if dark_mode { 0.075 } else { 0.055 }) * ra));
        }

        // Subtle machined center guide ring inside the recessed cavity
        let mut center_groove = PathBuilder::stroke(px(1.0)).dash_array(&[px(3.0), px(5.0)]);
        push_arc(&mut center_groove, c, mid_r, -90., 270., true);
        paint_path(window, center_groove, rgb(ink_col).opacity((if dark_mode { 0.14 } else { 0.09 }) * ra));
    }

    // Soft diffused elevation shadow beneath solid sectors
    let any_solid = sectors.iter().any(|s| !s.resolved);
    if any_solid {
        let shadow_bounds = Bounds::new(
            c - point(px(out_r), px(out_r - 10.)),
            size(px(out_r * 2.), px(out_r * 2.)),
        );
        window.paint_drop_shadows(
            shadow_bounds,
            Corners::all(px(out_r)),
            &[BoxShadow::new(
                px(0.),
                px(16.),
                rgb(0x000000).opacity((if dark_mode { 0.42 } else { 0.085 }) * ra).into(),
            )
            .blur_radius(px(28.))],
        );
    }

    // Swiss matte grayscale (Light) OR brushed gunmetal titanium (Dark) palette
    let gray_palette: [u32; 5] = if dark_mode {
        [0x4b515e, 0x3b404b, 0x2f333d, 0x252931, 0x1f2229]
    } else {
        [0x3b3e44, 0x62666d, 0x878a91, 0xb2b4b9, 0xc9c8c3]
    };
    let gap = 1.3_f32;
    let mut active_blade_mid: Option<(f32, f32)> = None;

    // 3. Paint unfocused remaining sectors (+6.5px hover pre-lift!) + consumed chamber pips
    for sec in sectors {
        let ra0 = sec.a0 + dial_rot_deg;
        let ra1 = sec.a1 + dial_rot_deg;

        if sec.resolved {
            let mid_deg = (ra0 + ra1) * 0.5;
            let pip_pt = polar(c, mid_r, mid_deg);
            let pip_col = if sec.cleaned { GOLD_BRAND } else { 0x229674 };
            disc(window, pip_pt, 6.8, rgb(pip_col).opacity((if dark_mode { 0.24 } else { 0.14 }) * ra));
            disc(window, pip_pt, 3.5, rgb(pip_col).opacity(0.92 * ra));

            let rail_dot = polar(c, out_r + 15.0, mid_deg);
            disc(window, rail_dot, 2.7, rgb(pip_col).opacity(0.62 * ra));
            continue;
        }
        if sec.focused {
            continue;
        }

        let clipped_local_end = sec.a1.min(sweep_limit_local);
        if clipped_local_end <= sec.a0 + gap * 2.0 {
            continue;
        }
        let draw_a0 = sec.a0 + gap + dial_rot_deg;
        let draw_a1 = clipped_local_end - gap + dial_rot_deg;
        let hl = sec.hover_lift.clamp(0., 1.);
        let sec_out_r = out_r + 7.5 * hl;

        let mut seg = PathBuilder::fill();
        push_arc(&mut seg, c, sec_out_r, draw_a0, draw_a1, true);
        push_arc(&mut seg, c, in_r, draw_a1, draw_a0, false);
        seg.close();

        let col = if sec.protected {
            if dark_mode { 0x1e4d3f } else { 0xb8d4c7 }
        } else {
            gray_palette[sec.shade_idx % gray_palette.len()]
        };
        paint_path(window, seg, rgb(col).opacity(ra));

        let mut rim = PathBuilder::stroke(px(1.3 + 0.8 * hl));
        push_arc(&mut rim, c, sec_out_r - 1.1, draw_a0 + 0.6, draw_a1 - 0.6, true);
        paint_path(
            window,
            rim,
            if hl > 0.08 {
                rgb(GOLD_BRIGHT).opacity((0.25 + 0.60 * hl) * ra)
            } else {
                rgb(0xffffff).opacity((if dark_mode { 0.16 } else { 0.24 }) * ra)
            },
        );

        let mut inner_step = PathBuilder::stroke(px(1.2));
        push_arc(&mut inner_step, c, in_r + 1.0, draw_a0 + 0.6, draw_a1 - 0.6, true);
        paint_path(window, inner_step, rgb(0x000000).opacity((if dark_mode { 0.35 } else { 0.14 }) * ra));
    }

    // 4. Departing consumed sector flying radially outward from 3 o'clock lock!
    if let Some(dep) = departing {
        let dt = dep.t.clamp(0., 1.);
        let ease_d = smoothstep_art(dt);
        let alpha = (1.0 - ease_d) * ra;
        if alpha > 0.01 {
            let mid_deg = (dep.a0 + dep.a1) * 0.5;
            let radial_push = 20.0 + ease_d * 46.0;
            let offset = polar(Point::default(), radial_push, mid_deg);
            let shifted_c = c + offset;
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
            let col = if dep.cleaned { GOLD_BRAND } else { 0x229674 };
            paint_path(window, seg, rgb(col).opacity(alpha));
        }
    }

    // 4b. Time-Rewind Undo (Z) sector flying BACKWARD from outer air into its chamber!
    if let Some(rew) = rewinding {
        let rt = rew.t.clamp(0., 1.); // 0 = far out, 1 = seated back inside chamber
        let inv = 1.0 - smoothstep_art(rt);
        let alpha = (0.35 + 0.65 * (1.0 - inv)) * ra;
        let mid_deg = (rew.a0 + rew.a1) * 0.5;
        let radial_push = 48.0 * inv;
        let offset = polar(Point::default(), radial_push, mid_deg);
        let shifted_c = c + offset;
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
        let col = if rew.cleaned { GOLD_BRIGHT } else { 0x229674 };
        paint_path(window, seg, rgb(col).opacity(alpha));
    }

    // 5. Focused Protruding Brand-Orange Logo Blade (with Hover Pre-Cock + Cursor Specular Glint!)
    let mut is_active_protected = false;
    let intent_extra = match hover_intent {
        HoverIntent::Clean => 7.0,
        HoverIntent::Keep => -3.5,
        HoverIntent::None => 0.0,
    };
    if let Some(sec) = sectors.iter().find(|s| s.focused && !s.resolved) {
        let clipped_local_end = sec.a1.min(sweep_limit_local);
        if clipped_local_end > sec.a0 + gap * 2.0 {
            let pop = ease_out_back_soft(blade_pop_t.clamp(0., 1.)).max(0.);
            let breath = (breath_phase * TAU).sin() * 0.5 + 0.5; // 0..1 gentle organic pulse
            let breath_lift = if hover_intent == HoverIntent::None {
                breath * 2.4
            } else {
                0.0
            };
            let blade_out = out_r + (geom.protrude_extra + intent_extra + breath_lift) * pop;
            let draw_a0 = sec.a0 + gap + dial_rot_deg;
            let draw_a1 = clipped_local_end - gap + dial_rot_deg;
            let mid_deg = (draw_a0 + draw_a1) * 0.5;
            active_blade_mid = Some((mid_deg, blade_out));
            is_active_protected = sec.protected;

            let keep_tint = hover_intent == HoverIntent::Keep;
            let clean_cock = hover_intent == HoverIntent::Clean && !sec.protected;
            let primary_col = if sec.protected || keep_tint {
                0x229674
            } else if clean_cock {
                0xff5a0d
            } else {
                GOLD_BRAND
            };
            let highlight_col = if sec.protected || keep_tint {
                0x7ee0bf
            } else {
                0xffb082
            };
            let edge_col = if sec.protected || keep_tint {
                0x156b51
            } else {
                0xbe3400
            };

            // Layered physical cast shadow beneath protruding blade
            for (sh_off, sh_a) in [
                (9.0, if dark_mode { 0.22 } else { 0.065 }),
                (4.5, if dark_mode { 0.28 } else { 0.085 }),
            ] {
                let sc = c + point(px(sh_off * 0.45), px(sh_off));
                let mut sh = PathBuilder::fill();
                push_arc(&mut sh, sc, blade_out, draw_a0, draw_a1, true);
                push_arc(&mut sh, sc, in_r, draw_a1, draw_a0, false);
                sh.close();
                paint_path(window, sh, rgb(0x000000).opacity(sh_a * ra * pop.min(1.0)));
            }

            // Soft feathered ambient halo (living organic breathing + lava boost in Dark Mode or Clean Pre-Cock!)
            let breath_glow = 0.88 + 0.30 * breath;
            let glow_boost = (if dark_mode { 1.75 } else { 1.0 })
                * (if clean_cock { 1.45 } else { 1.0 })
                * breath_glow;
            let glow_pt = polar(c, (blade_out + in_r) * 0.52, mid_deg);
            let base_g = blade_out - in_r;
            for (scale_g, a_g) in [(1.30_f32, 0.022_f32), (1.05, 0.032), (0.82, 0.044), (0.60, 0.055)] {
                ellipse_glow(
                    window,
                    glow_pt,
                    base_g * scale_g,
                    base_g * scale_g,
                    rgb(primary_col).opacity((a_g * glow_boost).min(0.24) * ra * pop.min(1.0)),
                );
            }

            // Main sculpted protruding sector
            let mut seg = PathBuilder::fill();
            push_arc(&mut seg, c, blade_out, draw_a0, draw_a1, true);
            push_arc(&mut seg, c, in_r, draw_a1, draw_a0, false);
            seg.close();
            paint_path(window, seg, rgb(primary_col).opacity(ra));

            // Tactile anodized inner specular bevel
            let mut sheen = PathBuilder::stroke(px(4.2));
            push_arc(
                &mut sheen,
                c,
                blade_out - 4.2,
                draw_a0 + 2.0,
                draw_a1 - 2.0,
                true,
            );
            paint_path(window, sheen, rgb(highlight_col).opacity(0.65 * ra));

            // Dynamic cursor-following hot glint spot on the protruding blade rim!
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
                paint_path(window, glint, rgb(0xffffff).opacity(0.52 * ra));
            }

            // Crisp darker outer machined lip
            let mut lip = PathBuilder::stroke(px(2.0));
            push_arc(&mut lip, c, blade_out - 0.9, draw_a0, draw_a1, true);
            paint_path(window, lip, rgb(edge_col).opacity(0.75 * ra));

            // Micro mechanical grip notches on the outer shoulder of the blade
            for offset_deg in [-5.0_f32, 0.0, 5.0] {
                let nd = mid_deg + offset_deg;
                if nd > draw_a0 + 4.0 && nd < draw_a1 - 4.0 {
                    let mut notch = PathBuilder::stroke(px(1.3));
                    notch.move_to(polar(c, blade_out - 12.0, nd));
                    notch.line_to(polar(c, blade_out - 6.0, nd));
                    paint_path(window, notch, rgb(0xffffff).opacity(0.45 * ra));
                }
            }
        }
    }

    // 5b. 0.48s Brand-Orange Radar Slice Beam (sweeps 360° on AI entry & batch recharge!)
    if let Some(rt) = radar_t {
        let rt = rt.clamp(0., 1.);
        if rt > 0.005 && rt < 0.995 {
            let fade = if rt < 0.12 {
                rt / 0.12
            } else if rt > 0.78 {
                (1.0 - rt) / 0.22
            } else {
                1.0
            } * ra;
            let beam_deg = -90.0 + smoothstep_art(rt) * 360.0;
            let boost = if dark_mode { 1.45 } else { 1.0 };

            for (tail_deg, alpha_s) in [(36.0_f32, 0.045_f32), (24.0, 0.075), (14.0, 0.115), (6.0, 0.18)] {
                let mut fan = PathBuilder::fill();
                push_arc(&mut fan, c, out_r + 14.0, beam_deg - tail_deg, beam_deg, true);
                push_arc(&mut fan, c, in_r - 4.0, beam_deg, beam_deg - tail_deg, false);
                fan.close();
                paint_path(window, fan, rgb(GOLD_BRIGHT).opacity((alpha_s * boost).min(0.40) * fade));
            }

            let mut ray = PathBuilder::stroke(px(2.4));
            ray.move_to(polar(c, in_r - 2.0, beam_deg));
            ray.line_to(polar(c, out_r + 18.0, beam_deg));
            paint_path(window, ray, rgb(GOLD_BRAND).opacity(0.96 * fade));

            let tip = polar(c, out_r + 18.0, beam_deg);
            disc(window, tip, 8.0, rgb(GOLD_BRIGHT).opacity(0.32 * fade));
            disc(window, tip, 3.4, rgb(0xffffff).opacity(0.95 * fade));
        }
    }

    // 5c. Concentric Batch-Cleared Pulse Wave
    if let Some(pt) = cleared_pulse_t {
        let pt = pt.clamp(0., 1.);
        if pt > 0.005 && pt < 0.995 {
            let ease_p = smoothstep_art(pt);
            let p_alpha = (1.0 - ease_p) * ra;
            let wave_r = out_r + 4.0 + ease_p * 56.0;
            let mut wave = PathBuilder::stroke(px(2.6 * (1.0 - ease_p * 0.5)));
            push_arc(&mut wave, c, wave_r, -90., 270., true);
            paint_path(window, wave, rgb(GOLD_BRAND).opacity(0.66 * p_alpha));

            let inner_r_w = out_r - 6.0 + ease_p * 32.0;
            let mut wave2 = PathBuilder::stroke(px(1.5));
            push_arc(&mut wave2, c, inner_r_w, -90., 270., true);
            paint_path(window, wave2, rgb(0x229674).opacity(0.48 * p_alpha));
        }
    }

    // 6. Sculpted Center Dial Face + Machined Chamfer Ring + Cursor Specular Glint + Inner Progress Arc
    let center_bounds = Bounds::new(
        c - point(px(in_r), px(in_r)),
        size(px(in_r * 2.), px(in_r * 2.)),
    );
    window.paint_drop_shadows(
        center_bounds,
        Corners::all(px(in_r)),
        &[BoxShadow::new(
            px(0.),
            px(10.),
            rgb(0x000000).opacity((if dark_mode { 0.45 } else { 0.095 }) * ra).into(),
        )
        .blur_radius(px(22.))],
    );
    window.paint_quad(
        fill(center_bounds, rgb(face_bg).opacity(ra))
            .corner_radii(px(in_r))
            .border_widths(px(1.5))
            .border_color(rgb(bezel_border).opacity(ra)),
    );
    // Dynamic cursor-driven specular metallic sheen on inner bezel rim
    let mut bezel_glint = PathBuilder::stroke(px(2.0));
    push_arc(&mut bezel_glint, c, in_r - 0.8, light_deg - 38.0, light_deg + 38.0, true);
    paint_path(
        window,
        bezel_glint,
        rgb(0xffffff).opacity((if dark_mode { 0.24 } else { 0.65 }) * ra),
    );

    let arc_r = in_r - 7.5;
    let mut inner_track = PathBuilder::stroke(px(2.4));
    push_arc(&mut inner_track, c, arc_r, -90., 270., true);
    paint_path(window, inner_track, rgb(inner_track_col).opacity(ra));

    let clamped_done = done_ratio.clamp(0., 1.);
    if clamped_done > 0.01 {
        let mut prog = PathBuilder::stroke(px(2.6));
        push_arc(&mut prog, c, arc_r, -90., -90. + clamped_done * 360., true);
        let arc_col = if clamped_done >= 0.999 { 0x229674 } else { GOLD_BRAND };
        paint_path(window, prog, rgb(arc_col).opacity(0.88 * ra));
    }

    // 7. FIXED 3 O'CLOCK PRECISION RETICLE (short clean index notch; Floating AI handles dynamic tether!)
    let conn_t = smoothstep_art(connector_draw.clamp(0., 1.));
    if conn_t > 0.01 && active_blade_mid.is_some() {
        let line_col = if is_active_protected || hover_intent == HoverIntent::Keep {
            0x229674
        } else {
            GOLD_BRAND
        };
        let pop = ease_out_back_soft(blade_pop_t.clamp(0., 1.)).clamp(0., 1.15);
        let lock_r = out_r + (geom.protrude_extra + intent_extra) * pop + 7.5;

        let mut lock_arc = PathBuilder::stroke(px(1.8));
        push_arc(&mut lock_arc, c, lock_r + 4.0, -11.0, 11.0, true);
        paint_path(window, lock_arc, rgb(line_col).opacity(0.68 * ra * conn_t));

        let tip = polar(c, lock_r + 2.0, 0.0);
        let mut tri = PathBuilder::fill();
        tri.move_to(tip);
        tri.line_to(tip + point(px(8.0), px(-4.8)));
        tri.line_to(tip + point(px(8.0), px(4.8)));
        tri.close();
        paint_path(window, tri, rgb(line_col).opacity(0.96 * ra * conn_t));

        let _ = signal_phase;
    }

    // 8. Adopt-to-plan flight chips racing from 3 o'clock lock -> topbar `待确认计划` pill!
    if let Some(raw_t) = adopt_flight_t {
        let count = adopt_card_count.clamp(1, 4);
        let target = o + point(px((w * 0.415).clamp(450., 610.)), px(2.));
        let origin_pt = polar(c, out_r + geom.protrude_extra * 0.7, 0.0);

        for i in 0..count {
            let delay = i as f32 * 0.05;
            let t = ((raw_t - delay) / (1.0 - delay).max(0.2)).clamp(0., 1.);
            if t <= 0.005 || t >= 0.995 {
                continue;
            }
            let ease_t = smoothstep_art(t);
            let spread = (i as f32 - (count as f32 - 1.) * 0.5) * 42.;
            let c1 = origin_pt + point(px(spread + 48.), px(-96.));
            let c2 = target + point(px(spread * 0.4), px(68.));
            let pos = eval_cubic(origin_pt, c1, c2, target, ease_t);

            let trail_alpha = (1.0 - ease_t) * 0.48;
            let mut trail = PathBuilder::stroke(px(1.6)).dash_array(&[px(4.), px(4.)]);
            trail.move_to(origin_pt);
            let (tc1, tc2, tend) = partial_cubic(origin_pt, c1, c2, target, ease_t);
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
            let r_alpha = (1.0 - ripple) * 0.55;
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

/// Grand Finale Centered Master Energy Ring Ceremony (v15 Two-Phase Orb-Burst Edition!):
/// - Phase 1 (`0.00..0.32`): The plump Spirit Orb charges dead-center and BURSTS all its
///   absorbed accretion motes radially outward (`r: 0 -> out_r`), forging the 360° Master Orange Ring!
/// - Phase 2 (`0.32..1.00`): The iconic DashaoHuo Protruding Blade sweeps 360° clockwise,
///   vaporizing every forged segment with radial sparks into reclaimed space!
pub fn paint_master_release_stage(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    sizes_mb: &[u32],
    progress: f32,
    done: bool,
    dark_mode: bool,
    done_pulse_t: f32,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let c = bounds.origin + point(px(w * 0.5), px(h * 0.43));
    let out_r = (h * 0.30).min(w * 0.175).clamp(162., 224.);
    let in_r = out_r * 0.64;
    let raw_p = progress.clamp(0., 1.);
    let ink_col = if dark_mode { 0xf5f4f0 } else { INK_DARK };
    let well_bg = if dark_mode { 0x17191e } else { 0xefede7 };
    let face_bg = if dark_mode { 0x181a1f } else { 0xffffff };
    let bezel_border = if dark_mode { 0x353942 } else { 0xdedad0 };

    // Phase split: 0.00..0.30 = Orb Charge & Radial Burst Forge, 0.30..1.00 = 360° Blade Sweep!
    let forge_t = smoothstep_art((raw_p / 0.30).clamp(0., 1.));
    let sweep_p = smoothstep_art(((raw_p - 0.30) / 0.70).clamp(0., 1.));

    // Concentric ceremonial framing hairlines (fade in smoothly as the ring forges!)
    for (extra, a) in [(32.0, 0.08), (64.0, 0.045)] {
        let mut ring = PathBuilder::stroke(px(1.0));
        push_arc(&mut ring, c, out_r + extra, -90., 270., true);
        paint_path(window, ring, rgb(ink_col).opacity(a * forge_t));
    }

    // 72 precision outer chronograph ticks
    for tick in 0..72 {
        let deg = -90.0 + tick as f32 * 5.0;
        let is_major = tick % 6 == 0;
        let mut line = PathBuilder::stroke(px(if is_major { 1.4 } else { 0.85 }));
        line.move_to(polar(c, out_r + 10.0, deg));
        line.line_to(polar(c, out_r + if is_major { 20.0 } else { 15.0 }, deg));
        let col = if done { 0x229674 } else { ink_col };
        paint_path(
            window,
            line,
            rgb(col).opacity((if is_major { 0.34 } else { 0.14 }) * forge_t),
        );
    }

    // Machined recessed empty cavity
    if forge_t > 0.05 {
        let mut well = PathBuilder::fill();
        push_arc(&mut well, c, out_r + 2.5, -90., 270., true);
        push_arc(&mut well, c, in_r - 2.0, 270., -90., false);
        well.close();
        paint_path(window, well, rgb(well_bg).opacity(forge_t));
    }

    let spans = if sizes_mb.is_empty() {
        vec![(-90.0_f32, 270.0_f32)]
    } else {
        compute_dial_sectors(sizes_mb)
    };

    if !done && raw_p < 0.30 {
        // PHASE 1: Spirit Orb Charges Dead-Center & Bursts Accretion Motes Outward to Forge the Ring!
        let burst_r_out = 26.0 + (out_r - 26.0) * forge_t;
        let burst_r_in = (10.0 + (in_r - 10.0) * forge_t).min(burst_r_out - 8.0);

        // Explosive golden shockwave radiating from the central Spirit Orb!
        let mut shock = PathBuilder::stroke(px(3.5 * (1.0 - forge_t * 0.6)));
        push_arc(&mut shock, c, 24.0 + forge_t * (out_r + 36.0), -90., 270., true);
        paint_path(window, shock, rgb(GOLD_BRIGHT).opacity((1.0 - forge_t) * 0.85));

        ellipse_glow(
            window,
            c,
            burst_r_out * 1.35,
            burst_r_out * 1.35,
            rgb(GOLD_BRAND).opacity(0.18 * (1.0 - forge_t * 0.45)),
        );

        let gap = 1.2_f32;
        for (i, &(a0, a1)) in spans.iter().enumerate() {
            let start = a0 + gap;
            let end = a1 - gap;
            if end <= start + 0.5 {
                continue;
            }
            let shade = if i % 2 == 0 { GOLD_BRAND } else { 0xff621a };
            let mut seg = PathBuilder::fill();
            push_arc(&mut seg, c, burst_r_out, start, end, true);
            push_arc(&mut seg, c, burst_r_in, end, start, false);
            seg.close();
            paint_path(window, seg, rgb(shade).opacity(0.35 + 0.65 * forge_t));

            // Glowing accretion mote streaking outward along each sector's centerline!
            let mid = (a0 + a1) * 0.5;
            let mp = polar(c, (burst_r_in + burst_r_out) * 0.5, mid);
            disc(window, mp, 6.5 * (1.0 - forge_t * 0.4), rgb(0xffffff).opacity(0.90 * (1.0 - forge_t * 0.5)));
        }

        // Center sculpted face smoothly scales in behind the bursting ring
        let face_r = (in_r * forge_t).max(16.0);
        let center_bounds = Bounds::new(
            c - point(px(face_r), px(face_r)),
            size(px(face_r * 2.), px(face_r * 2.)),
        );
        window.paint_quad(
            fill(center_bounds, rgb(face_bg).opacity(forge_t))
                .corner_radii(px(face_r))
                .border_widths(px(1.8))
                .border_color(rgb(GOLD_BRIGHT).opacity(0.55 + 0.45 * (1.0 - forge_t))),
        );
        return;
    }

    let sweep_deg = -90.0 + sweep_p * 360.0;
    if !done {
        // PHASE 2: Ambient molten energy aura + 360° Blade Sweep!
        ellipse_glow(
            window,
            c,
            out_r * 1.25,
            out_r * 1.25,
            rgb(GOLD_BRAND).opacity((1.0 - sweep_p * 0.7) * if dark_mode { 0.14 } else { 0.075 }),
        );

        let gap = 1.2_f32;
        for (i, &(a0, a1)) in spans.iter().enumerate() {
            let start = a0.max(sweep_deg) + gap;
            let end = a1 - gap;
            if end <= start + 0.5 {
                let mid = (a0 + a1) * 0.5;
                let pip = polar(c, (in_r + out_r) * 0.5, mid);
                disc(window, pip, 3.4, rgb(0x229674).opacity(0.75));
                continue;
            }
            let shade = if i % 2 == 0 { GOLD_BRAND } else { 0xff621a };
            let mut seg = PathBuilder::fill();
            push_arc(&mut seg, c, out_r, start, end, true);
            push_arc(&mut seg, c, in_r, end, start, false);
            seg.close();
            paint_path(window, seg, rgb(shade));

            let mut rim = PathBuilder::stroke(px(3.0));
            push_arc(&mut rim, c, out_r - 3.0, start + 1.0, end - 1.0, true);
            paint_path(window, rim, rgb(0xffa97a).opacity(0.55));
        }

        // Protruding DashaoHuo Sweeper Blade
        let blade_span = 22.0_f32;
        let b0 = (sweep_deg - blade_span * 0.35).max(-90.0);
        let b1 = (sweep_deg + blade_span * 0.65).min(270.0);
        if b1 > b0 + 2.0 {
            let blade_out = out_r + 20.0;
            let mut blade = PathBuilder::fill();
            push_arc(&mut blade, c, blade_out, b0, b1, true);
            push_arc(&mut blade, c, in_r, b1, b0, false);
            blade.close();
            paint_path(window, blade, rgb(GOLD_BRIGHT));

            let mut b_rim = PathBuilder::stroke(px(2.5));
            push_arc(&mut b_rim, c, blade_out - 2.5, b0 + 1.5, b1 - 1.5, true);
            paint_path(window, b_rim, rgb(0xffffff).opacity(0.72));
        }

        for k in 0..8 {
            let lag = 4.0 + k as f32 * 5.5;
            let sd = sweep_deg - lag;
            if sd > -90.0 {
                let radial = out_r + 6.0 + (k as f32 * 7.3) % 28.0;
                let spark_a = (1.0 - k as f32 / 8.0) * 0.85;
                let sp = polar(c, radial, sd);
                disc(window, sp, 3.2 - k as f32 * 0.25, rgb(GOLD_BRIGHT).opacity(spark_a));
            }
        }
    } else {
        let mut halo = PathBuilder::fill();
        push_arc(&mut halo, c, out_r, -90., 270., true);
        push_arc(&mut halo, c, in_r, 270., -90., false);
        halo.close();
        paint_path(window, halo, rgb(0x229674).opacity(if dark_mode { 0.22 } else { 0.14 }));

        let mut stroke = PathBuilder::stroke(px(4.5));
        push_arc(&mut stroke, c, (out_r + in_r) * 0.5, -90., 270., true);
        paint_path(window, stroke, rgb(0x229674));

        if done_pulse_t > 0.01 && done_pulse_t < 0.99 {
            let ep = smoothstep_art(done_pulse_t);
            let pa = 1.0 - ep;
            let mut w1 = PathBuilder::stroke(px(3.2 * (1.0 - ep * 0.5)));
            push_arc(&mut w1, c, out_r + 6.0 + ep * 78.0, -90., 270., true);
            paint_path(window, w1, rgb(0x229674).opacity(0.65 * pa));

            let mut w2 = PathBuilder::stroke(px(2.0));
            push_arc(&mut w2, c, out_r + 2.0 + ep * 48.0, -90., 270., true);
            paint_path(window, w2, rgb(GOLD_BRAND).opacity(0.55 * pa));
        }
    }

    // Center sculpted readout disc
    let center_bounds = Bounds::new(
        c - point(px(in_r), px(in_r)),
        size(px(in_r * 2.), px(in_r * 2.)),
    );
    window.paint_drop_shadows(
        center_bounds,
        Corners::all(px(in_r)),
        &[BoxShadow::new(
            px(0.),
            px(12.),
            rgb(0x000000).opacity(if dark_mode { 0.50 } else { 0.10 }).into(),
        )
        .blur_radius(px(26.))],
    );
    window.paint_quad(
        fill(center_bounds, rgb(face_bg))
            .corner_radii(px(in_r))
            .border_widths(px(1.8))
            .border_color(rgb(if done { 0x229674 } else { bezel_border })),
    );
}

// =============================================================================
// AIMRAN-LIBRARY INSPIRED HOVER MICRO-INTERACTIONS (library.aimran.es)
// 1) Diagonal Metallic Sheen Sweep on Primary CTA Buttons
// 2) Orbiting Luminous Border Beam Comet on Proactive AI Whisper Bar
// 3) Cursor-Following Radial Spotlight on Decision & Directory Cards
// =============================================================================

/// Diagonal specular light sheen sweeping smoothly across a hovered CTA button (`t: 0.0..1.0`).
pub fn paint_button_sheen(window: &mut Window, bounds: Bounds<Pixels>, t: f32) {
    let t = t.clamp(0., 1.);
    if t <= 0.005 || t >= 0.995 {
        return;
    }
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let o = bounds.origin;
    let ease = smoothstep_art(t);
    let fade = (t * 5.0).min(1.0) * ((1.0 - t) * 4.5).min(1.0);

    // Sweeping angled parallelogram ribbon across the button face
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

/// Orbiting luminous comet beam gliding smoothly along a rounded rectangle's perimeter
/// (AIMRAN Library Border Beam micro-interaction for the Living AI Partner Bar!).
pub fn paint_border_beam(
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
        // Top edge (left -> right)
        if d <= straight_w {
            return o + point(px(r + d), px(0.5));
        }
        d -= straight_w;
        // Top-right corner
        if d <= corner_arc {
            let a = -90.0 + (d / corner_arc) * 90.0;
            return polar(o + point(px(w - r), px(r)), r - 0.5, a);
        }
        d -= corner_arc;
        // Right edge
        if d <= straight_h {
            return o + point(px(w - 0.5), px(r + d));
        }
        d -= straight_h;
        // Bottom-right corner
        if d <= corner_arc {
            let a = (d / corner_arc) * 90.0;
            return polar(o + point(px(w - r), px(h - r)), r - 0.5, a);
        }
        d -= corner_arc;
        // Bottom edge (right -> left)
        if d <= straight_w {
            return o + point(px(w - r - d), px(h - 0.5));
        }
        d -= straight_w;
        // Bottom-left corner
        if d <= corner_arc {
            let a = 90.0 + (d / corner_arc) * 90.0;
            return polar(o + point(px(r), px(h - r)), r - 0.5, a);
        }
        d -= corner_arc;
        // Left edge (bottom -> top)
        if d <= straight_h {
            return o + point(px(0.5), px(h - r - d));
        }
        d -= straight_h;
        // Top-left corner
        let a = 180.0 + (d / corner_arc).clamp(0., 1.) * 90.0;
        polar(o + point(px(r), px(r)), r - 0.5, a)
    };

    let head_dist = phase.fract() * perim;
    let tail_len = (perim * 0.16).clamp(48.0, 140.0);
    let steps = 18usize;
    for i in 0..steps {
        let f0 = i as f32 / steps as f32;
        let f1 = (i + 1) as f32 / steps as f32;
        let p0 = sample_perim(head_dist - tail_len * (1.0 - f0));
        let p1 = sample_perim(head_dist - tail_len * (1.0 - f1));
        let seg_a = (f1 * f1) * 0.88 * alpha;
        let mut seg = PathBuilder::stroke(px(1.6 + 1.1 * f1));
        seg.move_to(p0);
        seg.line_to(p1);
        paint_path(window, seg, rgb(color).opacity(seg_a));
    }
    let head = sample_perim(head_dist);
    disc(window, head, 4.0, rgb(color).opacity(0.32 * alpha));
    disc(window, head, 1.8, rgb(0xffffff).opacity(0.88 * alpha));
}

/// Cursor-following soft radial spotlight glow on hovered Decision & MFT Cards
/// (AIMRAN Library Spotlight Hover Card micro-interaction!).
#[allow(dead_code)]
pub fn paint_card_spotlight(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    cursor_local: Option<(f32, f32)>,
    color: u32,
    dark_mode: bool,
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
    let boost = if dark_mode { 1.9 } else { 1.0 };
    for (r, a) in [(175.0_f32, 0.022_f32), (118.0, 0.032), (68.0, 0.045)] {
        ellipse_glow(window, center, r, r, rgb(color).opacity((a * boost).min(0.16)));
    }
}

/// Paints the Sovereign Floating AI Spirit Orb ("大扫货悬浮灵核" — v14 Living Cleanup Vault):
/// - Card + Sector Gravity Singularity Suck-In animation (approved card collapses straight INTO the orb!)
/// - Elastic gulp-bounce swelling + double molten shockwave ring on swallow
/// - Live physical orb growth + orbiting planetary accretion motes (1 mote per absorbed item!)
/// - Tapered liquid-energy comet trail + organic luminous filament tether
#[allow(clippy::too_many_arguments)]
pub fn paint_floating_ai_entity(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    orb_pos: (f32, f32),
    orb_vel: (f32, f32),
    trail: &[(f32, f32)],
    tether_anchor: Option<(f32, f32)>,
    bloom: f32,
    mood: AiMood,
    phase: f32,
    scan_pulse: Option<f32>,
    absorbed_count: usize,
    absorbed_mb: u32,
    absorb_fx: Option<(f32, (f32, f32, f32, f32), (f32, f32), usize)>,
    spit_fx: Option<(f32, f32, f32)>,
    thinking_t: Option<f32>,
    orb_hovered: bool,
    dark_mode: bool,
) {
    let o = bounds.origin;
    let p = o + point(px(orb_pos.0), px(orb_pos.1));
    let (primary, bright, core_col) = match mood {
        AiMood::BrandOrange => (GOLD_BRAND, 0xff8a47, 0xfff3eb),
        AiMood::ShieldEmerald => (0x229674, 0x6ee7c2, 0xecfdf5),
        AiMood::AbsorbingGold => (0xff580a, 0xffb347, 0xffffff),
        AiMood::CuriousAmber => (0xff6b1a, 0xffa05c, 0xfff8f0),
    };
    let dark_boost = if dark_mode { 1.45_f32 } else { 1.0_f32 };
    let breath = (phase * TAU).sin() * 0.5 + 0.5;

    // 0. Card + Sector Gravity Singularity Suck-In Animation!
    //    The approved decision card & orange sector physically shrink and spiral straight INTO the orb!
    let mut gulp_scale = 1.0_f32;
    if let Some((raw_t, (rx, ry, rw, rh), (sx, sy), count)) = absorb_fx {
        let t = raw_t.clamp(0., 1.);
        // Phase A (0.00..0.62): card collapses & streams straight into orb_pos!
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

            // 4 luminous orange gravity-vortex streams pulling corners of the card into the orb!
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
                paint_path(window, stream, rgb(GOLD_BRIGHT).opacity(0.62 * ga));
            }

            // Collapsing translucent ghost of the approved decision card being swallowed!
            let ghost_rect = Bounds::new(
                o + point(px(ghost_cx - gw * 0.5), px(ghost_cy - gh * 0.5)),
                size(px(gw), px(gh)),
            );
            let corner_r = (18.0 * inv + 14.0 * pull).min(gh * 0.5);
            window.paint_quad(
                fill(
                    ghost_rect,
                    rgb(if dark_mode { 0x262933 } else { 0xffffff }).opacity(0.92 * ga),
                )
                .corner_radii(px(corner_r))
                .border_widths(px(2.0))
                .border_color(rgb(GOLD_BRIGHT).opacity(0.95 * ga)),
            );
            // Glowing brand-orange top energy bar shrinking inside the card ghost
            if gh > 18.0 {
                window.paint_quad(
                    fill(
                        Bounds::new(
                            ghost_rect.origin + point(px(4. * inv), px(4. * inv)),
                            size(px((gw - 8. * inv).max(4.)), px((6. * inv).max(2.5))),
                        ),
                        rgb(GOLD_BRAND).opacity(0.95 * ga),
                    )
                    .corner_radii(px(3.)),
                );
            }

            // Sector energy beads racing simultaneously from the 3 o'clock blade -> orb center!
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
                    disc(window, bead_pos, 9.0 * (1.0 - bp * 0.4), rgb(GOLD_BRIGHT).opacity(0.32 * b_alpha));
                    disc(window, bead_pos, 5.2 * (1.0 - bp * 0.3), rgb(GOLD_BRAND).opacity(b_alpha));
                    disc(window, bead_pos, 2.4, rgb(0xffffff).opacity(0.9 * b_alpha));
                }
            }
        }

        // Phase B (0.38..1.00): Elastic Gulp Swell + Double Molten Absorption Shockwave!
        if t > 0.36 {
            let gt = ((t - 0.36) / 0.64).clamp(0., 1.);
            // Damped elastic bounce: swells to +42% right on impact, then snaps crisply back!
            gulp_scale = 1.0 + (gt * std::f32::consts::PI * 1.35).sin().max(-0.14) * (1.0 - gt) * 0.52;

            let ew = smoothstep_art(gt);
            let wa = 1.0 - ew;
            let mut ring1 = PathBuilder::stroke(px(3.2 * (1.0 - ew * 0.5)));
            push_arc(&mut ring1, p, 20.0 + ew * 58.0, -90., 270., true);
            paint_path(window, ring1, rgb(GOLD_BRAND).opacity(0.78 * wa));

            let mut ring2 = PathBuilder::stroke(px(1.6));
            push_arc(&mut ring2, p, 14.0 + ew * 36.0, -90., 270., true);
            paint_path(window, ring2, rgb(0xffb347).opacity(0.68 * wa));
        }
    }

    // 1. Organic Luminous Energy Filament Tether -> currently inspected target!
    if let Some((ax, ay)) = tether_anchor {
        let a = o + point(px(ax), px(ay));
        let dx = orb_pos.0 - ax;
        let dy = orb_pos.1 - ay;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist > 18.0 && dist < 420.0 {
            let tether_alpha = (1.0 - (dist / 420.0)).clamp(0.25, 0.92);
            let mid = point(
                px((ax + orb_pos.0) * 0.5),
                px((ay + orb_pos.1) * 0.5 - 12.0 * (1.0 - bloom * 0.6)),
            );
            let c1 = o + point(px(ax + dx * 0.35), px(f32::from(mid.y)));
            let c2 = o + point(px(orb_pos.0 - dx * 0.35), px(f32::from(mid.y)));

            let mut fil = PathBuilder::stroke(px(1.8)).dash_array(&[px(4.5), px(4.0)]);
            fil.move_to(a);
            fil.cubic_bezier_to(p, c1, c2);
            paint_path(window, fil, rgb(primary).opacity(0.75 * tether_alpha));

            let spark_t = (phase * 1.45).fract();
            let sp = eval_cubic(a, c1, c2, p, spark_t);
            disc(window, sp, 5.2, rgb(bright).opacity(0.28 * tether_alpha));
            disc(window, sp, 2.4, rgb(primary).opacity(0.96 * tether_alpha));
            disc(window, a, 4.0, rgb(primary).opacity(0.88 * tether_alpha));
        }
    }

    // 2. Tapered Liquid-Energy Comet Trail!
    if trail.len() >= 2 {
        let n = trail.len();
        for i in 1..n {
            let f = i as f32 / (n - 1) as f32;
            let p0 = o + point(px(trail[i - 1].0), px(trail[i - 1].1));
            let p1 = o + point(px(trail[i].0), px(trail[i].1));
            let seg_w = 2.0 + 11.5 * f * f;
            let seg_a = (f * f * f) * 0.52 * (1.0 - bloom * 0.55);
            if seg_a > 0.01 {
                let mut seg = PathBuilder::stroke(px(seg_w));
                seg.move_to(p0);
                seg.line_to(p1);
                paint_path(window, seg, rgb(primary).opacity(seg_a));
            }
        }
    }

    // 3. Expanding Scan / Emerald Shield Ripple + Dual-Ring Thinking Pulse + Spit-Back Chip Flight!
    if let Some(sp) = scan_pulse {
        let ep = smoothstep_art(sp);
        let a = 1.0 - ep;
        let r = 18.0 + ep * 54.0;
        let mut wave = PathBuilder::stroke(px(2.4 * (1.0 - ep * 0.4)));
        push_arc(&mut wave, p, r, -90., 270., true);
        paint_path(window, wave, rgb(primary).opacity(0.75 * a));
    }

    if let Some(tt) = thinking_t {
        // Dual concentric AI reasoning ripples when answering an in-card「问问灵核」question!
        for k in 0..2 {
            let phase_k = ((tt * 1.45 + k as f32 * 0.45) % 1.0).clamp(0., 1.);
            let ep = smoothstep_art(phase_k);
            let mut ring = PathBuilder::stroke(px(2.0)).dash_array(&[px(5.0), px(4.0)]);
            push_arc(&mut ring, p, 22.0 + ep * 42.0, -90., 270., true);
            paint_path(window, ring, rgb(GOLD_BRIGHT).opacity((1.0 - ep) * 0.82));
        }
    }

    if let Some((st, tx, ty)) = spit_fx {
        // Ejected item chip shooting OUT of the Orb's belly straight back to the dial chamber!
        let ep = smoothstep_art(st);
        let target = o + point(px(tx), px(ty));
        let ctrl = o + point(px((orb_pos.0 + tx) * 0.5), px((orb_pos.1 + ty) * 0.5 - 46.0));
        let pos = eval_cubic(p, ctrl, target, target, ep);
        let a = (1.0 - (ep - 0.75).max(0.0) * 4.0).clamp(0., 1.);

        let mut arc = PathBuilder::stroke(px(1.8)).dash_array(&[px(4.), px(4.)]);
        arc.move_to(p);
        let (tc1, tc2, tend) = partial_cubic(p, ctrl, target, target, ep);
        arc.cubic_bezier_to(tend, tc1, tc2);
        paint_path(window, arc, rgb(GOLD_BRIGHT).opacity(0.55 * a));

        let cw = 44.0 * (0.45 + 0.55 * ep);
        let ch = 26.0 * (0.45 + 0.55 * ep);
        let rect = Bounds::new(pos - point(px(cw * 0.5), px(ch * 0.5)), size(px(cw), px(ch)));
        window.paint_quad(
            fill(rect, rgb(if dark_mode { 0x262933 } else { 0xffffff }).opacity(0.95 * a))
                .corner_radii(px(6.))
                .border_widths(px(1.8))
                .border_color(rgb(GOLD_BRAND).opacity(a)),
        );
    }

    // 4. Living Spirit Orb Core (grows physically with absorbed GB + elastic gulp scale + hover lift!)
    let speed = (orb_vel.0 * orb_vel.0 + orb_vel.1 * orb_vel.1).sqrt();
    let growth = (absorbed_mb as f32 / 14_000.0).clamp(0., 1.) * 8.5;
    let hover_boost = if orb_hovered { 2.6 } else { 0.0 };
    let orb_r = ((15.5 + growth - bloom * 1.4 + breath * 1.3 + hover_boost) * gulp_scale).max(12.0);

    // Multi-layer feathered living luminescence (intensifies as the vault fills!)
    let charge_boost = 1.0 + (absorbed_count.min(8) as f32 * 0.09);
    for (scale_r, a) in [(2.9_f32, 0.045_f32), (2.1, 0.078), (1.5, 0.14)] {
        let rr = orb_r * scale_r * (0.94 + 0.12 * breath);
        ellipse_glow(
            window,
            p,
            rr,
            rr,
            rgb(primary).opacity((a * dark_boost * charge_boost).min(0.32)),
        );
    }

    // Velocity-stretched liquid tail lobe when zipping fast!
    if speed > 85.0 {
        let dir_x = orb_vel.0 / speed;
        let dir_y = orb_vel.1 / speed;
        let stretch = (speed / 420.0).clamp(0.15, 0.85);
        let back_pt = p - point(px(dir_x * orb_r * 0.72 * stretch), px(dir_y * orb_r * 0.72 * stretch));
        disc(window, back_pt, orb_r * 0.82, rgb(primary).opacity(0.85));
    }

    // Precision outer obsidian ring + vivid molten orb body + specular jewel core
    disc(
        window,
        p,
        orb_r + 2.4,
        rgb(if dark_mode { 0x0b0c0e } else { 0x161615 }).opacity(0.94),
    );
    disc(window, p, orb_r, rgb(primary));

    // Inner DashaoHuo orange-white crescent specular highlight
    let mut spec_arc = PathBuilder::stroke(px(2.6));
    push_arc(&mut spec_arc, p, orb_r - 3.2, -145.0, -35.0, true);
    paint_path(window, spec_arc, rgb(bright).opacity(0.88));

    // Glowing living nucleus
    disc(window, p, orb_r * 0.42, rgb(core_col).opacity(0.95));

    // 5. Orbiting Planetary Accretion Ring Motes (1 glowing mote per absorbed item, up to 12!)
    let mote_count = absorbed_count.min(12);
    if mote_count > 0 {
        let orbit_r = orb_r + 8.5;
        // Faint golden orbital track ring
        let mut orbit_rail = PathBuilder::stroke(px(1.0));
        push_arc(&mut orbit_rail, p, orbit_r, -90., 270., true);
        paint_path(window, orbit_rail, rgb(GOLD_BRIGHT).opacity(0.28 * dark_boost.min(1.3)));

        for m in 0..mote_count {
            let deg = phase * 360.0 * 0.95 + (m as f32 / mote_count as f32) * 360.0;
            let mp = polar(p, orbit_r, deg);
            disc(window, mp, 4.4, rgb(GOLD_BRIGHT).opacity(0.28));
            disc(window, mp, 2.3, rgb(GOLD_BRAND));
            disc(window, mp, 1.1, rgb(0xffffff).opacity(0.95));
        }
    } else {
        // Single quiet companion spark when vault is empty
        let orbit_deg = phase * 360.0 * 1.8;
        let orbit_pt = polar(p, orb_r + 6.5, orbit_deg);
        disc(window, orbit_pt, 3.6, rgb(bright).opacity(0.32));
        disc(window, orbit_pt, 1.9, rgb(0xffffff).opacity(0.95));
    }
}

/// Unified Master Release Ring for simulated cleanup execution & completion modal:
/// unwinds a glowing brand-orange ring smoothly from 100% -> 0% as space is reclaimed!
pub fn paint_release_ring(window: &mut Window, bounds: Bounds<Pixels>, progress: f32, done: bool) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let c = bounds.origin + point(px(w * 0.5), px(h * 0.5));
    let out_r = (w.min(h) * 0.42).max(28.0);
    let in_r = out_r * 0.72;
    let p = progress.clamp(0., 1.);

    // 36 precision outer chronograph ticks
    for tick in 0..36 {
        let deg = -90.0 + tick as f32 * 10.0;
        let is_major = tick % 3 == 0;
        let mut line = PathBuilder::stroke(px(if is_major { 1.3 } else { 0.8 }));
        line.move_to(polar(c, out_r + 5.0, deg));
        line.line_to(polar(c, out_r + if is_major { 11.0 } else { 8.0 }, deg));
        paint_path(
            window,
            line,
            rgb(if done { 0x229674 } else { INK_DARK }).opacity(if is_major { 0.28 } else { 0.12 }),
        );
    }

    // Recessed empty well
    let mut well = PathBuilder::fill();
    push_arc(&mut well, c, out_r, -90., 270., true);
    push_arc(&mut well, c, in_r, 270., -90., false);
    well.close();
    paint_path(window, well, rgb(0xefede7));

    if done {
        // Complete emerald confirmation halo
        let mut ring = PathBuilder::fill();
        push_arc(&mut ring, c, out_r, -90., 270., true);
        push_arc(&mut ring, c, in_r, 270., -90., false);
        ring.close();
        paint_path(window, ring, rgb(0x229674).opacity(0.18));

        let mut stroke = PathBuilder::stroke(px(4.5));
        push_arc(&mut stroke, c, (out_r + in_r) * 0.5, -90., 270., true);
        paint_path(window, stroke, rgb(0x229674));
    } else {
        // Remaining orange ring unwinds smoothly clockwise as simulated cleanup runs!
        let start_deg = -90.0 + p * 360.0;
        let end_deg = 270.0;
        if end_deg - start_deg > 1.5 {
            let mut rem = PathBuilder::fill();
            push_arc(&mut rem, c, out_r, start_deg, end_deg, true);
            push_arc(&mut rem, c, in_r, end_deg, start_deg, false);
            rem.close();
            paint_path(window, rem, rgb(GOLD_BRAND));

            // Glowing sweep head bead
            let head = polar(c, (out_r + in_r) * 0.5, start_deg);
            disc(window, head, 8.5, rgb(GOLD_BRIGHT).opacity(0.32));
            disc(window, head, 4.0, rgb(0xffffff));
        }
    }
}
