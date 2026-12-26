//! A small reward for something that somebody did, such as ticking off what was to do or giving a heart: a few sparks or
//! hearts that fly out of the button and are gone again.

use std::{f32::consts::TAU, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, AnyElement, ElementId, Hsla, Pixels, div, point, px};

use crate::{Icon, motion::mix};

/// So short that whoever ticks off one thing after the other never waits for it.
const TIME: Duration = Duration::from_millis(520);

#[derive(Clone, Copy)]
pub enum Cheer {
    /// All around, for something round.
    Sparks(Hsla),
    /// Upwards, as if they were lighter than air.
    Hearts,
}

impl Cheer {
    fn count(self) -> usize {
        match self {
            Self::Sparks(_) => 9,
            Self::Hearts => 6,
        }
    }

    /// Where one of them goes, and how large it is at first, in parts of the radius of the button.
    fn flight(self, index: usize) -> (f32, f32, f32) {
        let turn = index as f32 / self.count() as f32;
        // Every other one is smaller and goes less far, so that it looks less like a clock.
        let odd = index % 2 == 1;
        match self {
            Self::Sparks(_) => (turn * TAU, if odd { 1.75 } else { 2.15 }, if odd { 0.2 } else { 0.29 }),
            Self::Hearts => {
                let share = index as f32 / (self.count() - 1) as f32;
                (TAU * mix(0.56, 0.94, share), if odd { 3.1 } else { 2.3 }, if odd { 0.62 } else { 0.84 })
            }
        }
    }

    fn draw(self, size: Pixels) -> AnyElement {
        match self {
            Self::Sparks(color) => div().size(size).rounded_full().bg(color).into_any_element(),
            Self::Hearts => Icon::Loved.size(size).painted().into_any_element(),
        }
    }
}

/// Lies over something `relative()` that is so large. `times` counts how often there was a reason since it is shown. It
/// starts whenever that is one more, and nothing is there as long as it is 0.
pub fn cheer(what: Cheer, times: usize, size: Pixels) -> Option<impl IntoElement> {
    let id = ElementId::from(("cheer", times));
    (times > 0).then(|| {
        div().absolute().size(size).top_0().left_0().with_animation(id, Animation::new(TIME), move |this, t| {
            if t >= 1. {
                return this;
            }
            let radius = size / 2.;
            // Fast at first, and slower the further they are.
            let far = 1. - (1. - t).powi(3);
            this.children((0..what.count()).map(|index| {
                let (angle, reach, large) = what.flight(index);
                let away = radius * mix(0.7, reach, far);
                let long = radius * large * (1. - t * t);
                let at = point(radius + away * angle.cos() - long / 2., radius + away * angle.sin() - long / 2.);
                div()
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .opacity((3. * (1. - t)).min(1.))
                    .child(what.draw(long.max(px(0.))))
            }))
        })
    })
}
