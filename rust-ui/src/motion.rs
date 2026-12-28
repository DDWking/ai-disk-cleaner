use gpui_kit::{
    App, Window,
    base::motion::{Easing, Transition, TransitionId, transition},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub const SLIDE: Easing = Easing::CubicBezier {
    x1: 0.2,
    y1: 0.8,
    x2: 0.3,
    y2: 1.,
};
pub const DRAWER: Easing = Easing::CubicBezier {
    x1: 0.25,
    y1: 0.65,
    x2: 0.3,
    y2: 1.,
};
pub const CHECK: Easing = Easing::CubicBezier {
    x1: 0.18,
    y1: 0.75,
    x2: 0.25,
    y2: 1.,
};

// GPUI retains a channel only while its element is mounted. Rows outside the
// virtual viewport therefore cost nothing, even when clearing a large selection.
pub fn tween(
    id: impl Into<TransitionId>,
    target: f32,
    ms: u64,
    curve: Easing,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition(
        id,
        target,
        Transition::new(Duration::from_millis(ms)).easing(curve),
        window,
        cx,
    )
}

#[derive(Default)]
pub struct Reveal {
    offset: (f32, f32),
    started: Option<Instant>,
}

#[derive(Default)]
pub struct Offset {
    pub x: f32,
    pub y: f32,
    pub fade: f32,
}

impl Reveal {
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            offset: (x, y),
            started: None,
        }
    }

    // Start on the first frame with actual data, not on the navigation click.
    pub fn frame(&mut self, window: &mut Window, cx: &App) -> Offset {
        if cx.reduce_motion() || self.offset == (0., 0.) {
            *self = Self::default();
            return Offset::default();
        }
        let now = cx.background_executor().now();
        let elapsed = now.saturating_duration_since(*self.started.get_or_insert(now));
        if elapsed >= Duration::from_millis(180) {
            *self = Self::default();
            return Offset::default();
        }
        window.request_animation_frame();
        let remaining = 1. - SLIDE.sample(elapsed.as_secs_f32() / 0.18);
        Offset {
            x: self.offset.0 * remaining,
            y: self.offset.1 * remaining,
            fade: 0.48 * remaining,
        }
    }
}

pub fn navigation(from: &Path, to: &Path) -> Reveal {
    if from == to || from.as_os_str().is_empty() || to.as_os_str().is_empty() {
        Reveal::new(0., 6.)
    } else if to.starts_with(from) {
        Reveal::new(18., 0.)
    } else if from.starts_with(to) {
        Reveal::new(-18., 0.)
    } else {
        Reveal::new(if to > from { 12. } else { -12. }, 0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn entering_and_returning_follow_hierarchy_even_across_multiple_levels() {
        let root = Path::new("work");
        let nested = root.join("photos").join("archive");
        let enter = navigation(root, &nested).offset;
        let back = navigation(&nested, root).offset;
        assert!(enter.0 > 0. && back.0 == -enter.0);
        assert_eq!(navigation(root, root).offset.0, 0.);
        assert_eq!(navigation(Path::new(""), root).offset.0, 0.);
    }
}
