//! How things move. Everything answers at once and settles quickly: nothing here ever makes anybody wait.
//!
//! What follows the pointer or can change its mind halfway is a spring. What appears once is an animation. When the
//! system is set to show no animations, gpui goes straight to the end of all of them.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationElement, AnimationExt, App, Context, ElementId, Entity, SpringAnimation,
    SpringAnimationElement, SpringConfig, Window, anchored, px,
};

/// For what lights up under the pointer.
pub const TOUCH: SpringConfig = SpringConfig::new(1400., 75., 1.);
/// For what glides from one place to another, with a hint of life at the end.
pub const GLIDE: SpringConfig = SpringConfig::new(620., 42., 1.);
/// A page, or anything else that takes the place of something.
pub const PAGE: Duration = Duration::from_millis(190);
/// Something small that floats next to what opened it. It can be used from the first moment.
const OPEN: Duration = Duration::from_millis(120);
/// Coming home: slower, because it happens once.
pub const ARRIVE: Duration = Duration::from_millis(420);
/// Between one thing and the next, when several things appear together.
const STAGGER: Duration = Duration::from_millis(28);

/// Fast at first, then gently to a stop.
pub fn settle(t: f32) -> f32 {
    1. - (1. - t).powi(4)
}

pub trait Rise: IntoElement + Styled + 'static {
    /// Fades in and rises a little, once for every new `id`. Things with a higher `turn` follow a moment later.
    fn rise(self, id: impl Into<ElementId>, turn: usize) -> AnimationElement<Self> {
        self.rise_for(PAGE, 8., id, turn)
    }

    fn rise_for(
        self,
        duration: Duration,
        height: f32,
        id: impl Into<ElementId>,
        turn: usize,
    ) -> AnimationElement<Self> {
        // Whoever is far down a list does not have to wait for all the others.
        let wait = STAGGER * u32::try_from(turn.min(8)).unwrap_or(8);
        let whole = duration + wait;
        let start = wait.as_secs_f32() / whole.as_secs_f32();
        self.with_animation(
            id,
            Animation::new(whole).with_easing(move |t| settle(((t - start) / (1. - start)).max(0.))),
            move |this, t| this.opacity(t).relative().top(px(height * (1. - t))),
        )
    }
}

impl<E: IntoElement + Styled + 'static> Rise for E {}

/// For what says that something takes a while. Most things are done before it starts, and what only flashes looks like a
/// fault.
pub(crate) trait Late: IntoElement + 'static {
    /// `draw` gets 0 for the first moment, and then goes to 1.
    fn late(self, id: impl Into<ElementId>, draw: impl Fn(Self, f32) -> Self + 'static) -> AnimationElement<Self> {
        const WAIT: f32 = 0.6;
        self.with_animation(id, Animation::new(Duration::from_millis(500)), move |this, t| {
            draw(this, ((t - WAIT) / (1. - WAIT)).max(0.))
        })
    }
}

impl<E: IntoElement + 'static> Late for E {}

/// Goes beside an SVG with a [`TimedTransformation`](gpui_kit::TimedTransformation), which the graphics card moves without
/// anything being drawn again. A list that somebody scrolls keeps a picture of its rows, and nothing moves in a picture. It
/// takes none of a row that has an anchored element in it, and this is an empty one.
pub(crate) fn moves_in_lists() -> impl IntoElement {
    anchored()
}

pub(crate) trait Opens: Rise {
    /// Comes out of whatever opened it, which is above it, or below it if it goes `up`.
    fn opens(self, up: bool) -> AnimationElement<Self> {
        self.rise_for(OPEN, if up { 6. } else { -6. }, "opens", 0)
    }
}

impl<E: Rise> Opens for E {}

pub trait Fades: IntoElement + Styled + 'static {
    /// Is there or not, and goes softly from one to the other. It keeps its place either way.
    fn shown(self, id: impl Into<ElementId>, is_shown: bool) -> SpringAnimationElement<Self> {
        let target = if is_shown { 1.0_f32 } else { 0.0 };
        self.with_spring(id, SpringAnimation::new(TOUCH).to(target), |this, t| this.opacity(t.clamp(0., 1.)))
    }
}

impl<E: IntoElement + Styled + 'static> Fades for E {}

/// Whether the pointer is over a control.
pub(crate) fn hovered(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state(ElementId::from((id.clone(), "hovered")), cx, |_, _: &mut Context<bool>| false)
}

pub(crate) trait Warm: IntoElement + 'static {
    /// Lets a control go from cold (0) to lit (1) and back.
    fn warm(
        self,
        id: &ElementId,
        lit: bool,
        draw: impl Fn(Self, f32) -> Self + 'static,
    ) -> SpringAnimationElement<Self> {
        let target = if lit { 1.0_f32 } else { 0.0 };
        self.with_spring(
            ElementId::from((id.clone(), "warm")),
            SpringAnimation::new(TOUCH).to(target),
            move |this, t| draw(this, t.clamp(0., 1.)),
        )
    }
}

impl<E: IntoElement + 'static> Warm for E {}

/// Between two colours, see-through ones included.
pub(crate) fn blend(from: gpui_kit::Hsla, to: gpui_kit::Hsla, t: f32) -> gpui_kit::Hsla {
    let (a, b) = (from.to_rgb(), to.to_rgb());
    let alpha = a.a + (b.a - a.a) * t;
    if alpha <= 0. {
        return gpui_kit::transparent_black();
    }
    // The more see-through a colour is, the less it counts.
    let mix = |x: f32, y: f32| (x * a.a * (1. - t) + y * b.a * t) / alpha;
    gpui_kit::Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: alpha }.into()
}

/// Something that goes from 0 to 1 once: quick at first, then settling.
#[derive(Debug, Clone, Copy)]
pub struct Ramp {
    start: Instant,
    duration: Duration,
}

impl Ramp {
    pub fn now(milliseconds: u64) -> Self {
        Self { start: Instant::now(), duration: Duration::from_millis(milliseconds) }
    }

    /// Where it is. Has the view drawn again as long as it moves, so this is only for drawing.
    pub fn at(&self, window: &Window, cx: &App) -> f32 {
        if !self.is_over(cx) {
            window.request_animation_frame();
        }
        self.share(cx)
    }

    /// Where it is, at any time. People who prefer less motion see the end at once.
    fn share(&self, cx: &App) -> f32 {
        if self.is_over(cx) {
            return 1.0;
        }
        let share = self.start.elapsed().as_secs_f32() / self.duration.as_secs_f32();
        1.0 - (1.0 - share.min(1.0)).powi(4)
    }

    pub fn is_over(&self, cx: &App) -> bool {
        cx.reduce_motion() || self.start.elapsed() >= self.duration
    }
}

/// A value that glides to wherever it is sent, from wherever it is.
#[derive(Debug, Clone, Copy)]
pub struct Glide {
    from: f32,
    to: f32,
    ramp: Ramp,
}

impl Glide {
    pub fn still(value: f32) -> Self {
        Self { from: value, to: value, ramp: Ramp { start: Instant::now(), duration: Duration::ZERO } }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn send(&mut self, to: f32, milliseconds: u64, cx: &App) {
        if self.to != to {
            let from = mix(self.from, self.to, self.ramp.share(cx));
            *self = Self { from, to, ramp: Ramp::now(milliseconds) };
        }
    }

    pub fn at(&self, window: &Window, cx: &App) -> f32 {
        if self.from == self.to { self.to } else { mix(self.from, self.to, self.ramp.at(window, cx)) }
    }
}

pub fn mix(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

/// Follows a target with a spring and gives its current value. For what is worked out before anything is drawn. An
/// element that can wait uses `with_spring` instead.
pub fn spring(id: impl Into<ElementId>, target: f32, window: &mut Window, cx: &mut App) -> f32 {
    let glide = window.use_keyed_state((id.into(), "spring"), cx, |_, _| Glide::still(target));
    let mut now = *glide.read(cx);
    if now.target() != target {
        now.send(target, 240, cx);
        // Changing it with `update` would draw the view once more for nothing.
        glide.update(cx, |glide, _| *glide = now);
    }
    now.at(window, cx)
}
