use std::f32::consts::TAU;

use glam::Vec3;
use jiff::Timestamp;

use crate::{
    View,
    heaven::{self, Spot, sun_over},
};

/// One picture of the earth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// In pixels.
    pub size: (u32, u32),
    pub moment: Timestamp,
    pub camera: Camera,
    /// Seconds, for the clouds and the northern lights.
    pub life: f32,
}

/// Where the camera is and what it sees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// What lies right below it.
    pub over: Spot,
    /// From the middle of the earth, which has the radius 1.
    pub distance: f32,
    /// Where the middle of the earth is in the picture, from -1 to 1 rightwards and upwards, as long as there is no tilt.
    pub middle: [f32; 2],
    /// Half of what the camera sees upwards at the distance 1.
    pub lens: f32,
    /// Degrees that the camera looks up from the ground, towards the north.
    pub tilt: f32,
    /// Degrees that it leans to the left.
    pub roll: f32,
}

impl Camera {
    /// The distance from which the earth has this radius in the picture, where 1 is half of its height.
    pub fn distance_for(radius: f32, lens: f32) -> f32 {
        (1. + (radius * lens).powi(-2)).sqrt()
    }

    /// Somewhere on the way to another one, from 0 to 1. It comes closer to the ground at an even pace.
    pub fn towards(self, there: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let height = mix((self.distance - 1.).ln(), (there.distance - 1.).ln()).exp();
        let (a, b, t64) = (self.over, there.over, f64::from(t));
        let east = (b.longitude - a.longitude + 180.).rem_euclid(360.) - 180.;
        Self {
            over: Spot { latitude: a.latitude + (b.latitude - a.latitude) * t64, longitude: a.longitude + east * t64 },
            distance: 1. + height,
            middle: [mix(self.middle[0], there.middle[0]), mix(self.middle[1], there.middle[1])],
            lens: mix(self.lens, there.lens),
            tilt: mix(self.tilt, there.tilt),
            roll: mix(self.roll, there.roll),
        }
    }
}

impl Shot {
    pub(crate) fn view(&self) -> View {
        View {
            sun: sun_over(self.moment).direction(),
            // Once around in a few hours. In truth they take many days, but nobody would see that.
            drift: (self.life / 9000.).fract(),
            light: 0.44,
            life: self.life,
            turned: heaven::turned(self.moment) as f32 % TAU,
            ..self.camera.view_in(self.size)
        }
    }
}

impl Camera {
    /// What it sees in a picture of this size, without a sun or anything that moves.
    fn view_in(&self, (width, height): (u32, u32)) -> View {
        let Self { over, distance, middle, lens, tilt, roll } = *self;
        let out = over.direction();
        let east = Vec3::Z.cross(out).normalize_or(Vec3::Y);
        let north = out.cross(east);
        let (sin, cos) = tilt.to_radians().sin_cos();
        let (ahead, up) = (north * sin - out * cos, north * cos + out * sin);
        let (sin, cos) = roll.to_radians().sin_cos();
        let (width, height) = (width as f32, height as f32);
        View {
            eye: out * distance,
            high: lens,
            right: east * cos + up * sin,
            wide: lens * width / height,
            up: up * cos - east * sin,
            ahead,
            middle,
            pixel: 2. / height,
            ..bytemuck::Zeroable::zeroed()
        }
    }
}
