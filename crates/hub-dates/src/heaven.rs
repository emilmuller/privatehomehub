//! Where the sun and the moon stand in the sky over a place.

use std::f64::consts::{PI, TAU};

use astro::{coords, lunar, time::mn_sidr};
use jiff::Timestamp;

use crate::sun::sun;

const DAY: f64 = 86_400.0;
const UNIX_EPOCH_JULIAN: f64 = 2_440_587.5;
/// How far the axis of the earth leans.
const TILT: f64 = 0.409_05;
/// How much lower the moon stands for somebody on the ground than it would from the middle of the earth.
const SO_NEAR: f64 = 0.951;

/// All of it in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    /// Over the horizon, or under it when that is negative.
    pub height: f64,
    /// Clockwise from north, from 0 to 360.
    pub azimuth: f64,
    /// How far the sky has turned since it stood highest, from -180 to 180.
    pub past: f64,
    /// How far past that it goes down: 90 at the equator, 0 when it never comes up and 180 when it never sets.
    pub sets: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moon {
    pub stand: Stand,
    /// How much of what we see of it is lit, from 0 to 1.
    pub lit: f64,
    /// Where the sun shines on it from, as somebody who looks at it sees it: degrees from its right side upwards.
    pub lit_from: f64,
    /// How far its north leans to the right, as somebody who looks at it sees it, from -180 to 180. Seen from the
    /// south, it stands on its head.
    pub leans: f64,
}

impl Stand {
    /// All in radians. `turn` is how far the sky has turned since it stood highest.
    fn of(turn: f64, declination: f64, latitude: f64) -> Self {
        let latitude = latitude.clamp(-89.9, 89.9).to_radians();
        // From the south, as astronomers count it.
        let azimuth = coords::az_frm_eq(turn, declination, latitude) + PI;
        let sets = (-latitude.tan() * declination.tan()).clamp(-1.0, 1.0).acos();
        Self {
            height: coords::alt_frm_eq(turn, declination, latitude).to_degrees(),
            azimuth: azimuth.to_degrees().rem_euclid(360.0),
            past: ((turn + PI).rem_euclid(TAU) - PI).to_degrees(),
            sets: sets.to_degrees(),
        }
    }
}

pub fn sun_stands(moment: Timestamp, latitude: f64, longitude: f64) -> Stand {
    let seconds = seconds(moment);
    let (declination, ahead) = sun(seconds);
    let turn = ((seconds + ahead) / DAY + longitude / 360.0 - 0.5) * TAU;
    Stand::of(turn, declination, latitude)
}

pub fn moon_stands(moment: Timestamp, latitude: f64, longitude: f64) -> Moon {
    let julian = seconds(moment) / DAY + UNIX_EPOCH_JULIAN;
    let (place, _) = lunar::geocent_ecl_pos(julian);
    let ascension = coords::asc_frm_ecl(place.long, place.lat, TILT);
    let declination = coords::dec_frm_ecl(place.long, place.lat, TILT);
    let turn = mn_sidr(julian) + longitude.to_radians() - ascension;
    let mut stand = Stand::of(turn, declination, latitude);
    stand.height -= SO_NEAR * stand.height.to_radians().cos();

    let sun = sun_stands(moment, latitude, longitude);
    let ((sun_up, sun_flat), (up, flat)) = (sun.height.to_radians().sin_cos(), stand.height.to_radians().sin_cos());
    let (aside, ahead) = (sun.azimuth - stand.azimuth).to_radians().sin_cos();
    // The angle between the two, as we see them. Full is when they stand on opposite sides.
    let apart = sun_up * up + sun_flat * flat * ahead;
    let lit_from = (sun_up * flat - sun_flat * up * ahead).atan2(sun_flat * aside).to_degrees();

    // The sky leans as it turns, and the moon stands upright on the way that the earth takes around the sun.
    let latitude = latitude.clamp(-89.9, 89.9).to_radians();
    let sky = turn.sin().atan2(latitude.tan() * declination.cos() - declination.sin() * turn.cos());
    let (aside, ahead) = (-PI / 2.0 - ascension).sin_cos();
    let way = (TILT.sin() * aside).atan2(TILT.cos() * declination.cos() - TILT.sin() * declination.sin() * ahead);
    let leans = ((sky - way + PI).rem_euclid(TAU) - PI).to_degrees();
    Moon { stand, lit: (1.0 - apart) / 2.0, lit_from, leans }
}

fn seconds(moment: Timestamp) -> f64 {
    moment.as_millisecond() as f64 / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sun_height;

    const OSLO: (f64, f64) = (59.91, 10.75);

    #[track_caller]
    fn is_near(found: f64, wanted: f64, by: f64) {
        assert!((found - wanted).abs() < by, "{found} is not {wanted}");
    }

    #[test]
    fn the_sun_stands_in_the_south_at_noon() {
        // Noon by the sun in Oslo on that day.
        let noon = sun_stands("2026-12-23T11:18:00Z".parse().unwrap(), OSLO.0, OSLO.1);
        is_near(noon.azimuth, 180.0, 0.5);
        is_near(noon.past, 0.0, 0.5);
        is_near(noon.height, 6.65, 0.1);
        is_near(noon.sets, 41.6, 0.5);
        // South of it, the sun stands in the north.
        let noon = sun_stands("2026-12-23T01:54:00Z".parse().unwrap(), -33.87, 151.21);
        assert!(!(2.0..358.0).contains(&noon.azimuth), "{noon:?}");
        let morning = "2026-12-23T08:40:00Z".parse().unwrap();
        let sun = sun_stands(morning, OSLO.0, OSLO.1);
        is_near(sun.height, sun_height(morning, OSLO.0, OSLO.1), 0.001);
        assert!((140.0..146.0).contains(&sun.azimuth) && sun.past < 0.0, "{sun:?}");
    }

    #[test]
    fn the_moon_comes_up_when_the_almanac_says() {
        // In Greenwich, the full moon of 24 December 2026 stands highest around midnight, high as it does in winter.
        let full = moon_stands("2026-12-24T01:28:00Z".parse().unwrap(), 51.48, 0.0);
        assert!(full.lit > 0.995 && full.stand.height > 55.0, "{full:?}");
        // New on 9 December 2026.
        assert!(moon_stands("2026-12-09T00:52:00Z".parse().unwrap(), 51.48, 0.0).lit < 0.005);
        // A growing moon in the evening is lit from the right in the north, and from the left in the south.
        let evening = |latitude| moon_stands("2026-12-17T17:00:00Z".parse().unwrap(), latitude, 0.0);
        assert!(evening(51.48).lit_from.abs() < 90.0, "{:?}", evening(51.48));
        assert!(evening(-35.0).lit_from.abs() > 90.0, "{:?}", evening(-35.0));
        // Around its highest, it stands upright in the north and on its head in the south. It leans to the left when
        // it comes up, and to the right when it goes down.
        let at = |moment: &str, latitude| moon_stands(moment.parse().unwrap(), latitude, 0.0).leans;
        assert!(at("2026-12-24T00:20:00Z", 51.48).abs() < 12.0);
        assert!(at("2026-12-24T00:20:00Z", -35.0).abs() > 168.0);
        assert!(at("2026-12-23T17:00:00Z", 51.48) < -20.0 && at("2026-12-24T07:00:00Z", 51.48) > 20.0);
    }
}
