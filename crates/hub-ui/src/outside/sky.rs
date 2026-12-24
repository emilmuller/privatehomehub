//! Works out how it looks outside at a given moment: how high the sun stands, and the phase of the moon.

use std::f64::consts::TAU;

use jiff::{Span, Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::region;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    /// Degrees above the horizon, negative after sunset.
    pub sun_altitude: f64,
    /// 0 is new moon, 0.5 is full moon.
    pub moon_phase: f64,
    /// Whether the sun goes from right to left, as it does for whoever looks north to see it.
    pub leftward: bool,
}

impl Sky {
    /// The sky over a place on a fine day. Without a place, the time zone names a city, and that is close enough.
    pub fn at(moment: &ZonedDateTime, place: Option<Place>) -> Self {
        let place = place.unwrap_or_else(|| Place::of_time_zone(moment));
        let Sun { declination, solar } = Sun::over(place, moment);
        let hour_angle = (solar - 12.0) / 24.0 * TAU;
        let latitude = place.latitude.to_radians();
        let altitude =
            (latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * hour_angle.cos()).asin();
        Self {
            sun_altitude: altitude.to_degrees(),
            moon_phase: moon_phase(moment.timestamp()),
            leftward: place.latitude < 0.0,
        }
    }

    /// What there is to say about the sky, such as when the sun sets. Only a place makes that exact enough to say.
    pub fn outlook(moment: &ZonedDateTime, place: Option<Place>) -> Option<String> {
        let sky = Self::at(moment, place);
        let moon = (sky.is_dark() && (sky.moon_phase - 0.5).abs() < 0.03).then(|| "Full moon tonight.".to_owned());
        let sun = place.map(|place| {
            let Sun { declination, solar } = Sun::over(place, moment);
            let latitude = place.latitude.to_radians();
            // The air bends the light, so the sun shows itself a little before it is there.
            let edge = (-0.833_f64).to_radians().sin() - latitude.sin() * declination.sin();
            let half_day = edge / (latitude.cos() * declination.cos());
            if half_day >= 1.0 {
                return "The sun stays below the horizon today.".to_owned();
            }
            if half_day <= -1.0 {
                return "The sun does not set today.".to_owned();
            }
            let half_day = half_day.acos() / TAU * 24.0;
            let (rise, set) = (12.0 - half_day, 12.0 + half_day);
            let next = |solar_hour: f64| {
                let ahead = (solar_hour - solar).rem_euclid(24.0);
                moment.saturating_add(Span::new().seconds((ahead * 3600.0) as i64))
            };
            if (rise..set).contains(&solar) {
                return format!("The sun sets at {}.", region().time(next(set).time()));
            }
            let rises = next(rise);
            let day = if rises.date() > moment.date() { " tomorrow" } else { "" };
            format!("The sun rises{day} at {}.", region().time(rises.time()))
        });
        let words: Vec<String> = moon.into_iter().chain(sun).collect();
        (!words.is_empty()).then(|| words.join(" "))
    }

    /// Once the sun is gone and the first windows light up.
    pub fn is_dark(&self) -> bool {
        self.sun_altitude < -1.0
    }
}

/// Where the sun is on its way across the year and the day.
struct Sun {
    declination: f64,
    /// Hours since midnight by the sun, which stands highest at 12.
    solar: f64,
}

impl Sun {
    fn over(place: Place, moment: &ZonedDateTime) -> Self {
        let below = hub_earth::sun_over(moment.timestamp());
        let solar = (12.0 + (place.longitude - below.longitude) / 15.0).rem_euclid(24.0);
        Self { declination: below.latitude.to_radians(), solar }
    }
}

/// A spot on earth, in degrees north and east.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub latitude: f64,
    pub longitude: f64,
}

impl Place {
    /// Where people with the time zone of this computer live.
    pub(super) fn of_this_computer() -> Self {
        Self::of_time_zone(&ZonedDateTime::now())
    }

    fn of_time_zone(moment: &ZonedDateTime) -> Self {
        const PLACES: &str = include_str!("places.tab");
        let named = moment.time_zone().iana_name().and_then(|zone| {
            let line = PLACES.lines().find(|line| line.split('\t').nth(1) == Some(zone))?;
            Self::parse(line.split('\t').next()?)
        });
        named.unwrap_or_else(|| Self { latitude: 45.0, longitude: f64::from(moment.offset().seconds()) / 240.0 })
    }

    /// Reads `+5955+01045` or, with seconds, `+404251-0740023`.
    fn parse(coordinates: &str) -> Option<Self> {
        let split = coordinates[1..].find(['+', '-'])? + 1;
        let (latitude, longitude) = coordinates.split_at(split);
        Some(Self { latitude: degrees(latitude, 2)?, longitude: degrees(longitude, 3)? })
    }
}

/// Reads a sign, then `digits` digits of whole degrees, then minutes. Seconds do not matter here.
fn degrees(text: &str, digits: usize) -> Option<f64> {
    let whole: f64 = text.get(1..=digits)?.parse().ok()?;
    let minutes: f64 = text.get(digits + 1..digits + 3)?.parse().ok()?;
    let size = whole + minutes / 60.0;
    Some(if text.starts_with('-') { -size } else { size })
}

/// Counts days since a known new moon. Off by a few hours at worst, which nobody can see.
fn moon_phase(moment: Timestamp) -> f64 {
    const KNOWN_NEW_MOON: i64 = 947_182_440; // 6 January 2000, 18:14 UTC
    const DAYS_BETWEEN_NEW_MOONS: f64 = 29.530_588_853;
    let days = (moment.as_second() - KNOWN_NEW_MOON) as f64 / 86_400.0;
    (days / DAYS_BETWEEN_NEW_MOONS).rem_euclid(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky(moment: &str) -> Sky {
        Sky::at(&moment.parse().unwrap(), None)
    }

    #[test]
    fn the_sun_sets_when_it_does_outside() {
        // Sunset in Oslo was at 15:12 on this day, and at 22:44 half a year earlier.
        assert!(sky("2026-12-22T14:50[Europe/Oslo]").sun_altitude > 0.0);
        assert!(sky("2026-12-22T15:20[Europe/Oslo]").sun_altitude < 0.0);
        assert!(sky("2026-06-21T22:20[Europe/Oslo]").sun_altitude > 0.0);
        assert!(sky("2026-06-21T23:00[Europe/Oslo]").sun_altitude < 0.0);
        assert!(sky("2026-12-22T19:30[Australia/Sydney]").sun_altitude > 0.0);
    }

    #[test]
    fn follows_the_moon() {
        // Full moon on 24 December 2026, new moon on 9 December 2026.
        assert!((sky("2026-12-24T02:00[UTC]").moon_phase - 0.5).abs() < 0.03);
        let new = sky("2026-12-09T01:00[UTC]").moon_phase;
        assert!(!(0.03..=0.97).contains(&new));
    }

    #[test]
    fn the_sun_sets_when_the_almanac_says() {
        let words = |moment: &str, latitude, longitude| {
            Sky::outlook(&moment.parse().unwrap(), Some(Place { latitude, longitude })).unwrap()
        };
        let clock = |hour, minute| region().time(jiff::civil::time(hour, minute, 0, 0));
        let oslo = |moment| words(moment, 59.91, 10.75);
        assert!([12, 13].iter().any(|minute| oslo("2026-12-22T12:00[Europe/Oslo]").contains(&clock(15, *minute))));
        assert!([18, 19].iter().any(|minute| oslo("2026-12-22T05:00[Europe/Oslo]").contains(&clock(9, *minute))));
        assert!(oslo("2026-12-22T05:00[Europe/Oslo]").starts_with("The sun rises at "));
        assert!(oslo("2026-12-22T17:00[Europe/Oslo]").starts_with("The sun rises tomorrow at "));
        assert_eq!(words("2026-12-22T12:00[Europe/Oslo]", 69.65, 18.96), "The sun stays below the horizon today.");
        assert_eq!(words("2026-06-22T12:00[Europe/Oslo]", 69.65, 18.96), "The sun does not set today.");
    }

    #[test]
    fn every_known_place_can_be_read() {
        for line in include_str!("places.tab").lines().filter(|line| !line.starts_with('#')) {
            let place = Place::parse(line.split('\t').next().unwrap()).unwrap();
            assert!(place.latitude.abs() < 90.0 && place.longitude.abs() <= 180.0, "{line}");
        }
    }
}
