//! What the AI looks like: a small warm light, like a lamp in a window of the home. It rests when there is nothing to
//! do, and comes alive while the AI works. A picture that the family chose for it lies in front of the light.

use std::{
    f32::consts::TAU,
    sync::LazyLock,
    time::{Duration, Instant},
};

use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, BoxShadow, ElementId, Hsla, ObjectFit, Pixels, Window, div, img, linear_color_stop, linear_gradient, px,
    relative, rgb, white,
};
use uuid::Uuid;

use crate::faces::face;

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
    person: Option<Uuid>,
    is_working: bool,
}

impl Light {
    pub fn new(id: impl Into<ElementId>, size: Pixels) -> Self {
        Self { id: id.into(), size, person: None, is_working: false }
    }

    /// The light, or the picture of `person` if there is one, with as much room as an [`Avatar`](crate::Avatar) takes.
    pub fn in_place_of(id: impl Into<ElementId>, person: Uuid, size: Pixels) -> Self {
        Self { person: Some(person), ..Self::new(id, size) }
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
        let round = turn(3.2);
        let place = div().id(self.id).relative().flex().flex_none().items_center().justify_center().size(self.size);
        let picture = self.person.and_then(|person| face(person, self.size.as_f32() * window.scale_factor(), cx));
        // It needs some room to shine, and a picture does not.
        let size = if self.person.is_some() && picture.is_none() { self.size * 0.72 } else { self.size };
        // Behind a picture there is only a little of it, unless it works.
        let strength = if picture.is_some() { 0.35 + 0.65 * life } else { 0.75 + 0.25 * life };
        let spread = if picture.is_some() { 0.18 + 0.2 * life } else { 0.55 + 0.1 * life };
        let halo = |color: Hsla, angle: f32, opacity: f32| {
            let (y, x) = (angle * TAU).sin_cos();
            let reach = size * (if picture.is_some() { 0.03 } else { 0.10 } + 0.05 * life);
            BoxShadow::new(reach * x, reach * y, color.opacity(opacity * strength + 0.08 * breath))
                .blur_radius(size * (spread + 0.14 * breath))
        };
        let shine = vec![
            halo(glow::amber(), round + 0.55, 0.42),
            halo(glow::rose(), round + 0.9, 0.34),
            halo(glow::violet(), round + 0.2, 0.36),
        ];
        if let Some(picture) = picture {
            let picture = img(picture).size_full().rounded_full().object_fit(ObjectFit::Cover);
            return place.child(div().size(size).rounded_full().shadow(shine).child(picture));
        }

        place.child(
            div().relative().size(size).child(
                div()
                    .absolute()
                    .inset(size * (0.07 - 0.05 * breath))
                    .rounded_full()
                    .bg(linear_gradient(
                        150. + 360. * turn(4.0),
                        linear_color_stop(glow::amber(), 0.08),
                        linear_color_stop(glow::rose(), 0.92),
                    ))
                    .shadow(shine)
                    // A second colour drifts over the first one, which makes it look round and never quite the same.
                    .child(div().absolute().inset_0().rounded_full().bg(linear_gradient(
                        330. - 360. * turn(5.6),
                        linear_color_stop(glow::violet().opacity(0.95), 0.),
                        linear_color_stop(glow::violet().opacity(0.), 0.72),
                    )))
                    // Where it is brightest.
                    .child(
                        div().absolute().left(relative(0.34)).top(relative(0.28)).size(px(1.)).rounded_full().shadow(
                            vec![
                                BoxShadow::new(px(0.), px(0.), white().opacity(0.85))
                                    .blur_radius(size * 0.26)
                                    .spread_radius(size * 0.1),
                            ],
                        ),
                    ),
            ),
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
