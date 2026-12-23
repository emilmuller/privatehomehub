use serde::{Deserialize, Serialize};

/// How somebody changed a photo. It always starts from the photo as it was taken, so nothing is ever lost.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Quarters clockwise, from 0 to 3.
    #[serde(default)]
    pub turns: u8,
    /// Degrees clockwise after that, to put a horizon straight. The photo gets as much larger as it takes to have no
    /// empty corners.
    #[serde(default)]
    pub tilt: f32,
    /// What is left of it then.
    #[serde(default)]
    pub crop: Crop,
}

/// A part of a picture. Everything counts from its top left corner, with 1 as its width and height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for Crop {
    fn default() -> Self {
        Self { x: 0., y: 0., width: 1., height: 1. }
    }
}

impl Default for Edit {
    fn default() -> Self {
        Self { turns: 0, tilt: 0., crop: Crop::default() }
    }
}

/// More than that is a quarter in the other direction.
pub const MOST_TILT: f32 = 45.;

impl Edit {
    /// Whether the photo is as it was.
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }

    pub fn is_valid(&self) -> bool {
        let Crop { x, y, width, height } = self.crop;
        let inside = |from: f32, size: f32| from >= 0. && size >= 0.01 && from + size <= 1.001;
        self.turns < 4 && self.tilt.abs() <= MOST_TILT && inside(x, width) && inside(y, height)
    }

    /// Width by height after the quarters.
    fn turned(&self, aspect: f32) -> f32 {
        if self.turns.is_multiple_of(2) { aspect } else { 1. / aspect }
    }

    /// How much larger the photo gets when it is tilted. `aspect` is its width by its height at that moment.
    pub fn growth(&self, aspect: f32) -> f32 {
        let (sin, cos) = self.tilt.abs().to_radians().sin_cos();
        cos + sin * aspect.max(1. / aspect)
    }

    /// Where something in the photo as it was taken is afterwards. Outside of 0 to 1 it was cut off. `aspect` is the
    /// width by the height of the photo as it was taken.
    pub fn forward(&self, (x, y): (f32, f32), aspect: f32) -> (f32, f32) {
        let (x, y) = (0..self.turns).fold((x, y), |(x, y), _| (1. - y, x));
        let aspect = self.turned(aspect);
        let growth = self.growth(aspect);
        let (sin, cos) = self.tilt.to_radians().sin_cos();
        let (x, y) = ((x - 0.5) * aspect, y - 0.5);
        let (x, y) = ((x * cos - y * sin) * growth / aspect + 0.5, (x * sin + y * cos) * growth + 0.5);
        ((x - self.crop.x) / self.crop.width, (y - self.crop.y) / self.crop.height)
    }

    /// The other way round.
    pub fn backward(&self, (x, y): (f32, f32), aspect: f32) -> (f32, f32) {
        let (x, y) = (x * self.crop.width + self.crop.x, y * self.crop.height + self.crop.y);
        let aspect = self.turned(aspect);
        let growth = self.growth(aspect);
        let (sin, cos) = self.tilt.to_radians().sin_cos();
        let (x, y) = ((x - 0.5) * aspect / growth, (y - 0.5) / growth);
        let point = ((x * cos + y * sin) / aspect + 0.5, -x * sin + y * cos + 0.5);
        (0..self.turns).fold(point, |(x, y), _| (y, 1. - x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let crop = Crop { x: 0.2, y: 0.1, width: 0.5, height: 0.7 };
        for (turns, tilt) in [(0, 0.), (1, 0.), (2, 12.), (3, -30.), (0, 45.)] {
            let edit = Edit { turns, tilt, crop };
            for point in [(0.1, 0.9), (0.5, 0.5), (0.33, 0.2)] {
                let back = edit.backward(edit.forward(point, 1.5), 1.5);
                assert!((back.0 - point.0).abs() < 1e-4 && (back.1 - point.1).abs() < 1e-4, "{edit:?} {back:?}");
            }
        }
        // The top left corner is at the top right after a quarter clockwise.
        assert_eq!(Edit { turns: 1, ..Default::default() }.forward((0., 0.), 1.5), (1., 0.));
    }

    #[test]
    fn no_empty_corners() {
        for tilt in [-45., -8., 3., 20., 45.] {
            for aspect in [0.5, 1., 1.78] {
                let edit = Edit { tilt, ..Default::default() };
                for corner in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
                    let (x, y) = edit.backward(corner, aspect);
                    let inside = |n: f32| (-1e-4..=1.0001).contains(&n);
                    assert!(inside(x) && inside(y), "{tilt} {aspect}: {x} {y}");
                }
            }
        }
    }
}
