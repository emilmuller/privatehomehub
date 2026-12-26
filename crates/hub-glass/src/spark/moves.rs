//! How the assistant's icon moves. Three lights, and a language that people understand without learning it: what listens
//! takes in, what thinks turns within itself, what speaks gives out, and what is done comes to rest.
//!
//! There is never a cut. When the mood changes, the lights keep the way and the speed that they have, and a spring takes
//! them over to what they do next. So it can also change its mind at any time.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use bytemuck::{Pod, Zeroable};

/// What the assistant is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    /// Nothing. This is the icon as it is drawn.
    #[default]
    Resting,
    /// Somebody talks or writes to it. The lights melt into one drop, and what it hears runs through that to its middle.
    Listening,
    /// The big light turns by a quarter again and again, and the small ones go around it.
    Thinking,
    /// The big light grows with every word, and sparks fly off.
    Speaking,
}

/// One of the lights. Lengths are in halves of the icon, counted from its middle, and up is more than 0.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct Light {
    pub place: [f32; 2],
    pub size: f32,
    /// From 0 for a drop to 1 for a sparkle.
    pub pointed: f32,
    pub turn: f32,
    pub stretch: f32,
    /// How much light it has within.
    pub shine: f32,
}

/// All that moves. It's only numbers, so that a spring can move every one of them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct Pose {
    /// The first is the big one.
    pub lights: [Light; 3],
    /// How far apart two lights begin to melt into each other.
    pub melts: f32,
    /// How much the colours flow.
    pub flow: f32,
    /// Which way sound runs: 1 to the middle, -1 out.
    pub way: f32,
    pub ripple: f32,
    pub halo: f32,
    /// The radius of a picture in the place of the big light, or 0.
    pub picture: f32,
}

const NUMBERS: usize = size_of::<Pose>() / size_of::<f32>();
type Numbers = [f32; NUMBERS];
/// Which of the numbers are how far a light has turned.
const TURNS: [usize; 3] = [4, 11, 18];

/// Where the lights rest, as in the drawing of the icon: each with its place and its size.
pub const AT_REST: [([f32; 2], f32); 3] = [([0.192, -0.033], 0.80), ([-0.608, 0.60], 0.375), ([-0.592, -0.65], 0.317)];

/// How large a picture is while the assistant does something. The lights need room around it then.
pub const PICTURE: f32 = 0.74;

/// How long after a change everything is where it belongs.
pub(super) const SETTLES: f32 = 1.2;

impl Pose {
    /// What it is like to be in this mood `t` seconds after the beginning, when it's this loud, from 0 to 1.
    pub fn of(mood: Mood, t: f32, loud: f32, has_picture: bool) -> Self {
        let pose = match mood {
            Mood::Resting => Self::resting(),
            Mood::Listening => Self::listening(t, loud),
            Mood::Thinking => Self::thinking(t),
            Mood::Speaking => Self::speaking(t, loud),
        };
        if has_picture { pose.around_a_picture(mood, t, loud) } else { pose }
    }

    fn resting() -> Self {
        let lights = AT_REST.map(|(place, size)| Light {
            place,
            size,
            pointed: 1.,
            turn: 0.,
            stretch: 0.,
            shine: 0.,
        });
        Self { lights, melts: 0.02, flow: 0., way: 0., ripple: 0., halo: 0.16, picture: 0. }
    }

    fn listening(t: f32, loud: f32) -> Self {
        let big = Light {
            place: [0.; 2],
            size: 0.90 + 0.025 * (t * 2.2).sin() + 0.17 * loud,
            pointed: 0.,
            turn: 0.,
            stretch: 0.05 * (t * 1.7).sin() * (1. + loud),
            shine: 0.04 + 0.10 * loud,
        };
        // They swim in the big one.
        let small = |which: f32| {
            let angle = t * (1.15 + 0.25 * which) + which * PI * 0.95;
            let far = 0.33 + 0.13 * loud;
            Light {
                place: [angle.cos() * far, (angle * 1.17).sin() * far],
                size: 0.46 + 0.14 * loud,
                pointed: 0.,
                turn: 0.,
                stretch: 0.,
                shine: 0.10 + 0.25 * loud,
            }
        };
        Self {
            lights: [big, small(0.), small(1.)],
            melts: 0.40,
            flow: 1.,
            way: 1.,
            ripple: 0.010 + 0.062 * loud,
            halo: 0.5 + 0.8 * loud,
            picture: 0.,
        }
    }

    fn thinking(t: f32) -> Self {
        let beat = t / 1.15;
        let big = Light {
            place: [0.; 2],
            size: 0.70 + 0.03 * (beat * TAU).cos(),
            pointed: 1.,
            turn: -quarters(beat),
            stretch: 0.,
            shine: 0.10,
        };
        let small = |which: f32| {
            let ([x, y], front) = orbit(t, which);
            Light {
                place: [x * 0.98, y * 0.98],
                size: (0.36 - 0.03 * which) * (1. + 0.28 * front),
                pointed: 0.,
                turn: 0.,
                stretch: 0.,
                shine: 0.12,
            }
        };
        let lights = [big, small(0.), small(1.)];
        Self { lights, melts: 0.36, flow: 0.8, way: 0., ripple: 0., halo: 0.6, picture: 0. }
    }

    fn speaking(t: f32, loud: f32) -> Self {
        let big = Light {
            place: [0.; 2],
            size: 0.74 + 0.26 * loud,
            pointed: 1. - 0.10 * loud,
            turn: 0.10 * (t * 1.9).sin(),
            stretch: 0.10 * loud * (t * 7.3).sin(),
            shine: 0.18 + 0.62 * loud,
        };
        let lights = [big, spark(t, 0, 0.42), spark(t, 1, 0.32)];
        Self { lights, melts: 0.20, flow: 0.6, way: -1., ripple: 0., halo: 0.45 + 1.0 * loud, picture: 0. }
    }

    /// The same for somebody's picture, which is there instead of the big light. The small ones rest behind it.
    fn around_a_picture(mut self, mood: Mood, t: f32, loud: f32) -> Self {
        self.picture = if mood == Mood::Resting { 1. } else { PICTURE };
        let [big, small @ ..] = &mut self.lights;
        *big = Light { place: [0.; 2], size: self.picture, pointed: 0., turn: 0., stretch: 0., shine: 0. };
        for (which, light) in small.iter_mut().enumerate() {
            let which = which as f32;
            match mood {
                Mood::Resting => {
                    light.place = light.place.map(|place| place * 0.6);
                    light.size = 0.2;
                }
                Mood::Listening | Mood::Thinking => {
                    let ([x, y], front) = orbit(t * pace_around(mood), which);
                    light.place = [x * 1.04, y * 1.04];
                    light.size = (0.31 - 0.03 * which) * (1. + 0.2 * front) + 0.12 * loud;
                }
                // The sparks fly from behind it.
                Mood::Speaking => {}
            }
        }
        // There is no room between them and the picture that they could melt into.
        Self { melts: 0.02, flow: 0., way: self.way.min(0.), ripple: 0., halo: self.halo * 0.7, ..self }
    }

    fn numbers(self) -> Numbers {
        bytemuck::cast(self)
    }

    fn from_numbers(numbers: Numbers) -> Self {
        bytemuck::cast(numbers)
    }
}

/// How quickly the small lights go around a picture.
fn pace_around(mood: Mood) -> f32 {
    if mood == Mood::Thinking { 1. } else { 0.55 }
}

/// Whether each small light belongs behind a picture now.
pub(super) fn is_behind(mood: Mood, t: f32) -> [bool; 2] {
    match mood {
        Mood::Resting | Mood::Speaking => [true; 2],
        Mood::Listening | Mood::Thinking => [0., 1.].map(|which| orbit(t * pace_around(mood), which).1 < 0.),
    }
}

/// Turns by a quarter on every beat: quickly, and with a little swing at the end.
fn quarters(beat: f32) -> f32 {
    let x = (beat.fract() / 0.62).min(1.);
    (beat.floor() + 1. - (1. - x).powi(3) * (x * 4.2).cos()) * FRAC_PI_2
}

/// Where a small light is on its way around the big one, and how far in front, from -1 to 1. The way is a circle that one
/// sees from the side and tilted.
fn orbit(t: f32, which: f32) -> ([f32; 2], f32) {
    const PERIOD: f32 = 2.3;
    const TILT: f32 = 0.62;
    let angle = 0.4 - (t * TAU / PERIOD + which * PI);
    let (x, y) = (angle.cos(), angle.sin() * 0.347);
    let (sin, cos) = TILT.sin_cos();
    ([x * cos - y * sin, x * sin + y * cos], -angle.sin())
}

/// A spark that flies off again and again, each time another way.
fn spark(t: f32, which: usize, size: f32) -> Light {
    let flight = t * 0.95 + which as f32 * 0.5;
    let over = flight.fract();
    let angle = [0.8, -2.2][which] + flight.floor() * 2.399 + over * 0.9;
    let far = 0.12 + 1.12 * (1. - (1. - over).powi(2));
    Light {
        place: [angle.cos() * far, angle.sin() * far],
        size: size * (over * 5.).min(1.) * (1. - over).powf(0.7),
        pointed: 1.,
        turn: over * 2.,
        stretch: 0.,
        shine: 0.15,
    }
}

/// How loud somebody is who reads out what is being written, from 0 to 1: it goes up and down with the syllables. Words
/// that come in evenly would look dead without that.
pub(super) fn voice(t: f32) -> f32 {
    let syllable = (0.5 + 0.5 * (t * TAU * 2.1 + (t * 3.1).sin() * 1.4).sin()).powf(1.5);
    syllable * (0.55 + 0.45 * (t * 1.7 + 1.).sin())
}

/// What is left of the way that the lights went before the mood changed. A spring takes it away.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rest {
    off: Numbers,
    speed: Numbers,
    spring: Spring,
}

#[derive(Clone, Copy, Debug)]
struct Spring {
    pace: f32,
    damping: f32,
}

/// Lands on the icon with a little swing.
const HOME: Spring = Spring { pace: 13.5, damping: 0.62 };
const ON: Spring = Spring { pace: 12., damping: 0.74 };

impl Rest {
    /// From where the lights are, and where they were a moment before, to where the next mood wants them.
    pub fn new(now: Pose, before: Pose, moment: f32, next: Pose, mood: Mood) -> Self {
        let (now, before, next) = (now.numbers(), before.numbers(), next.numbers());
        let mut off: Numbers = std::array::from_fn(|i| now[i] - next[i]);
        for turn in TURNS {
            // A sparkle looks the same after a quarter of a turn, so it takes the short way.
            off[turn] = (off[turn] + FRAC_PI_4).rem_euclid(FRAC_PI_2) - FRAC_PI_4;
        }
        let speed = std::array::from_fn(|i| (now[i] - before[i]) / moment);
        Self { off, speed, spring: if mood == Mood::Resting { HOME } else { ON } }
    }

    /// The pose with what is left after so many seconds.
    pub fn on(&self, pose: Pose, seconds: f32) -> Pose {
        let Spring { pace, damping } = self.spring;
        let swings = pace * (1. - damping * damping).sqrt();
        let left = (-damping * pace * seconds).exp();
        let (sin, cos) = (swings * seconds).sin_cos();
        let mut numbers = pose.numbers();
        for (i, number) in numbers.iter_mut().enumerate() {
            let (off, speed) = (self.off[i], self.speed[i]);
            *number += left * (off * cos + (speed + damping * pace * off) / swings * sin);
        }
        Pose::from_numbers(numbers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_goes_on_from_where_the_lights_are_and_comes_to_an_end() {
        let moment = 0.004;
        let (before, now) = (Pose::of(Mood::Thinking, 1.2, 0., false), Pose::of(Mood::Thinking, 1.2 + moment, 0., false));
        let home = Pose::of(Mood::Resting, 0., 0., false);
        let rest = Rest::new(now, before, moment, home, Mood::Resting);
        for (i, (number, was)) in rest.on(home, 0.).numbers().into_iter().zip(now.numbers()).enumerate() {
            let off = if TURNS.contains(&i) { (number - was + 0.1).rem_euclid(FRAC_PI_2) - 0.1 } else { number - was };
            assert!(off.abs() < 1e-3, "number {i} jumps from {was} to {number}");
        }
        for (number, goal) in rest.on(home, SETTLES).numbers().into_iter().zip(home.numbers()) {
            assert!((number - goal).abs() < 1e-3, "{number} is not {goal} yet");
        }
    }

    #[test]
    fn nothing_jumps_within_a_mood() {
        for mood in [Mood::Listening, Mood::Thinking] {
            for has_picture in [false, true] {
                for step in 0..2000 {
                    let at = |step: i32| Pose::of(mood, step as f32 / 240., 0.5, has_picture).numbers();
                    let [one, next] = [at(step), at(step + 1)];
                    let far = one.iter().zip(next).map(|(one, next)| (one - next).abs()).fold(0., f32::max);
                    assert!(far < 0.06, "{mood:?} jumps by {far} after {step} steps");
                }
            }
        }
    }
}
