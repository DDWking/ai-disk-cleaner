//! Native GPUI paths for the ink, and shaped text on each moving card.
use super::flow::{FILES, capacity};
use super::scene::{Card, Layout, Pose, Pt, Scene};
use super::{INK, ORANGE, WHITE};
use gpui_kit::*;
use std::f32::consts::{PI, TAU};

fn at(origin: Point<Pixels>, p: Pt) -> Point<Pixels> {
    origin + point(px(p.x), px(p.y))
}

fn paint(w: &mut Window, path: PathBuilder, color: Rgba) {
    if let Ok(path) = path.build() {
        w.paint_path(path, color);
    }
}

fn disc(w: &mut Window, c: Point<Pixels>, radius: f32, color: Rgba) {
    w.paint_quad(
        fill(
            Bounds::new(
                c - point(px(radius), px(radius)),
                size(px(radius * 2.), px(radius * 2.)),
            ),
            color,
        )
        .corner_radii(px(radius)),
    );
}

pub fn trails(w: &mut Window, origin: Point<Pixels>, scene: &Scene, layout: Layout) {
    for card in &scene.cards {
        let t = card.trail;
        if t <= 0. {
            continue;
        }
        // A partial cubic, cut at the same parameter as the flying icon.
        let [a, b, c, d] = card.line;
        let lerp = |a: Pt, b: Pt| a + (b - a) * t;
        let ab = lerp(a, b);
        let bc = lerp(b, c);
        let abc = lerp(ab, bc);
        let end = lerp(abc, lerp(bc, lerp(c, d)));
        let mut path = PathBuilder::stroke(px(1.14)).dash_array(&[px(3.6), px(4.)]);
        path.move_to(at(origin, a));
        path.cubic_bezier_to(at(origin, end), at(origin, ab), at(origin, abc));
        paint(
            w,
            path,
            rgb(ORANGE).opacity(if scene.closing { t * 0.62 } else { 0.62 }),
        );
        disc(w, at(origin, a), 4.4 * layout.scale.max(0.75), rgb(ORANGE));
    }
    if scene.draw > 0. && scene.fade > 0. {
        // Variable-pressure ribbon plus the finer, slightly wandering dry edge.
        let mut ink = PathBuilder::fill();
        let steps = (scene.draw * 178.).ceil() as usize;
        for i in (0..=steps).chain((0..=steps).rev().map(|i| i + steps + 1)) {
            let t = scene.draw * (i % (steps + 1)) as f32 / steps as f32;
            let pressure =
                1.15 + 0.94 * (TAU * 3. * t + 0.45).cos() + 0.65 * (TAU * t + 0.85).sin().abs();
            let width = (pressure + 0.42) * if i <= steps { 1. } else { -1. };
            let p = at(origin, layout.ring(t, scene.count, width));
            if i == 0 {
                ink.move_to(p);
            } else {
                ink.line_to(p);
            }
        }
        ink.close();
        paint(w, ink, rgb(ORANGE).opacity(scene.fade));
        let mut pen = PathBuilder::stroke(px(0.94 * layout.scale.max(0.77)));
        for i in 0..=steps {
            let t = scene.draw * i as f32 / steps as f32;
            let p = at(
                origin,
                layout.ring(t, scene.count, 3.2 * (17. * t).sin() + 1.1),
            );
            if i == 0 {
                pen.move_to(p);
            } else {
                pen.line_to(p);
            }
        }
        paint(w, pen, rgb(ORANGE).opacity(0.53 * scene.fade));
    }
}

pub fn cursor(w: &mut Window, origin: Point<Pixels>, scene: &Scene, scale: f32) {
    let tip = at(origin, scene.tip);
    if scene.pulse > 0. {
        let r = scale * (7. + 14. * scene.pulse);
        let mut path = PathBuilder::stroke(px(2.));
        for i in 0..=36 {
            let a = i as f32 * TAU / 36.;
            let p = tip + point(px(r * a.cos()), px(r * a.sin()));
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        paint(w, path, rgb(ORANGE).opacity(scene.pulse));
    }
    let alpha = scene.pulse.max(scene.draw.powi(14)) * scene.cursor_alpha;
    if alpha > 0.01 {
        for a in [1.13, 1.43, 1.69] {
            let dir = point((PI * a).cos(), (PI * a).sin());
            let start = at(tip, dir * (13. * scale));
            let end = at(tip, dir * (23. * scale));
            let mut path = PathBuilder::stroke(px(4. * scale));
            path.move_to(start);
            path.line_to(end);
            paint(w, path, rgb(ORANGE).opacity(alpha));
            for p in [start, end] {
                disc(w, p, 2. * scale, rgb(ORANGE).opacity(alpha));
            }
        }
    }
}

fn outline(origin: Point<Pixels>, pose: Pose, mut path: PathBuilder) -> PathBuilder {
    let (x, y) = (pose.w / 2., pose.h / 2.);
    let r = pose.w * 0.075;
    let p = |x, y| at(origin, pose.local(x, y));
    path.move_to(p(-x + r, -y));
    path.line_to(p(x - r, -y));
    path.curve_to(p(x, -y + r), p(x, -y));
    path.line_to(p(x, y - r));
    path.curve_to(p(x - r, y), p(x, y));
    path.line_to(p(-x + r, y));
    path.curve_to(p(-x, y - r), p(-x, y));
    path.line_to(p(-x, -y + r));
    path.curve_to(p(-x + r, -y), p(-x, -y));
    path.close();
    path
}

fn caption(w: &mut Window, origin: Point<Pixels>, pose: Pose, label: SharedString, is_name: bool) {
    let color = rgb(if is_name { INK } else { 0x687489 }).into();
    let mut run = w.text_style().to_run(label.len());
    run.font.family = "Segoe UI".into();
    run.font.weight = if is_name {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::MEDIUM
    };
    let mut font = if is_name {
        (pose.w * 0.104).max(10.4)
    } else {
        (pose.w * 0.09).max(10.)
    };
    let mut line =
        w.text_system()
            .shape_line(label.clone(), px(font), std::slice::from_ref(&run), None);
    let available = pose.w * 0.91;
    if f32::from(line.width) > available {
        font *= available / f32::from(line.width);
        line = w.text_system().shape_line(label, px(font), &[run], None);
    }
    let baseline = pose.h * if is_name { 0.203 } else { 0.364 };
    // GPUI rotates SVGs, but not a text div. Place real shaped glyphs on the sloping baseline.
    for run in &line.runs {
        for glyph in &run.glyphs {
            let pos = pose.local(
                f32::from(glyph.position.x - line.width / 2.),
                baseline + f32::from(glyph.position.y),
            );
            let _ = w.paint_glyph(at(origin, pos), run.font_id, glyph.id, px(font), color);
        }
    }
}

pub fn face(w: &mut Window, origin: Point<Pixels>, card: Card, focused: bool) {
    let pose = card.pose;
    let scale = pose.w / 162.;
    let shadow = Bounds::new(
        at(origin, pose.pos - point(pose.w * 0.48, pose.h * 0.46)),
        size(px(pose.w * 0.96), px(pose.h * 0.96)),
    );
    w.paint_drop_shadows(
        shadow,
        Corners::all(px(scale * 14.)),
        &[
            BoxShadow::new(
                px(2. * scale),
                px(15. * scale),
                rgb(0x23283a).opacity(0.155).into(),
            )
            .blur_radius(px(24. * scale)),
            BoxShadow::new(
                px(1. * scale),
                px(5. * scale),
                rgb(0x362615).opacity(0.052).into(),
            )
            .blur_radius(px(10. * scale)),
        ],
    );
    paint(w, outline(origin, pose, PathBuilder::fill()), rgb(WHITE));
    paint(
        w,
        outline(
            origin,
            pose,
            PathBuilder::stroke(px(if focused { 1.8 } else { 0.9 })),
        ),
        rgb(if focused { ORANGE } else { 0xedeff3 }),
    );
    if pose.w > 76. {
        let file = &FILES[card.id];
        caption(w, origin, pose, file.name.into(), true);
        caption(w, origin, pose, capacity(file.kb).into(), false);
    }
}
