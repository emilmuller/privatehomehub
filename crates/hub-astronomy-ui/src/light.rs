use gpui_kit::{Hsla, Rgba, rgb};
use hub_astronomy::{Body, Position, half_width};

/// The colors of the air when the sun stands so high, in degrees: at the top, in the middle, at the horizon, and those of
/// the ground.
const LIGHTS: [(f64, [u32; 4]); 7] = [
    (-16., [0x050a1c, 0x0c1737, 0x1d2f5e, 0x05080f]),
    (-10., [0x0a1433, 0x1c2b5e, 0x4b4a80, 0x070b15]),
    (-5., [0x17275a, 0x47508f, 0xc9808a, 0x0c111d]),
    (-1., [0x2d4a8c, 0x8d7fb0, 0xf5a47c, 0x141a27]),
    (4., [0x4277bd, 0x8fb2da, 0xf6d3a8, 0x28344a]),
    (12., [0x3678c8, 0x72ace2, 0xb9d8ee, 0x35485a]),
    (40., [0x2470cc, 0x5fa8ea, 0xb0d6f2, 0x3b5265]),
];

#[derive(Clone, Copy)]
pub struct Light {
    sun: f64,
    pub top: Hsla,
    pub middle: Hsla,
    pub low: Hsla,
    pub ground: Hsla,
}

impl Light {
    pub fn at(sun: f64) -> Self {
        let after = LIGHTS.iter().position(|(height, _)| *height > sun).unwrap_or(LIGHTS.len() - 1);
        let ((low, from), (high, to)) = (LIGHTS[after.saturating_sub(1)], LIGHTS[after]);
        let share = if low == high { 0. } else { ((sun - low) / (high - low)).clamp(0., 1.) as f32 };
        let [top, middle, low, ground] = std::array::from_fn(|at| mix(rgb(from[at]), rgb(to[at]), share).into());
        Self { sun, top, middle, low, ground }
    }

    /// 0 while the sky is too bright for any star, 1 in the dark.
    pub fn stars(&self) -> f32 {
        ((-self.sun - 4.) / 9.).clamp(0., 1.) as f32
    }
}

pub fn mix(a: Rgba, b: Rgba, share: f32) -> Rgba {
    let blend = |a: f32, b: f32| a + (b - a) * share;
    Rgba { r: blend(a.r, b.r), g: blend(a.g, b.g), b: blend(a.b, b.b), a: blend(a.a, b.a) }
}

/// How high the sun would stand on a day without an eclipse when it is as bright as this. It only gets dark in the last
/// moments before the moon covers all of it.
pub fn during_eclipse(height: f64, sun: Position, moon: Position) -> f64 {
    let (sun_wide, moon_wide) = (half_width(Body::Sun, sun.distance), half_width(Body::Moon, moon.distance));
    let covered = (sun_wide + moon_wide - sun.at.apart(moon.at)) / (2. * sun_wide);
    let dark = ((covered - 0.94) / 0.06).clamp(0., 1.);
    height + (height.min(-8.) - height) * dark * dark
}
