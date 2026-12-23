//! Where the sun and the stars are.

use glam::Vec3;
use jiff::Timestamp;

/// All stars that people can see without help, from the catalogue of d3-celestial (© 2015 Olaf Frohn, BSD-3-Clause).
/// Each has 8 bytes: right ascension, declination, magnitude and colour index.
pub(crate) const STARS: &[u8] = include_bytes!("stars.bin");

/// A spot on earth, in degrees north and east.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub latitude: f64,
    pub longitude: f64,
}

impl Spot {
    /// From the middle of the earth, with the north pole on z and the meridian of Greenwich on x.
    pub(crate) fn direction(self) -> Vec3 {
        let (north, up) = self.latitude.to_radians().sin_cos();
        let (east, ahead) = self.longitude.to_radians().sin_cos();
        Vec3::new((up * ahead) as f32, (up * east) as f32, north as f32)
    }
}

/// Days since noon on the first of January 2000.
fn days(moment: Timestamp) -> f64 {
    moment.as_millisecond() as f64 / 86_400_000. - 10_957.5
}

/// Where the sun stands right overhead, to within a hundredth of a degree
/// (<https://aa.usno.navy.mil/faq/sun_approx>).
pub fn sun_over(moment: Timestamp) -> Spot {
    let days = days(moment);
    let anomaly = (357.529 + 0.985_600_28 * days).to_radians();
    let mean = 280.459 + 0.985_647_36 * days;
    let along = (mean + 1.915 * anomaly.sin() + 0.020 * (2. * anomaly).sin()).to_radians();
    let tilt = (23.439 - 0.000_000_36 * days).to_radians();
    let ascension = (tilt.cos() * along.sin()).atan2(along.cos());
    let longitude = (ascension - turned(moment)).to_degrees();
    Spot {
        latitude: (tilt.sin() * along.sin()).asin().to_degrees(),
        longitude: (longitude + 180.).rem_euclid(360.) - 180.,
    }
}

/// How far the earth has turned below the stars, in radians (Greenwich mean sidereal time).
pub(crate) fn turned(moment: Timestamp) -> f64 {
    (280.460_618_37 + 360.985_647_366_29 * days(moment)).rem_euclid(360.).to_radians()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn sun_at(moment: &str, latitude: f64, longitude: f64) {
        let sun = sun_over(moment.parse().unwrap());
        assert!((sun.latitude - latitude).abs() < 0.05, "{sun:?}");
        assert!((sun.longitude - longitude).abs() < 0.05, "{sun:?}");
    }

    #[test]
    fn the_sun_is_where_it_belongs() {
        // The solstices of 2026, with the equation of time from the almanac: -1:51 and +1:44 minutes.
        sun_at("2026-06-21T08:25:00Z", 23.44, 54.2);
        sun_at("2026-12-21T20:50:00Z", -23.44, -132.9);
        // The equinox.
        sun_at("2026-03-20T14:46:00Z", 0., -39.6);
    }
}
