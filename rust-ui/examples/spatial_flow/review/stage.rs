//! Reuses the spatial flow's flying file cards and AI pointer inside the product shell.
use super::*;
use crate::{
    flow::{FILES, Flow, LEFT_COUNT},
    paint,
    scene::{Layout, Scene, Slot},
};

pub(super) fn stage_layout(width: f32, height: f32) -> (Layout, Vec<Slot>) {
    let margin = (width * 0.014).clamp(10., 18.);
    let col = (width * 0.235).clamp(178., 264.);
    let icon = if height < 400. { 16. } else { 18. };
    let free = (width - (col + margin) * 2.).max(260.);
    let usable_center_h = (height - 48.).max(240.);
    let scale = (free / 655.).min(usable_center_h / 420.).clamp(0.50, 1.05);
    let center = point(width * 0.5, (height - 34.) * 0.5);

    let layout = Layout {
        w: width,
        body: height,
        title: 0.,
        nav: 0.,
        tools: 0.,
        foot: 0.,
        scale,
        compact: width < 920. || height < 420.,
        large: width >= 1180. && height >= 520.,
        center,
        icon,
        col,
        margin,
    };

    let top_pad = 10.;
    let avail_h = (height - 20.).max(260.);
    let left_step = avail_h / LEFT_COUNT as f32;
    let right_step = (avail_h / 10.5).min(left_step * 1.15);
    let slots = (0..FILES.len())
        .map(|index| {
            let right = index >= LEFT_COUNT;
            let row_idx = if right { index - LEFT_COUNT } else { index };
            let step = if right { right_step } else { left_step };
            let h = (step - 4.).clamp(22., 34.);
            let x = if right { width - margin - col } else { margin };
            Slot {
                x,
                y: top_pad + step * (row_idx as f32 + 0.5),
                w: col,
                h,
                right,
            }
        })
        .collect();

    (layout, slots)
}

pub(super) fn spatial_stage(
    flow: &Flow,
    icons: &[Arc<Image>],
    pointer: &Arc<Image>,
    time: f32,
    width: f32,
    height: f32,
) -> Div {
    let (layout, slots) = stage_layout(width, height);
    let Some(scene) = Scene::frame(layout, &slots, flow, time) else {
        return div().size_full();
    };

    let mut base = div().absolute().size_full();
    for (id, slot) in slots.iter().copied().enumerate() {
        let file = &FILES[id];
        let icon = icons[id].clone();
        let flight = scene.cards.iter().find(|card| card.id == id);
        let vacancy = flight.map_or(0., |card| card.face);
        let tap = scene.tap == Some(id);
        let edge = if slot.right {
            BLUE
        } else if crate::flow::group_of(id).is_some() {
            AMBER
        } else {
            0x8c8a83
        };
        let mut cell = div()
            .absolute()
            .left(px(slot.x))
            .top(px(slot.y - slot.h * 0.5))
            .w(px(slot.w))
            .h(px(slot.h));
        if vacancy > 0. {
            cell = cell.child(
                div()
                    .absolute()
                    .size_full()
                    .rounded(px(5.))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(0xd5c9b8))
                    .opacity(vacancy),
            );
        }
        if vacancy < 1. {
            cell = cell.child(
                row()
                    .size_full()
                    .px(px(7.))
                    .gap(px(6.))
                    .rounded(px(5.))
                    .bg(rgb(if tap { 0xffefdc } else { WHITE }).opacity(0.92))
                    .border_1()
                    .border_color(rgb(if tap { ORANGE } else { 0xe9e4dd }))
                    .opacity(1. - vacancy)
                    .child(picture(&icon, layout.icon))
                    .child(
                        label(file.name, 10.5, INK)
                            .font_weight(FontWeight::MEDIUM)
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate(),
                    )
                    .child(
                        label(capacity(file.kb), 9., MUTED)
                            .flex_shrink_0()
                            .whitespace_nowrap(),
                    )
                    .child(
                        div()
                            .size(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(edge)),
                    ),
            );
        }
        base = base.child(cell);
    }

    let scene = std::rc::Rc::new(scene);
    let trails_scene = scene.clone();
    let s = layout.scale.max(0.62) * (1. - scene.pulse * 0.16);
    base = base.child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint::trails(window, bounds.origin, &trails_scene, layout);
            },
        )
        .absolute()
        .size_full(),
    );

    for &card in &scene.cards {
        if card.opacity <= 0. {
            continue;
        }
        let icon = icons[card.id].clone();
        let side = card.icon_size;
        base = base.child(
            div()
                .absolute()
                .size_full()
                .opacity(card.opacity)
                .when(card.face > 0., |d| {
                    d.child(
                        div().absolute().size_full().opacity(card.face).child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    paint::face(window, bounds.origin, card, false);
                                },
                            )
                            .size_full(),
                        ),
                    )
                })
                .child(
                    img(ImageSource::Image(icon))
                        .absolute()
                        .left(px(card.icon.x - side * 0.5))
                        .top(px(card.icon.y - side * 0.5))
                        .size(px(side)),
                ),
        );
    }

    let cursor_scene = scene.clone();
    base.child(
        img(ImageSource::Image(pointer.clone()))
            .absolute()
            .left(px(scene.tip.x - 18. * s))
            .top(px(scene.tip.y - 16. * s))
            .w(px(68. * s))
            .h(px(81. * s))
            .opacity(scene.cursor_alpha),
    )
    .child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint::cursor(window, bounds.origin, &cursor_scene, s);
            },
        )
        .absolute()
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::{FILES, stage_layout};

    #[test]
    fn embedded_stage_slots_and_cards_fit_without_overlap_or_missing_labels() {
        for (w, h) in [(828., 359.), (1036., 377.), (1236., 560.)] {
            let (layout, slots) = stage_layout(w, h);
            assert_eq!(slots.len(), FILES.len());

            for side in [false, true] {
                let col_slots: Vec<_> = slots.iter().copied().filter(|s| s.right == side).collect();
                for pair in col_slots.windows(2) {
                    let prev_bottom = pair[0].y + pair[0].h * 0.5;
                    let next_top = pair[1].y - pair[1].h * 0.5;
                    assert!(
                        prev_bottom <= next_top + 0.01,
                        "row overlap at ({w}, {h}), side={side}: {prev_bottom} > {next_top}"
                    );
                }
                for s in col_slots {
                    assert!(s.h >= 22., "row too short at ({w}, {h}): {}", s.h);
                    assert!(s.x >= 0. && s.x + s.w <= w + 0.01);
                    assert!(s.y - s.h * 0.5 >= 0. && s.y + s.h * 0.5 <= h + 0.01);
                }
            }

            let left_edge = layout.margin + layout.col;
            let right_edge = w - layout.margin - layout.col;
            for i in 0..6 {
                let pose = layout.target(i, 6);
                assert!(
                    pose.w > 76.,
                    "card {i} too narrow for label at ({w}, {h}): {}",
                    pose.w
                );
                for x in [-0.5, 0.5] {
                    for y in [-0.5, 0.5] {
                        let corner = pose.local(x * pose.w, y * pose.h);
                        assert!(
                            corner.x >= left_edge && corner.x <= right_edge,
                            "card {i} overlaps column at ({w}, {h}): x={}, bounds=[{left_edge}, {right_edge}]",
                            corner.x
                        );
                        assert!(
                            corner.y >= 0. && corner.y <= h - 34.,
                            "card {i} vertically out of bounds at ({w}, {h}): y={}, max={}",
                            corner.y,
                            h - 34.
                        );
                    }
                }
            }
        }
    }
}
