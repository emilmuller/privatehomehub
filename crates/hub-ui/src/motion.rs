//! How things move: as they do in the newest macOS. `docs/motion.md` has what we measured there. Each name here is a line
//! in its tables, so a view says what something is, and nobody has to know how long that takes.
//!
//! What somebody does shows at once. Only what opens a place of its own, makes room or goes somewhere else moves. When the
//! system is set to show no animations, everything is there at once.
//!
//! What moves, grows or fades as a whole is [`posed`], which the graphics card does without anything being built again. A
//! [`Moving`] is for what a view has to work out itself.

use std::{cell::Cell, time::Duration};

pub use gpui_kit::Glide;
use gpui_kit::{
    Animation, AnimationElement, AnimationExt, App, Bounds, Context, ElementId, Entity, Hsla, InteractiveElement,
    IntoElement, Pixels, Point, Pose, Posed, SpringAnimation, SpringConfig, SpringPlayback, SpringState,
    StyleRefinement, Styled, TooltipTimes, Window, anchored, base::motion::Transition, posed, px,
};
use web_time::Instant;

use crate::turn::came_with_page;

/// The usual curve, with the numbers that CSS has for it.
const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.];
const EASE_OUT: [f32; 4] = [0., 0., 0.58, 1.];
const EASE_IN_OUT: [f32; 4] = [0.42, 0., 0.58, 1.];
const EVENLY: [f32; 4] = [0., 0., 1., 1.];

/// What comes, goes or changes its size in a page.
pub const USUAL: Glide = Glide::Spring(USUAL_SPRING);
/// The same for `with_spring`.
pub const USUAL_SPRING: SpringConfig = SpringConfig::answers(0.5, 1.);

/// What waits for something that comes in the usual way.
const AFTER_IT: Glide = Glide::curve(600, [0.85, 0., 1., 1.]);

/// A line in a list comes or goes, and the others make room.
pub const ROOM: Glide = Glide::curve(200, EASE_OUT);
/// It goes where it was, before the next one gets there. Nobody can read two lines in the same place.
pub const MAKES_WAY: Glide = Glide::curve(100, EASE_OUT);
/// Something goes to another place in its list.
pub const MOVES: Glide = Glide::curve(400, EASE_OUT);
/// A sidebar comes or goes.
pub const SIDEBAR: Glide = Glide::curve(250, EASE_IN_OUT);
/// What says more about something, at the side of a page, comes or goes.
pub const INSPECTOR: Glide = Glide::curve(220, EASE_IN_OUT);

/// A menu goes. It comes at once.
pub(crate) const MENU_GOES: Glide = Glide::curve(250, EASE);
const POPOVER_COMES: Glide = Glide::spring(0.32, 0.8);
const POPOVER_GOES: Glide = Glide::spring(0.35, 0.85);
/// Something that says what just happened, or asks something, comes.
const ALERT_COMES: Glide = Glide::curve(250, EASE);
/// It goes.
pub const ALERT_GOES: Glide = Glide::curve(200, EASE);
/// A line of words about what somebody just did comes, often where the buttons for it still fade. It begins slowly, so that
/// they are gone by then.
const SAYS: Glide = Glide::curve(350, [0.6, 0., 0.2, 1.]);
/// A window gets darker while a dialog above it waits for an answer, and lighter again after it.
pub(crate) const DIMS: Glide = Glide::curve(250, EVENLY);

/// The knob of a switch goes to the other side.
pub(crate) const KNOB: Glide = Glide::spring(0.46, 0.7);
/// A switch gets its other color.
pub(crate) const TINT: Glide = Glide::curve(250, EASE);
/// A knob grows while it's pressed.
pub(crate) const PRESS: Glide = Glide::curve(125, EASE_OUT);

/// Glass that somebody presses gets this much wider.
const SWELLS: Pixels = px(2.5);
const PRESSED: Glide = Glide::spring(0.24, 0.65);

/// A small sign that somebody puts on something, such as an emoji on a message, comes.
const POPS: Glide = Glide::spring(0.32, 0.65);

/// How long the light behind something stays that somebody was led to.
pub const SHINES: Duration = Duration::from_millis(1600);

/// The words that say what something is come at once, when the pointer has rested on it for a while. They stay a little
/// longer than the pointer does, and whoever goes on to something else reads the next ones right away.
pub(crate) const TOOLTIPS: TooltipTimes = TooltipTimes {
    comes_after: Duration::from_millis(1500),
    others_after: Duration::from_millis(350),
    others_within: Duration::from_millis(1000),
    goes: Glide::curve(1000, [0.75, 0., 0.9, 0.3]),
};

/// The ring around what the keyboard is on closes in.
pub(crate) const FOCUS: Glide = Glide::curve(250, EASE_OUT);
/// A bar that shows how far something is goes on.
pub const PROGRESS: Glide = Glide::curve(500, EASE_IN_OUT);

/// A photo comes out of its small picture.
pub const PHOTO_OPENS: Glide = Glide::curve(250, EASE_OUT);
/// It goes back into it.
pub const PHOTO_CLOSES: Glide = Glide::curve(230, EASE_IN_OUT);

/// The photos on the wall get another size.
pub const ZOOMS: Glide = Glide::curve(300, EASE_OUT);

/// The usual curve for something that has a time of its own, from 0 to 1.
pub fn ease(t: f32) -> f32 {
    Glide::curve(1000, EASE).share(Duration::from_secs_f32(t))
}

pub trait Moves: Copy {
    /// Where something is that began so long ago, from 0 to 1. A spring can go a little further.
    fn share(self, gone: Duration) -> f32;

    /// After this long it's as good as there.
    fn takes(self) -> Duration;

    /// The same for the parts of `gpui_kit::base`.
    fn transition(self) -> Transition;

    /// The same for something that a view draws again for each picture.
    fn animation(self) -> Animation;
}

impl Moves for Glide {
    fn share(self, gone: Duration) -> f32 {
        self.at(still(0.), 1., gone, NEAR).position
    }

    fn takes(self) -> Duration {
        match self {
            Self::AtOnce => Duration::ZERO,
            Self::Curve(takes, _) => takes,
            Self::Spring(spring) => spring.settle_time(still(0.), 1., 0.01),
        }
    }

    fn transition(self) -> Transition {
        Transition::new(self.takes()).ease(move |t| part(self, t))
    }

    fn animation(self) -> Animation {
        Animation::new(self.takes()).with_easing(move |t| part(self, t))
    }
}

/// Where something is after this part of the time that it takes. A spring is only nearly there then, and whoever stops
/// drawing it at that point would leave the rest of it in view.
fn part(glide: Glide, t: f32) -> f32 {
    if t < 1. { glide.share(glide.takes().mul_f32(t)) } else { 1. }
}

/// How close to its end something counts as there, as a share of its way.
const NEAR: f32 = 0.001;

const fn still(position: f32) -> SpringState {
    SpringState { position, velocity: 0. }
}

/// A value that goes wherever it is sent, from wherever it is. On a spring it keeps its speed.
#[derive(Debug, Clone)]
pub struct Moving {
    from: SpringState,
    to: f32,
    glide: Glide,
    since: Instant,
    /// The time that doesn't count, because its window was still drawing the first picture. See [`Window::glided`].
    waited: Cell<Duration>,
}

impl Moving {
    pub fn at_rest(value: f32) -> Self {
        Self { from: still(value), to: value, glide: Glide::AtOnce, since: Instant::now(), waited: Cell::default() }
    }

    /// Goes from 0 to 1, and begins now.
    pub fn begins(glide: Glide) -> Self {
        Self { to: 1., glide, ..Self::at_rest(0.) }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn send(&mut self, to: f32, glide: Glide, cx: &App) {
        if self.to != to {
            let from = if cx.reduce_motion() { still(self.to) } else { self.state() };
            *self = Self { from, to, glide, since: Instant::now(), waited: Cell::default() };
        }
    }

    fn state(&self) -> SpringState {
        let near = ((self.to - self.from.position).abs() * NEAR).max(f32::EPSILON);
        let gone = self.since.elapsed().saturating_sub(self.waited.get());
        self.glide.at(self.from, self.to, gone, near)
    }

    /// Goes by the clock of this window from here on. [`Self::at`] does that by itself.
    pub(crate) fn keeps_time_with(&self, window: &Window, cx: &App) {
        let gone = self.since.elapsed();
        self.waited.set(gone.saturating_sub(window.glided(gone, cx)));
    }

    /// Whether it's still on its way, for people who want to see that.
    pub(crate) fn moves(&self) -> bool {
        self.state() != still(self.to)
    }

    pub(crate) fn now(&self) -> f32 {
        self.state().position
    }

    pub fn is_there(&self, cx: &App) -> bool {
        cx.reduce_motion() || !self.moves()
    }

    /// Where it is. Has the view drawn again as long as it moves, so this is only for drawing.
    pub fn at(&self, window: &Window, cx: &App) -> f32 {
        self.keeps_time_with(window, cx);
        if self.is_there(cx) {
            return self.to;
        }
        window.request_animation_frame();
        self.now()
    }
}

/// Follows a target and gives its current value. For what is worked out before anything is drawn.
pub fn follow(id: impl Into<ElementId>, target: f32, glide: Glide, window: &mut Window, cx: &mut App) -> f32 {
    let moving = window.use_keyed_state((id.into(), "follows"), cx, |_, _| Moving::at_rest(target));
    let mut now = moving.read(cx).clone();
    if now.target() != target {
        now.keeps_time_with(window, cx);
        now.send(target, glide, cx);
        // Changing it with `update` would draw the view once more for nothing.
        moving.update(cx, |moving, _| *moving = now.clone());
    }
    now.at(window, cx)
}

/// For a level that somebody can drag, such as that of a lamp. It stays under the pointer while they do, and glides when
/// something else changes it.
pub fn level(cx: &App) -> SpringAnimation {
    let playback = if cx.has_active_drag() { SpringPlayback::Completed } else { SpringPlayback::Running };
    SpringAnimation::new(USUAL_SPRING).playback(playback)
}

const MIDDLE: Point<f32> = Point { x: 0.5, y: 0.5 };

/// Where something came from that opened just now, if that was a click. Keep it for as long as it's open, because it goes
/// back there.
#[derive(Debug, Clone, Copy)]
pub struct Opener {
    bounds: Option<Bounds<Pixels>>,
    side: Point<f32>,
}

impl Opener {
    /// Nobody knows where it came from. It is on this side of what opens, as a share of its size.
    pub const fn beside(side: Point<f32>) -> Self {
        Self { bounds: None, side }
    }

    /// It is there in the window.
    pub const fn at(bounds: Bounds<Pixels>) -> Self {
        Self { bounds: Some(bounds), side: MIDDLE }
    }

    /// What was clicked just now.
    pub fn clicked(window: &Window) -> Self {
        let clicked = window.last_clicked().filter(|clicked| clicked.at.elapsed() < Duration::from_secs(1));
        Self { bounds: clicked.map(|clicked| clicked.bounds), side: MIDDLE }
    }
}

pub trait Appears: IntoElement + 'static {
    /// Fades in where it is, once for every new `id`. What is there when somebody comes to a page doesn't, because the
    /// page is there as a whole.
    fn appears(self, id: impl Into<ElementId>) -> Posed {
        self.comes_from(Pose::AWAY, USUAL, id)
    }

    /// The same for words that belong to something which is still on its way there, so that it doesn't cross them.
    fn appears_after(self, id: impl Into<ElementId>) -> Posed {
        self.comes_from(Pose::AWAY, AFTER_IT, id)
    }

    /// For something that says what just happened, above everything else: grows a little as it appears, as an alert does,
    /// and fades when it's taken away.
    fn alerts(self, id: impl Into<ElementId>) -> Posed {
        posed(id, self).comes(Pose::AWAY.scaled(0.9), ALERT_COMES).goes(Pose::AWAY, ALERT_GOES)
    }

    /// The same for a line of words that takes the place of the buttons somebody just used.
    fn says(self, id: impl Into<ElementId>) -> Posed {
        posed(id, self).comes(Pose::AWAY.scaled(0.9), SAYS).goes(Pose::AWAY, ALERT_GOES)
    }

    /// Grows out of what opened it, and shrinks back into it when it's taken away.
    fn pops_out_of(self, opener: Opener, id: impl Into<ElementId>) -> Posed {
        let nothing = Pose::AWAY.scaled(0.);
        let posed = posed(id, self).comes(nothing, POPOVER_COMES).goes(nothing, POPOVER_GOES);
        match opener.bounds {
            Some(bounds) => posed.out_of(bounds),
            None => posed.around(opener.side),
        }
    }

    /// Is there at once and fades when it's taken away, as a menu does.
    fn fades_out(self, id: impl Into<ElementId>) -> Posed {
        posed(id, self).goes(Pose::AWAY, MENU_GOES)
    }

    /// For a small sign that somebody just put on something: grows from nothing, and a little further than it has to.
    fn pops(self, id: impl Into<ElementId>) -> Posed {
        posed(id, self).comes(Pose::AWAY.scaled(0.), POPS)
    }

    /// Gets a little larger while somebody presses it, as everything does that floats on glass of its own.
    fn swells(self, id: impl Into<ElementId>) -> Posed {
        posed(id, self).swells_when_pressed(SWELLS, PRESSED)
    }

    /// Is there at once and goes slowly by itself, such as the light behind something that somebody was led to. Leave it
    /// out after [`SHINES`]. Until then it stays as it is for people who want no animations.
    fn shines(self, id: impl Into<ElementId>, cx: &App) -> Posed {
        let glide = Glide::Curve(SHINES, EVENLY);
        let goes = if cx.reduce_motion() { Pose::REST } else { Pose::AWAY };
        posed(id, self).comes(Pose::REST, glide).at(goes, glide)
    }

    /// Is there or not, and goes softly from one to the other. It keeps its place either way.
    fn shown(self, id: impl Into<ElementId>, is_shown: bool) -> Posed {
        posed(id, self).at(if is_shown { Pose::REST } else { Pose::AWAY }, USUAL)
    }

    #[doc(hidden)]
    fn comes_from(self, from: Pose, glide: Glide, id: impl Into<ElementId>) -> Posed {
        let posed = posed(id, self);
        if came_with_page() { posed } else { posed.comes(from, glide) }
    }
}

impl<E: IntoElement + 'static> Appears for E {}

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

/// Draws a view once more after this long, for what it leaves out by then.
pub fn again_after<V: 'static>(long: Duration, cx: &mut Context<V>) {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(long).await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

/// Goes beside an SVG with a [`TimedTransformation`](gpui_kit::TimedTransformation), which the graphics card moves without
/// anything being drawn again. A list that somebody scrolls keeps a picture of its rows, and nothing moves in a picture. It
/// takes none of a row that has an anchored element in it, and this is an empty one.
pub fn moves_in_lists() -> impl IntoElement {
    anchored()
}

/// Whether the pointer is over a control, for what more than its colors depends on. The page around it is drawn again for
/// this, so [`Lights`] is better wherever it is enough.
pub(crate) fn hovered(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state(ElementId::from((id.clone(), "hovered")), cx, |_, _: &mut Context<bool>| false)
}

/// The color of a surface, and of the border around it.
pub(crate) type Surface = (Hsla, Hsla);

pub(crate) trait Lights: InteractiveElement + Styled {
    /// Gives a control the second look instead of the first while the pointer is over it. One that `is_held` has it anyway.
    fn lights(self, is_held: bool, [rest, lit]: [Surface; 2]) -> Self {
        let paint = |(color, border): Surface| move |style: StyleRefinement| style.bg(color).border_color(border);
        let (color, border) = if is_held { lit } else { rest };
        let this = self.bg(color).border_color(border);
        if is_held { this } else { this.hover(paint(lit)) }
    }
}

impl<E: InteractiveElement + Styled> Lights for E {}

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

pub fn mix(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_fades_is_gone_in_the_end() {
        for glide in [USUAL, MOVES, ZOOMS] {
            assert_eq!(part(glide, 0.), 0.);
            assert_eq!(part(glide, 1.), 1.);
        }
    }
}
