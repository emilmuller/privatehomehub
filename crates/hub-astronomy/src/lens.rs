use crate::Direction;

/// The sky as somebody sees it who looks in one direction, on a flat picture. Like with a wide lens (stereographic), so
/// that the figures in the stars keep their shape.
#[derive(Debug, Clone, Copy)]
pub struct Lens {
    azimuth: f64,
    /// Sine and cosine of the height that is in the middle.
    tilt: (f64, f64),
    /// Pixels for one radian in the middle.
    scale: f64,
    middle: f64,
}

/// So many degrees of sky are over what it is about.
const OVER: f64 = 16.;
/// With less than this, it would be a close-up, in which nobody recognizes the sky.
const LEAST: f64 = 44.;

impl Lens {
    /// With the horizon at `ground` pixels from the top, and `at` in the picture, in the middle from left to right.
    pub fn on(at: Direction, ground: f64) -> Self {
        let top = (at.height + OVER).clamp(LEAST, 100.).to_radians();
        // The horizon is as far under the middle as the top is over it.
        let half = 2. * (top / 4.).tan();
        Self { azimuth: at.azimuth, tilt: (top / 2.).sin_cos(), scale: ground / (2. * half), middle: ground / 2. }
    }

    /// How far to the right of the middle and how far from the top something is, in pixels. None if it is behind whoever
    /// looks.
    pub fn place(&self, at: Direction) -> Option<(f64, f64)> {
        let (sin, cos) = at.height.to_radians().sin_cos();
        let (side, ahead) = (at.azimuth - self.azimuth).to_radians().sin_cos();
        let (sin_tilt, cos_tilt) = self.tilt;
        let near = sin_tilt * sin + cos_tilt * cos * ahead;
        // Things get infinitely large towards the back.
        if near < -0.5 {
            return None;
        }
        let bigger = 2. / (1. + near) * self.scale;
        let up = cos_tilt * sin - sin_tilt * cos * ahead;
        Some((bigger * cos * side, self.middle - bigger * up))
    }

    /// Pixels for one degree in the middle.
    pub fn degree(&self) -> f64 {
        self.scale.to_radians()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_horizon_is_at_the_ground_and_nothing_is_cut_off() {
        for height in [-5., 3., 20., 45., 70., 89.] {
            let at = Direction { azimuth: 350., height };
            let lens = Lens::on(at, 180.);
            let place = |azimuth, height| lens.place(Direction { azimuth, height }).unwrap();
            let (x, y) = place(350., 0.);
            assert!(x.abs() < 1e-9 && (y - 180.).abs() < 1e-6, "{x} {y}");
            let (x, y) = place(350., height);
            assert!(x.abs() < 1e-9 && y > 10. && (y < 180. || height < 0.), "{height}: {y}");
            // East is on the right of north, also across the full circle.
            assert!(place(10., 0.).0 > 40. && place(330., 0.).0 < -40.);
        }
        let lens = Lens::on(Direction { azimuth: 180., height: 10. }, 180.);
        assert_eq!(lens.place(Direction { azimuth: 0., height: 0. }), None);
    }
}
