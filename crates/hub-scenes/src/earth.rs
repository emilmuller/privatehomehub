//! From where the earth is seen.

use std::f64::consts::TAU;

use hub_earth::{Camera, Spot};

use crate::Shot;

pub(crate) fn seen(shot: &Shot) -> hub_earth::Shot {
    let Shot { size, moment, .. } = *shot;
    hub_earth::Shot { size, moment, camera: far(shot).towards(near(shot), shot.down), life: shot.life as f32 }
}

/// From where the whole earth is a ball: beside what people fill in, or above it in a narrow window.
fn far(shot: &Shot) -> Camera {
    const LENS: f32 = 0.2126;
    let Shot { home, life, arrived, lean: [right, up], .. } = *shot;
    let (radius, middle) = if shot.is_wide() { (1.12, [0.50, -0.30]) } else { (0.95, [0.1, 0.55]) };
    // Back and forth once in nine minutes, and at first from the side.
    let sway = 11. * (life / 540. * TAU).sin() as f32 - 38. * (1. - arrived) - 3. * right;
    Camera {
        over: Spot {
            // The home is a little above the middle, where the ball does not bend away yet.
            latitude: (home.latitude * 0.82).clamp(-62., 62.) + f64::from(1.6 * up),
            longitude: home.longitude + f64::from(sway),
        },
        distance: Camera::distance_for(radius * (0.86 + 0.14 * arrived), LENS),
        middle,
        lens: LENS,
        tilt: 0.,
        roll: 14.,
    }
}

/// From where the lights of the home are close, and the edge of the earth is an arc.
fn near(shot: &Shot) -> Camera {
    let Shot { home, life, lean: [right, up], .. } = *shot;
    let sway = 5. * (life / 420. * TAU).sin() as f32 - 1.2 * right;
    Camera {
        over: Spot {
            latitude: (home.latitude - 23.).clamp(-78., 60.) + f64::from(0.6 * up),
            longitude: home.longitude + f64::from(sway),
        },
        distance: 1.38,
        middle: [0., 0.],
        lens: 0.36,
        tilt: 34.,
        roll: -5.,
    }
}
