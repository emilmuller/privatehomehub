//! What stands for the assistant: two arcs, like sky and water, around a small light. They rest while there is nothing to
//! do. While the assistant works, they circle the light, and the light grows and shrinks.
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
    Animation, AnimationExt, App, Div, Easing, ElementId, Hsla, ObjectFit, Pixels, Rgba, Svg, TimedTransformation,
    Transformation, Window, div, img, px, radians, size, svg,
};
use hub_icons::{Layer, Lead};
use uuid::Uuid;

use crate::{ActiveStyle, faces::face, icon, motion::moves_in_lists};

const NAME: &str = "assistant";
/// The parts of the drawing, from the back to the front.
const ARCS: [usize; 2] = [0, 1];
const LIGHT: usize = 2;
/// How long the arcs take for a full circle.
const CIRCLE: Duration = Duration::from_millis(2400);
/// How long it takes from resting to circling, and back.
const GLIDES: Duration = Duration::from_millis(700);
/// How much larger the light gets.
const SWELLS: f32 = 0.22;
/// What shines around the light, as strong as it gets.
const SHINE: f32 = 0.5;
const SHINE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><defs><radialGradient id="a"><stop/><stop offset=".3" stop-opacity=".7"/><stop offset=".65" stop-opacity=".18"/><stop offset="1" stop-opacity="0"/></radialGradient></defs><circle cx="12" cy="12" r="11" fill="url(#a)"/></svg>"##;
/// How much of its size a picture leaves to the arcs while the assistant works.
const ROOM: f32 = 0.2;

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

    /// The icon, or the picture of `person` if there is one, with as much room as an [`Avatar`](crate::Avatar) takes.
    pub fn in_place_of(id: impl Into<ElementId>, person: Uuid, size: Pixels) -> Self {
        Self { person: Some(person), ..Self::new(id, size) }
    }

    /// Lets the arcs circle.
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
        let drawing = Drawing { pixels: pixels as u32, size: px(pixels / scale), lead: cx.style().lead };

        let motion = window.use_keyed_state((id.clone(), "motion"), cx, |_, _| Motion::settled(is_working));
        let motion = motion.read(cx).clone();
        let is_settled = motion.turn_to(is_working, !cx.reduce_motion());
        let draw = move |place: Div, pose: Option<Pose>| {
            let work = pose.map_or(f32::from(u8::from(is_working)), |pose| pose.work);
            let picture = picture.clone().map(|picture| {
                img(picture).size(drawing.size * (1. - ROOM * work)).rounded_full().object_fit(ObjectFit::Cover)
            });
            place
                .when(picture.is_none() || work > 0., |this| this.children(drawing.parts(pose, is_working)))
                .children(picture)
        };
        let place = div().relative().flex().flex_none().items_center().justify_center().size(size);
        let place = if is_settled {
            draw(place, None).into_any_element()
        } else {
            // Only this knows where in their circle all the others are.
            let circle = Animation::new(CIRCLE).repeat_synced();
            place
                .with_animation("glides", circle, move |this, turn| draw(this, Some(motion.at(turn))))
                .into_any_element()
        };
        div().id(id).flex_none().child(place)
    }
}

#[derive(Clone, Copy)]
struct Drawing {
    pixels: u32,
    size: Pixels,
    lead: Lead,
}

impl Drawing {
    /// In this pose, or resting or circling if there is none.
    fn parts(self, pose: Option<Pose>, is_working: bool) -> Vec<gpui_kit::AnyElement> {
        let colors: Vec<_> = hub_icons::parts(NAME, self.lead).into_iter().map(|part| part.colors).collect();
        let still = |pose: Pose| {
            let arcs = pose.arcs.map(|angle| Transformation::rotate(radians(angle.to_radians())).into());
            (arcs, grown(pose.swell).into(), Transformation::alpha(SHINE * pose.swell).into())
        };
        let (arcs, light, shine): ([TimedTransformation; 2], _, _) = match pose {
            Some(pose) => still(pose),
            None if !is_working => still(Pose::default()),
            None => {
                let circle = TimedTransformation::rotation(CIRCLE, Transformation::default());
                let swells = TimedTransformation::new(CIRCLE).with_easing(Easing::EaseInOut).alternate();
                (
                    // One goes steadily, and the other one falls behind and catches up.
                    [circle, circle.with_rotation_easing(Easing::EaseInOut)],
                    swells.to(grown(1.)),
                    swells.from(Transformation::alpha(0.)).to(Transformation::alpha(SHINE)),
                )
            }
        };
        let part = |number: usize, moves: TimedTransformation| {
            let [from, to] = colors[number].each_ref().map(|color| read(color));
            [(Layer::Part(number), to), (Layer::PartLight(number), from)].map(|(layer, color)| {
                let drawn = svg().path(icon::path(NAME, self.pixels, layer)).with_timed_transformation(moves);
                self.placed(drawn).text_color(color).into_any_element()
            })
        };
        let mut parts = Vec::with_capacity(8);
        if is_working || pose.is_some() {
            let shine = self.placed(svg().data(SHINE_SVG).with_timed_transformation(shine));
            parts.push(shine.text_color(read(&colors[LIGHT][0])).into_any_element());
            parts.push(moves_in_lists().into_any_element());
        }
        parts.extend(ARCS.into_iter().zip(arcs).flat_map(|(number, moves)| part(number, moves)));
        parts.extend(part(LIGHT, light));
        parts
    }

    fn placed(self, svg: Svg) -> Svg {
        svg.absolute().inset_0().m_auto().size(self.size)
    }
}

fn grown(swell: f32) -> Transformation {
    let grown = 1. + SWELLS * swell;
    Transformation::scale(size(grown, grown))
}

/// The colors of the drawings are written like `#439cf0`.
fn read(color: &str) -> Hsla {
    Rgba::try_from(color).unwrap_or_default().into()
}

/// Where the parts are.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Pose {
    /// How far each arc has turned, in degrees.
    arcs: [f32; 2],
    /// How large the light is, from 0 to 1.
    swell: f32,
    /// How much it is at work, from 0 to 1.
    work: f32,
}

/// An angle in degrees, and how many more there are each second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Turning {
    angle: f32,
    speed: f32,
}

/// Where the arcs are while they circle. `turn` is how much of the circle is over, from 0 to 1. The graphics card moves
/// them the same way later.
fn circling(turn: f32) -> [Turning; 2] {
    let speed = 360. / CIRCLE.as_secs_f32();
    let (eased, pace) =
        if turn < 0.5 { (2. * turn * turn, 4. * turn) } else { (1. - 2. * (1. - turn).powi(2), 4. * (1. - turn)) };
    [Turning { angle: 360. * turn, speed }, Turning { angle: 360. * eased, speed: speed * pace }]
}

fn swelling(turn: f32) -> f32 {
    circling(1. - (2. * turn - 1.).abs())[1].angle / 360.
}

/// How it gets from resting to circling and back without a jump.
#[derive(Clone)]
struct Motion(Rc<Cell<State>>);

#[derive(Clone, Copy)]
struct State {
    is_working: bool,
    /// When that changed, until it has arrived.
    since: Option<Instant>,
    /// From where to where each arc turns, as soon as that is known.
    ways: Option<[(Turning, Turning); 2]>,
    /// Where it was last, if it did not rest or circle.
    last: Option<Pose>,
}

impl Motion {
    fn settled(is_working: bool) -> Self {
        Self(Rc::new(Cell::new(State { is_working, since: None, ways: None, last: None })))
    }

    /// Whether it rests or circles as it should already.
    fn turn_to(&self, is_working: bool, glides: bool) -> bool {
        let mut state = self.0.get();
        if state.is_working != is_working {
            state = State { is_working, since: Some(Instant::now()), ways: None, ..state };
        }
        if !glides || state.since.is_some_and(|since| since.elapsed() >= GLIDES) {
            state = State { since: None, ways: None, last: None, ..state };
        }
        self.0.set(state);
        state.since.is_none()
    }

    /// Where it is on the way. `turn` is where in their circle all others are right now.
    fn at(&self, turn: f32) -> Pose {
        let mut state = self.0.get();
        let whole = GLIDES.as_secs_f32();
        let passed = state.since.map_or(whole, |since| since.elapsed().as_secs_f32()).min(whole);
        let ways = *state.ways.get_or_insert_with(|| {
            let from = match state.last {
                Some(last) => last.arcs.map(|angle| Turning { angle, speed: 0. }),
                None if state.is_working => [Turning::default(); 2],
                None => circling(turn),
            };
            let to = match state.is_working {
                true => circling((turn + (whole - passed) / CIRCLE.as_secs_f32()).fract()),
                false => [Turning::default(); 2],
            };
            ways(from, to)
        });
        let t = passed / whole;
        let work = if state.is_working { t } else { 1. - t };
        let work = work * work * (3. - 2. * work);
        let pose = Pose { arcs: ways.map(|(from, to)| between(from, to, t)), swell: swelling(turn) * work, work };
        state.last = Some(pose);
        self.0.set(state);
        pose
    }
}

/// How both arcs get to these places in the circle. The way is long enough that neither of them has to turn back, and
/// neither of them overtakes the other.
fn ways(from: [Turning; 2], to: [Turning; 2]) -> [(Turning, Turning); 2] {
    const LEAST: f32 = 90.;
    let first = from[0].angle + LEAST + (to[0].angle - from[0].angle - LEAST).rem_euclid(360.);
    let second = first + to[1].angle - to[0].angle;
    [(from[0], Turning { angle: first, ..to[0] }), (from[1], Turning { angle: second, ..to[1] })]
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
        assert_eq!(parts.len(), ARCS.len() + 1);
        for part in parts {
            assert!(part.colors.iter().all(|color| Rgba::try_from(color.as_str()).is_ok()));
        }
    }

    #[test]
    fn never_jumps_or_turns_back() {
        for start in (0..20).map(|start| start as f32 / 20.) {
            let later = (start + GLIDES.as_secs_f32() / CIRCLE.as_secs_f32()).fract();
            for (from, to) in [([Turning::default(); 2], circling(later)), (circling(start), [Turning::default(); 2])] {
                for ((from, end), to) in ways(from, to).into_iter().zip(to) {
                    assert!((between(from, end, 0.) - from.angle).abs() < 0.01);
                    let off = (between(from, end, 1.) - to.angle).rem_euclid(360.);
                    assert!(off.min(360. - off) < 0.01, "it ends {off} degrees beside the place");
                    let way: Vec<_> = (0..=60).map(|step| between(from, end, step as f32 / 60.)).collect();
                    assert!(way.windows(2).all(|two| two[1] - two[0] > -1.5), "from {from:?} to {end:?}: {way:?}");
                }
            }
        }
    }
}
