//! What stands for the assistant: a big sparkle and two small ones, the sign that people know for AI. They rest while there
//! is nothing to do. While the assistant works, the big one turns around itself, and the small ones take turns to shine.
//!
//! The graphics card moves the parts. The page around them is not drawn again for that, so the icon runs smoothly next to a
//! long chat, and does not slow it down.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Div, Easing, ElementId, Hsla, ObjectFit, Pixels, Rgba,
    TimedTransformation, Transformation, Window, div, img, px, radians, size, svg,
};
use hub_icons::{Layer, Lead};
use uuid::Uuid;

use crate::{ActiveStyle, faces::face, icon, motion::moves_in_lists};

const NAME: &str = "assistant";
/// The parts of the drawing, from the back to the front.
const BIG: usize = 0;
const SMALL: [usize; 2] = [1, 2];
/// How long the big sparkle takes for a full turn. Both small ones shine once in that time.
const TURN: Duration = Duration::from_millis(2400);
/// How long it takes from resting to turning, and back.
const GLIDES: Duration = Duration::from_millis(700);
/// How large a small sparkle still is while the other one shines.
const FAINT: f32 = 0.3;
/// How large a picture is while the assistant works. It gives way to the small sparkles then.
const ASIDE: f32 = 0.8;

/// The icon of the assistant.
#[derive(IntoElement)]
pub struct AssistantIcon {
    id: ElementId,
    size: Pixels,
    person: Option<Uuid>,
    is_working: bool,
}

impl AssistantIcon {
    pub fn new(id: impl Into<ElementId>, size: Pixels) -> Self {
        Self { id: id.into(), size, person: None, is_working: false }
    }

    /// The icon, or the picture of `person` if there is one, with as much room as an [`Avatar`](crate::Avatar) takes. While
    /// the assistant works, the picture takes the place of the big sparkle.
    pub fn in_place_of(id: impl Into<ElementId>, person: Uuid, size: Pixels) -> Self {
        Self { person: Some(person), ..Self::new(id, size) }
    }

    /// Lets the sparkles move.
    pub fn working(mut self, is_working: bool) -> Self {
        self.is_working = is_working;
        self
    }
}

impl RenderOnce for AssistantIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, size, person, is_working } = self;
        let scale = window.scale_factor();
        let picture = person.and_then(|person| face(person, size.as_f32() * scale, cx));
        // Beside pictures of people it is as large as they look.
        let drawn = if person.is_some() && picture.is_none() { size * 0.86 } else { size };
        let pixels = (drawn.as_f32() * scale).round().max(1.);
        let drawing = Drawing { pixels, scale, lead: cx.style().lead };

        let motion = window.use_keyed_state((id.clone(), "motion"), cx, |_, _| Motion::settled(is_working));
        let motion = motion.read(cx).clone();
        let is_settled = motion.turn_to(is_working, !cx.reduce_motion());
        let draw = move |place: Div, pose: Option<Pose>| {
            let work = pose.map_or(f32::from(u8::from(is_working)), |pose| pose.work);
            let moves = Moves::of(pose, is_working);
            let mut parts = drawing.parts(moves, picture.is_some().then_some(work));
            if let Some(picture) = picture.clone() {
                let [x, y] = drawing.place(BIG).map(|place| place * work);
                let picture = img(picture).size(drawing.size() * (1. - (1. - ASIDE) * work));
                let picture = picture.rounded_full().object_fit(ObjectFit::Cover);
                parts.insert(
                    0,
                    picture.absolute().inset_0().left(x).right(-x).top(y).bottom(-y).m_auto().into_any_element(),
                );
            }
            place.children(parts).when(is_working || pose.is_some(), |this| this.child(moves_in_lists()))
        };
        let place = div().relative().flex_none().size(size);
        let place = if is_settled {
            draw(place, None).into_any_element()
        } else {
            // Only this knows how far all the others have turned.
            let turn = Animation::new(TURN).repeat_synced();
            place.with_animation("glides", turn, move |this, turn| draw(this, Some(motion.at(turn)))).into_any_element()
        };
        div().id(id).flex_none().child(place)
    }
}

/// How each part moves.
#[derive(Clone, Copy)]
struct Moves {
    big: TimedTransformation,
    small: [TimedTransformation; 2],
}

impl Moves {
    /// In this pose, or resting or working if there is none.
    fn of(pose: Option<Pose>, is_working: bool) -> Self {
        if pose.is_none() && is_working {
            let shines = TimedTransformation::new(TURN).with_easing(Easing::EaseInOut).alternate();
            return Self {
                // It is slow where the small ones are the largest and the smallest.
                big: TimedTransformation::rotation(TURN, Transformation::default())
                    .with_rotation_easing(Easing::EaseInOut),
                small: [shines.from(as_large(1.)).to(as_large(FAINT)), shines.from(as_large(FAINT)).to(as_large(1.))],
            };
        }
        let pose = pose.unwrap_or(Pose::RESTING);
        Self {
            big: Transformation::rotate(radians(pose.angle.to_radians())).into(),
            small: pose.small.map(|large| as_large(large).into()),
        }
    }
}

fn as_large(large: f32) -> Transformation {
    Transformation::scale(size(large, large))
}

#[derive(Clone, Copy)]
struct Drawing {
    /// How wide it is on the screen.
    pixels: f32,
    scale: f32,
    lead: Lead,
}

impl Drawing {
    fn size(self) -> Pixels {
        px(self.pixels / self.scale)
    }

    /// How far the middle of a part is from the middle of the icon. Whole pixels, so that it stays sharp.
    fn place(self, number: usize) -> [Pixels; 2] {
        let part = hub_icons::parts(NAME, self.lead).swap_remove(number);
        part.place.map(|place| px((place * self.pixels).round() / self.scale))
    }

    /// All sparkles. If there is a picture instead of the big one, the small ones are there as much as `beside` says.
    fn parts(self, moves: Moves, beside: Option<f32>) -> Vec<AnyElement> {
        let colors: Vec<_> = hub_icons::parts(NAME, self.lead).into_iter().map(|part| part.colors).collect();
        let part = |number: usize, moves: TimedTransformation| {
            let [x, y] = self.place(number);
            let [from, to] = colors[number].each_ref().map(|color| read(color));
            [(Layer::Part(number), to), (Layer::PartLight(number), from)].map(|(layer, color)| {
                let drawn = svg().path(icon::path(NAME, self.pixels as u32, layer)).with_timed_transformation(moves);
                let drawn = drawn.size(self.size()).text_color(color.opacity(beside.unwrap_or(1.)));
                drawn.absolute().inset_0().left(x).right(-x).top(y).bottom(-y).m_auto().into_any_element()
            })
        };
        let mut parts = Vec::with_capacity(6);
        if beside.is_none() {
            parts.extend(part(BIG, moves.big));
        }
        if beside != Some(0.) {
            parts.extend(SMALL.into_iter().zip(moves.small).flat_map(|(number, moves)| part(number, moves)));
        }
        parts
    }
}

/// The colors of the drawings are written like `#439cf0`.
fn read(color: &str) -> Hsla {
    Rgba::try_from(color).unwrap_or_default().into()
}

/// Where the parts are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
    /// How far the big sparkle has turned, in degrees.
    angle: f32,
    /// How large the small ones are. 1 is as they were drawn.
    small: [f32; 2],
    /// How much it is at work, from 0 to 1.
    work: f32,
}

impl Pose {
    const RESTING: Self = Self { angle: 0., small: [1., 1.], work: 0. };
}

/// An angle in degrees, and how many more there are each second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Turning {
    angle: f32,
    speed: f32,
}

/// Goes from 0 to 1, slowly at both ends. The graphics card does it the same way.
fn eased(t: f32) -> f32 {
    if t < 0.5 { 2. * t * t } else { 1. - 2. * (1. - t).powi(2) }
}

/// Where the big sparkle is while the assistant works. `turn` is how much of the time for a turn is over, from 0 to 1.
fn turning(turn: f32) -> Turning {
    let pace = 4. * turn.min(1. - turn);
    Turning { angle: 360. * eased(turn), speed: 360. / TURN.as_secs_f32() * pace }
}

/// How large the small sparkles are then.
fn shining(turn: f32) -> [f32; 2] {
    let over = eased(1. - (2. * turn - 1.).abs());
    [1. - (1. - FAINT) * over, FAINT + (1. - FAINT) * over]
}

/// How it gets from resting to turning and back without a jump.
#[derive(Clone)]
struct Motion(Rc<Cell<State>>);

#[derive(Clone, Copy)]
struct State {
    is_working: bool,
    /// When that changed, until it has arrived.
    since: Option<Instant>,
    /// From where to where the big sparkle turns, as soon as that is known.
    way: Option<[Turning; 2]>,
    /// Where it was last, if it was on its way.
    last: Option<Pose>,
    /// How much it was at work when that changed.
    work: f32,
}

impl Motion {
    fn settled(is_working: bool) -> Self {
        let work = f32::from(u8::from(is_working));
        Self(Rc::new(Cell::new(State { is_working, since: None, way: None, last: None, work })))
    }

    /// Whether it rests or turns as it should already.
    fn turn_to(&self, is_working: bool, glides: bool) -> bool {
        let mut state = self.0.get();
        if state.is_working != is_working {
            let work = state.last.map_or(f32::from(u8::from(state.is_working)), |last| last.work);
            state = State { is_working, since: Some(Instant::now()), way: None, work, ..state };
        }
        if !glides || state.since.is_some_and(|since| since.elapsed() >= GLIDES) {
            state = State { since: None, way: None, last: None, ..state };
        }
        self.0.set(state);
        state.since.is_none()
    }

    /// Where it is on the way. `turn` is how far all others are right now.
    fn at(&self, turn: f32) -> Pose {
        let mut state = self.0.get();
        let whole = GLIDES.as_secs_f32();
        let passed = state.since.map_or(whole, |since| since.elapsed().as_secs_f32()).min(whole);
        let [from, to] = *state.way.get_or_insert_with(|| {
            let from = match state.last {
                Some(last) => Turning { angle: last.angle, speed: 0. },
                None if state.is_working => Turning::default(),
                None => turning(turn),
            };
            let to = match state.is_working {
                true => turning((turn + (whole - passed) / TURN.as_secs_f32()).fract()),
                false => Turning::default(),
            };
            way(from, to)
        });
        let t = passed / whole;
        let goal = f32::from(u8::from(state.is_working));
        let work = state.work + (goal - state.work) * t * t * (3. - 2. * t);
        let small = shining(turn).map(|large| 1. + (large - 1.) * work);
        let pose = Pose { angle: between(from, to, t), small, work };
        state.last = Some(pose);
        self.0.set(state);
        pose
    }
}

/// How the big sparkle gets to this place in its turn. The way is long enough that it does not have to turn back. A sparkle
/// looks the same after a quarter of a turn, but its light would jump.
fn way(from: Turning, to: Turning) -> [Turning; 2] {
    const LEAST: f32 = 90.;
    let angle = from.angle + LEAST + (to.angle - from.angle - LEAST).rem_euclid(360.);
    [from, Turning { angle, ..to }]
}

/// Goes from one to the other in the time of [`GLIDES`], with their speeds at both ends.
fn between(from: Turning, to: Turning, t: f32) -> f32 {
    let whole = GLIDES.as_secs_f32();
    let (t2, t3) = (t * t, t * t * t);
    from.angle * (2. * t3 - 3. * t2 + 1.)
        + from.speed * whole * (t3 - 2. * t2 + t)
        + to.angle * (3. * t2 - 2. * t3)
        + to.speed * whole * (t3 - t2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_all_its_parts() {
        let parts = hub_icons::parts(NAME, Lead::default());
        assert_eq!(parts.len(), SMALL.len() + 1);
        for part in parts {
            assert!(part.colors.iter().all(|color| Rgba::try_from(color.as_str()).is_ok()));
        }
    }

    #[test]
    fn never_jumps_or_turns_back() {
        for start in (0..20).map(|start| start as f32 / 20.) {
            let later = (start + GLIDES.as_secs_f32() / TURN.as_secs_f32()).fract();
            for (from, to) in [(Turning::default(), turning(later)), (turning(start), Turning::default())] {
                let [from, end] = way(from, to);
                assert!((between(from, end, 0.) - from.angle).abs() < 0.01);
                let off = (between(from, end, 1.) - to.angle).rem_euclid(360.);
                assert!(off.min(360. - off) < 0.01, "it ends {off} degrees beside the place");
                let way: Vec<_> = (0..=60).map(|step| between(from, end, step as f32 / 60.)).collect();
                assert!(way.windows(2).all(|two| two[1] - two[0] > -1.5), "from {from:?} to {end:?}: {way:?}");
            }
        }
    }

    #[test]
    fn small_sparkles_take_turns() {
        assert_eq!(shining(0.), [1., FAINT]);
        assert_eq!(shining(0.5), [FAINT, 1.]);
        assert_eq!(shining(0.25), shining(0.75));
    }
}
