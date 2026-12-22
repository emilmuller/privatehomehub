//! What the AI looks like: a small warm light, like a lamp in a window of the home. It rests when there is nothing to
//! do, and comes alive while the AI works.

use std::{
    f32::consts::TAU,
    sync::LazyLock,
    time::{Duration, Instant},
};

use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, BoxShadow, ElementId, Hsla, Pixels, Window, div, linear_color_stop, linear_gradient, px, relative, rgb, white,
};

/// The colours of the light. Everything that belongs to the AI is drawn in them, whatever the accent colour is.
pub mod glow {
    use super::*;

    pub fn amber() -> Hsla {
        rgb(0xffb35c).into()
    }

    pub fn rose() -> Hsla {
        rgb(0xff6f7d).into()
    }

    pub fn violet() -> Hsla {
        rgb(0x9a7bff).into()
    }
}

/// The light itself.
#[derive(IntoElement)]
pub struct Light {
    id: ElementId,
    size: Pixels,
    is_working: bool,
}

impl Light {
    pub fn new(id: impl Into<ElementId>, size: Pixels) -> Self {
        Self { id: id.into(), size, is_working: false }
    }

    /// Makes it breathe and turn. That draws the view it is in again and again, so only while it says something.
    pub fn working(mut self, is_working: bool) -> Self {
        self.is_working = is_working;
        self
    }
}

/// All lights move together.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

impl RenderOnce for Light {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let settle = Transition::new(Duration::from_millis(500));
        let target = if self.is_working { 1.0_f32 } else { 0.0 };
        let life = transition((self.id.clone(), "life"), target, settle, window, cx);
        let moves = life > 0.0 && !cx.reduce_motion();
        if moves {
            window.request_animation_frame();
        }
        let time = if moves { START.elapsed().as_secs_f32() } else { 0.0 };
        // How far along something is that takes this many seconds.
        let turn = |seconds: f32| (time / seconds).fract();
        let breath = (turn(2.4) * TAU).sin() * life;
        let size = self.size;
        let halo = |color: Hsla, angle: f32, opacity: f32| {
            let (y, x) = (angle * TAU).sin_cos();
            let reach = size * (0.10 + 0.05 * life);
            BoxShadow::new(reach * x, reach * y, color.opacity(opacity * (0.75 + 0.25 * life) + 0.08 * breath))
                .blur_radius(size * (0.55 + 0.14 * breath + 0.1 * life))
        };
        let round = turn(3.2);

        div().id(self.id).relative().flex_none().size(size).child(
            div()
                .absolute()
                .inset(size * (0.07 - 0.05 * breath))
                .rounded_full()
                .bg(linear_gradient(
                    150. + 360. * turn(4.0),
                    linear_color_stop(glow::amber(), 0.08),
                    linear_color_stop(glow::rose(), 0.92),
                ))
                .shadow(vec![
                    halo(glow::amber(), round + 0.55, 0.42),
                    halo(glow::rose(), round + 0.9, 0.34),
                    halo(glow::violet(), round + 0.2, 0.36),
                ])
                // A second colour drifts over the first one, which makes it look round and never quite the same.
                .child(div().absolute().inset_0().rounded_full().bg(linear_gradient(
                    330. - 360. * turn(5.6),
                    linear_color_stop(glow::violet().opacity(0.95), 0.),
                    linear_color_stop(glow::violet().opacity(0.), 0.72),
                )))
                // Where it is brightest.
                .child(div().absolute().left(relative(0.34)).top(relative(0.28)).size(px(1.)).rounded_full().shadow(
                    vec![
                        BoxShadow::new(px(0.), px(0.), white().opacity(0.85))
                            .blur_radius(size * 0.26)
                            .spread_radius(size * 0.1),
                    ],
                )),
        )
    }
}

/// A soft shine behind something, as if the light were just out of sight. Goes into a `relative` element, first.
pub fn shine(color: Hsla, width: Pixels, opacity: f32) -> impl IntoElement {
    div()
        .w(width)
        .h(width * 0.36)
        .rounded_full()
        .shadow(vec![BoxShadow::new(px(0.), px(0.), color.opacity(opacity)).blur_radius(width * 0.42)])
}
