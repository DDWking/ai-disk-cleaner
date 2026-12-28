//! Positions are local to the white workspace, not screen or mouse coordinates.
use super::flow::*;
use gpui_kit::{Point, point};
use std::f32::consts::{PI, TAU};

pub type Pt = Point<f32>;

pub fn unit(t: f32) -> f32 {
    t.clamp(0., 1.)
}

pub(super) fn ease(t: f32) -> f32 {
    let t = unit(t);
    t * t * (3. - 2. * t)
}

fn mix(a: Pt, b: Pt, t: f32) -> Pt {
    a + (b - a) * t
}

pub(super) fn bezier([a, b, c, d]: [Pt; 4], t: f32) -> Pt {
    let t = unit(t);
    let ab = mix(a, b, t);
    let bc = mix(b, c, t);
    let cd = mix(c, d, t);
    mix(mix(ab, bc, t), mix(bc, cd, t), t)
}

#[derive(Clone, Copy)]
pub struct Slot {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub right: bool,
}

impl Slot {
    pub fn icon(self, size: f32) -> Pt {
        point(self.x + 4. + size * 0.5, self.y)
    }

    pub fn edge(self) -> Pt {
        point(if self.right { self.x } else { self.x + self.w }, self.y)
    }

    pub(super) fn tap(self) -> Pt {
        point(self.x + self.w * 0.42, self.y - 5.)
    }
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub w: f32,
    pub body: f32,
    pub title: f32,
    pub nav: f32,
    pub tools: f32,
    pub foot: f32,
    pub scale: f32,
    pub compact: bool,
    pub large: bool,
    pub center: Pt,
    pub icon: f32,
    pub col: f32,
    pub margin: f32,
}

impl Layout {
    pub fn new(w: f32, h: f32) -> Self {
        let compact = w < 1090. || h < 685.;
        let large = w >= 1450. && h >= 890.;
        let (title, nav, tools, foot, icon, margin) = if compact {
            (36., 45., 39., 30., 21., 12.)
        } else if large {
            (52., 66., 62., 44., 30., 25.)
        } else {
            (43., 54., 49., 36., 25., 18.)
        };
        let body = h - title - nav - tools - foot;
        let col = (w * 0.232).clamp(187., 430.);
        let free = w - (col + margin) * 2.;
        let scale = (free / 661.)
            .min((body / 760.).max(0.66))
            .min((body - 92.) / 456.)
            .min(1.22);
        let cy = (body * 0.315)
            .max(236. * scale)
            .min(body - 215. * scale - 93.);
        Self {
            w,
            body,
            title,
            nav,
            tools,
            foot,
            scale,
            compact,
            large,
            center: point(w * 0.5, cy),
            icon,
            col,
            margin,
        }
    }

    pub fn slot(self, index: usize, dense: bool) -> Slot {
        let right = index >= LEFT_COUNT;
        let row = if right { index - LEFT_COUNT } else { index };
        let pitch = self.body * if right { 0.081 } else { 0.077 };
        let step = if dense {
            (pitch * 0.86).max(29.).min(pitch)
        } else {
            pitch
        };
        Slot {
            x: if right {
                self.w - self.margin - self.col
            } else {
                self.margin
            },
            y: self.body * 0.056 + step * row as f32,
            w: self.col,
            h: (step * if self.col < 290. { 0.96 } else { 0.76 }).min(52.),
            right,
        }
    }

    pub fn caption_top(self) -> f32 {
        self.center.y + self.scale * 217.
    }

    pub fn actions_top(self) -> f32 {
        self.caption_top()
            + if self.large {
                46.
            } else if self.compact {
                31.
            } else {
                38.
            }
    }

    pub fn action_height(self) -> f32 {
        if self.large {
            60.
        } else if self.compact {
            44.
        } else {
            52.
        }
    }

    pub fn action_center(self) -> Pt {
        point(self.w / 2., self.actions_top() + self.action_height() / 2.)
    }

    pub fn analyze_center(self) -> Pt {
        let offset = if self.large { 186. } else { 170. };
        point(self.w / 2., self.body * 0.25 + offset)
    }

    pub fn target(self, i: usize, count: usize) -> Pose {
        // Arrange the upper layer a little further back. Leave both labels exposed.
        let (x, y, w, h, degrees) = match count {
            6 => [
                (-151., -60., 151., 135., -8.8),
                (9., -75., 150., 137., -3.5),
                (169., -77., 151., 136., 6.0),
                (-182., 81., 170., 155., 3.0),
                (4., 86., 169., 156., -8.8),
                (193., 63., 172., 155., -10.2),
            ][i],
            3 => [
                (-182., 8., 165., 158., -7.),
                (0., -10., 171., 164., 3.),
                (182., 6., 171., 160., -5.),
            ][i],
            2 => [(-103., 7., 180., 166., -6.), (102., -6., 180., 166., 6.)][i],
            _ => unreachable!("no card layout for group"),
        };
        Pose {
            pos: self.center + point(x, y) * self.scale,
            w: w * self.scale,
            h: h * self.scale,
            angle: degrees * PI / 180.,
        }
    }

    pub fn ring(self, t: f32, count: usize, offset: f32) -> Pt {
        let a = -0.64 - TAU * t;
        let (rx, ry, shear) = match count {
            6 => (311., 180., 84.),
            3 => (307., 147., 30.),
            _ => (261., 149., 28.),
        };
        let x = (rx + offset) * a.cos() + 3.3 * (a * 3. + 0.5).sin();
        let y = (ry + offset) * a.sin() - shear * a.cos() + 3. * (a * 4.).cos();
        self.center + point(x + 5., y) * self.scale
    }
}

#[derive(Clone, Copy)]
pub struct Pose {
    pub pos: Pt,
    pub w: f32,
    pub h: f32,
    pub angle: f32,
}

impl Pose {
    pub fn local(self, x: f32, y: f32) -> Pt {
        let (s, c) = self.angle.sin_cos();
        self.pos + point(x * c - y * s, x * s + y * c)
    }
}

#[derive(Clone, Copy)]
pub struct Card {
    pub id: usize,
    pub pose: Pose,
    pub icon: Pt,
    pub icon_size: f32,
    pub face: f32,
    pub line: [Pt; 4],
    pub trail: f32,
    pub opacity: f32,
}

impl Card {
    pub(super) fn fly(l: Layout, id: usize, slot: Slot, target: Pose, progress: f32) -> Self {
        let start = slot.icon(l.icon);
        let edge = slot.edge();
        let bend = if slot.right { -1. } else { 1. };
        let line = [
            edge,
            edge + point(86. * bend, 0.) * l.scale,
            target.pos - point(122. * bend, 45. * bend) * l.scale,
            target.pos,
        ];
        let t = ease(progress);
        let exit = if slot.right { 0.09 } else { 0.39 };
        let trail = unit((t - exit) / (1. - exit));
        let pos = if t < exit {
            mix(start, edge, t / exit)
        } else {
            bezier(line, trail)
        };
        let face = ease((progress - 0.17) / 0.50);
        let scale = 0.22 + t * 0.78 + 0.08 * (PI * t).sin();
        let pose = Pose {
            pos,
            w: target.w * scale,
            h: target.h * scale,
            angle: target.angle * t - bend * 0.11 * (PI * t).sin(),
        };
        let icon = pose.local(0., -0.165 * pose.h * face);
        let icon_size = l.icon + (target.h * 0.45 - l.icon) * t;
        Self {
            id,
            pose,
            icon,
            icon_size,
            face,
            line,
            trail,
            opacity: 1.,
        }
    }

    fn collect(&mut self, action: Pt, t: f32) {
        let t = ease(t);
        let pos = self.pose.pos;
        let bend = (pos.x - action.x) * 0.3;
        self.pose.pos = bezier(
            [
                pos,
                pos + point(bend, -44.),
                action + point(0., -72.),
                action,
            ],
            t,
        );
        let scale = 1. - 0.93 * t;
        self.pose.w *= scale;
        self.pose.h *= scale;
        self.pose.angle *= 1. - t;
        self.icon = self.pose.local(0., -0.165 * self.pose.h);
        self.icon_size *= scale;
        self.trail = 1. - t;
        self.opacity = 1. - ease((t - 0.58) / 0.42);
    }
}

pub struct Scene {
    pub cards: Vec<Card>,
    pub tip: Pt,
    pub cursor_alpha: f32,
    pub draw: f32,
    pub fade: f32,
    pub tap: Option<usize>,
    pub pulse: f32,
    pub count: usize,
    pub closing: bool,
}

impl Scene {
    pub fn frame(l: Layout, slots: &[Slot], flow: &Flow, t: f32) -> Option<Self> {
        if !matches!(flow.phase, Phase::Gather | Phase::Ready | Phase::Release(_)) {
            return None;
        }
        let group = flow.group()?;
        let n = group.ids.len();
        let close = matches!(flow.phase, Phase::Release(_));
        let depart = if close { t / RELEASE } else { 0. };
        let mut cards = Vec::with_capacity(n);
        let mut tap = None;
        let mut pulse = 0.;
        let mut tip = if flow.history.is_empty() {
            l.analyze_center()
        } else {
            l.action_center()
        };
        let start = circle_start(n);
        let time = if flow.phase == Phase::Gather {
            t
        } else {
            start + DRAW + 1.
        };
        let draw = ease((time - start) / DRAW);
        for (i, &id) in group.ids.iter().enumerate() {
            let slot = slots[id];
            let delta = time - (i as f32 * BEAT + TAP);
            let pointer = slot.tap();
            if delta >= 0. {
                tip = pointer;
            } else if delta > -TAP {
                let middle = mix(tip, pointer, 0.54);
                let control = point(middle.x, (middle.y - 94. * l.scale).max(18.));
                tip = bezier([tip, control, control, pointer], ease(1. + delta / TAP));
            }
            if (-0.12..0.22).contains(&delta) {
                tap = Some(id);
                pulse = (PI * (delta + 0.12) / 0.34).sin().max(0.);
            }
            if delta <= 0. {
                continue;
            }
            let leave = unit((depart - 0.042 * i as f32) / 0.78);
            let destination = match flow.phase {
                Phase::Release(Exit::Decide(Choice::Trash)) => {
                    Some(l.action_center() - point(if l.compact { 78. } else { 92. }, 0.))
                }
                Phase::Release(Exit::Decide(Choice::Archive)) => {
                    Some(l.action_center() + point(if group.cleanable { 24. } else { -41. }, 0.))
                }
                _ => None,
            };
            let progress = if close && destination.is_none() {
                1. - leave
            } else {
                unit(delta / FLIGHT)
            };
            if progress > 0. {
                let mut card = Card::fly(l, id, slot, l.target(i, n), progress);
                if let Some(target) = destination {
                    card.collect(target, leave);
                }
                cards.push(card);
            }
        }
        let last = start - FLIGHT - 0.10;
        if time > last {
            let to_ring = l.ring(0., n, 0.);
            let park = to_ring + point(3., -25.) * l.scale;
            tip = if time < start {
                bezier(
                    [tip, tip - point(0., 95.), to_ring + point(65., 0.), to_ring],
                    ease((time - last - 0.17) / (start - last - 0.17)),
                )
            } else {
                mix(
                    l.ring(draw, n, 0.),
                    park,
                    ease((time - start - DRAW) / 0.26),
                )
            };
        }
        Some(Self {
            cards,
            tip,
            cursor_alpha: ease(time / 0.17) * (1. - ease(depart * 3.)),
            draw,
            fade: 1. - ease(depart * 2.65),
            tap,
            pulse,
            count: n,
            closing: close,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_fits_compact_and_wide_windows() {
        for (w, h) in [
            (850., 540.),
            (960., 680.),
            (1090., 685.),
            (1280., 800.),
            (1586., 992.),
            (1920., 1080.),
        ] {
            let l = Layout::new(w, h);
            assert!(l.actions_top() + l.action_height() <= l.body);
            for i in 0..6 {
                let target = l.target(i, 6);
                for x in [-0.5, 0.5] {
                    for y in [-0.5, 0.5] {
                        let corner = target.local(x * target.w, y * target.h);
                        assert!(corner.x >= l.margin + l.col && corner.x <= w - l.col - l.margin);
                        assert!(corner.y > 0. && corner.y < l.caption_top());
                    }
                }
            }
        }
    }

    #[test]
    fn card_and_pointer_paths_have_continuous_ends() {
        let l = Layout::new(1280., 800.);
        let slots = (0..FILES.len())
            .map(|i| l.slot(i, false))
            .collect::<Vec<_>>();
        let mut f = Flow::new(Phase::Gather);
        let mut prev = l.analyze_center();
        for tick in 0..660 {
            let s = Scene::frame(l, &slots, &f, tick as f32 / 100.).unwrap();
            let distance = s.tip - prev;
            assert!(distance.x.hypot(distance.y) < 45., "jump at {tick}");
            prev = s.tip;
        }
        for (i, &id) in GROUPS[0].ids.iter().enumerate() {
            let pose = l.target(i, 6);
            assert_eq!(
                Card::fly(l, id, slots[id], pose, 0.).icon,
                slots[id].icon(l.icon)
            );
            let stop = Card::fly(l, id, slots[id], pose, 1.).pose.pos;
            assert!((stop.x - pose.pos.x).abs() + (stop.y - pose.pos.y).abs() < 0.001);
        }
        f.enter(Phase::Release(Exit::Decide(Choice::Keep)));
        assert!(
            Scene::frame(l, &slots, &f, RELEASE)
                .unwrap()
                .cards
                .is_empty()
        );
    }
}
