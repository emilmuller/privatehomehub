//! Works out how the sky looks at a given moment: how high the sun stands, the phase of the moon and whether
//! there may be snow. Nobody is asked for a location. The time zone names a city, and that is close enough.

use std::f64::consts::{PI, TAU};

use jiff::{Timestamp, ZonedDateTime};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    /// Degrees above the horizon, negative after sunset.
    pub sun_altitude: f64,
    /// 0 when the sun rises (or the night begins) and 1 when it sets (or the night ends).
    pub progress: f64,
    /// 0 is new moon, 0.5 is full moon.
    pub moon_phase: f64,
    pub snow: bool,
}

impl Sky {
    pub fn now() -> Self {
        Self::at(&ZonedDateTime::now())
    }

    pub fn at(moment: &ZonedDateTime) -> Self {
        let place = Place::of(moment);
        let year = TAU * (f64::from(moment.day_of_year()) - 1.0) / 365.25;
        let declination = (-23.44_f64).to_radians() * (year + TAU * 11.0 / 365.25).cos();
        // Minutes the sun runs ahead of a clock, because the orbit of the earth is not a circle.
        let ahead = 229.18
            * (0.000_075 + 0.001_868 * year.cos()
                - 0.032_077 * year.sin()
                - 0.014_615 * (2.0 * year).cos()
                - 0.040_849 * (2.0 * year).sin());

        let utc = (moment.timestamp().as_second().rem_euclid(86_400)) as f64 / 3600.0;
        let solar = (utc + place.longitude / 15.0 + ahead / 60.0).rem_euclid(24.0);
        let hour_angle = (solar - 12.0) / 24.0 * TAU;

        let latitude = place.latitude.to_radians();
        let altitude =
            (latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * hour_angle.cos()).asin();
        // Half the length of the day in hours. Never quite 0 or 12, so the maths holds near the poles.
        let half_day = (-(latitude.tan() * declination.tan())).clamp(-0.99, 0.99).acos() / TAU * 24.0;
        let progress = if altitude > 0.0 {
            (solar - 12.0 + half_day) / (2.0 * half_day)
        } else {
            (solar - 12.0 - half_day).rem_euclid(24.0) / (24.0 - 2.0 * half_day)
        };

        Self {
            sun_altitude: altitude.to_degrees(),
            progress: progress.clamp(0.0, 1.0),
            moon_phase: moon_phase(moment.timestamp()),
            snow: place.may_have_snow(moment.month()),
        }
    }

    /// 0 in full daylight, 1 in the dark of night.
    pub fn darkness(&self) -> f64 {
        1.0 - smooth((self.sun_altitude + 10.0) / 16.0)
    }

    /// 1 while the sun is close to the horizon.
    pub fn glow(&self) -> f64 {
        (1.0 - ((self.sun_altitude + 1.0) / 9.0).abs()).clamp(0.0, 1.0)
    }
}

struct Place {
    latitude: f64,
    longitude: f64,
}

impl Place {
    fn of(moment: &ZonedDateTime) -> Self {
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

    fn may_have_snow(&self, month: i8) -> bool {
        match self.latitude {
            45.0.. => matches!(month, 12 | 1 | 2) || (self.latitude >= 59.0 && matches!(month, 11 | 3)),
            ..-45.0 => matches!(month, 6..=8),
            _ => false,
        }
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

/// The outline of the lit part of a moon with radius `r`, centred on 0,0.
pub(super) fn moon_path(phase: f64, r: f64) -> String {
    let waxing = phase < 0.5;
    let bulge = (phase * TAU).cos() * r;
    let outer = if waxing { 1 } else { 0 };
    let inner = if (bulge > 0.0) == waxing { 0 } else { 1 };
    format!(
        "M0 {top:.2} A{r:.2} {r:.2} 0 0 {outer} 0 {r:.2} A{rx:.2} {r:.2} 0 0 {inner} 0 {top:.2}Z",
        top = -r,
        rx = bulge.abs()
    )
}

/// Where something that rises and sets stands: 0 at the horizon, 1 at its highest.
pub(super) fn arc(progress: f64) -> f64 {
    (progress * PI).sin()
}

pub(super) fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky(moment: &str) -> Sky {
        Sky::at(&moment.parse().unwrap())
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
    fn snow_falls_where_winters_are_cold() {
        assert!(sky("2026-12-22T12:00[Europe/Oslo]").snow);
        assert!(!sky("2026-06-22T12:00[Europe/Oslo]").snow);
        assert!(!sky("2026-12-22T12:00[Australia/Sydney]").snow);
        assert!(!sky("2026-01-10T12:00[Asia/Singapore]").snow);
    }

    #[test]
    fn follows_the_moon() {
        // Full moon on 24 December 2026, new moon on 9 December 2026.
        assert!((sky("2026-12-24T02:00[UTC]").moon_phase - 0.5).abs() < 0.03);
        let new = sky("2026-12-09T01:00[UTC]").moon_phase;
        assert!(!(0.03..=0.97).contains(&new));
    }

    #[test]
    fn a_night_runs_from_dusk_to_dawn() {
        assert!(sky("2026-12-22T17:00[Europe/Oslo]").progress < 0.2);
        assert!(sky("2026-12-23T07:30[Europe/Oslo]").progress > 0.8);
        assert!((sky("2026-12-22T00:15[Europe/Oslo]").progress - 0.5).abs() < 0.02);
    }

    #[test]
    fn every_known_place_can_be_read() {
        for line in include_str!("places.tab").lines().filter(|line| !line.starts_with('#')) {
            let place = Place::parse(line.split('\t').next().unwrap()).unwrap();
            assert!(place.latitude.abs() < 90.0 && place.longitude.abs() <= 180.0, "{line}");
        }
    }
}
