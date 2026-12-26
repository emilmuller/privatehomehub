//! When the sun comes up and goes down, after the formulas of the US weather service NOAA.

use hub_protocol::weather::SunDay;
use jiff::{Timestamp, civil::Date, tz::TimeZone};

const DAY: f64 = 86_400.0;
/// Seconds since 1970 at the start of the year 2000 as astronomers count it.
const J2000: f64 = 946_728_000.0;
/// The upper edge of the sun shows, and the air bends its light, before its centre is level with the horizon.
const EDGE: f64 = -0.833;

/// What the sun does on a day, as clocks in `zone` have it, at a place in degrees north and east.
pub fn sun_on(day: Date, zone: &TimeZone, latitude: f64, longitude: f64) -> SunDay {
    let noon = zone.to_timestamp(day.at(12, 0, 0, 0)).unwrap_or(Timestamp::UNIX_EPOCH).as_second() as f64;
    // When it stands highest. Clocks can be hours away from it.
    let mut highest = noon;
    for _ in 0..2 {
        let (_, ahead) = sun(highest);
        let solar = (highest / DAY + longitude / 360.0 + ahead / DAY).rem_euclid(1.0);
        highest -= (solar - 0.5) * DAY;
    }
    let half = |moment: f64| half_day(latitude, sun(moment).0);
    let middle = match half(highest) {
        Ok(half) => half,
        Err(always) => return always,
    };
    // The sun moves on between noon and evening, which counts for minutes near the poles.
    let edge = |direction: f64| {
        let mut found = highest + direction * middle;
        for _ in 0..4 {
            let Ok(half) = half(found) else { break };
            let ahead = sun(found).1 - sun(highest).1;
            found = highest + direction * half - ahead;
        }
        Timestamp::from_second(found.round() as i64).unwrap_or(Timestamp::UNIX_EPOCH)
    };
    SunDay::Rises { rise: edge(-1.0), set: edge(1.0) }
}

/// How many degrees the middle of the sun stands over the horizon, or under it when that is negative.
pub fn sun_height(moment: Timestamp, latitude: f64, longitude: f64) -> f64 {
    let moment = moment.as_second() as f64;
    let (declination, ahead) = sun(moment);
    let turn = ((moment + ahead) / DAY + longitude / 360.0 - 0.5) * std::f64::consts::TAU;
    let latitude = latitude.to_radians();
    (latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * turn.cos()).asin().to_degrees()
}

/// Where on earth it stands right overhead, in degrees north and east.
pub fn sun_over(moment: Timestamp) -> (f64, f64) {
    let moment = moment.as_second() as f64;
    let (declination, ahead) = sun(moment);
    let solar = ((moment + ahead) / DAY).rem_euclid(1.0);
    (declination.to_degrees(), (180.0 - solar * 360.0 + 180.0).rem_euclid(360.0) - 180.0)
}

/// Seconds from noon to sunset.
fn half_day(latitude: f64, declination: f64) -> Result<f64, SunDay> {
    let latitude = latitude.clamp(-89.9, 89.9).to_radians();
    let turn = (EDGE.to_radians().sin() - latitude.sin() * declination.sin()) / (latitude.cos() * declination.cos());
    if turn <= -1.0 {
        Err(SunDay::StaysUp)
    } else if turn >= 1.0 {
        Err(SunDay::StaysDown)
    } else {
        Ok(turn.acos().to_degrees() / 360.0 * DAY)
    }
}

/// How far north the sun stands, in radians, and how many seconds it runs ahead of a clock.
pub(crate) fn sun(moment: f64) -> (f64, f64) {
    let t = (moment - J2000) / DAY / 36_525.0;
    let mean_longitude = (280.466_46 + t * (36_000.769_83 + t * 0.000_303_2)).rem_euclid(360.0).to_radians();
    let anomaly = (357.529_11 + t * (35_999.050_29 - 0.000_153_7 * t)).to_radians();
    let eccentricity = 0.016_708_634 - t * (0.000_042_037 + 0.000_000_126_7 * t);
    let center = anomaly.sin() * (1.914_602 - t * (0.004_817 + 0.000_014 * t))
        + (2.0 * anomaly).sin() * (0.019_993 - 0.000_101 * t)
        + (3.0 * anomaly).sin() * 0.000_289;
    let node = (125.04 - 1_934.136 * t).to_radians();
    let longitude = mean_longitude + (center - 0.005_69 - 0.004_78 * node.sin()).to_radians();
    let tilt = (23.439_291 - 0.013_004_2 * t + 0.002_56 * node.cos()).to_radians();
    let declination = (tilt.sin() * longitude.sin()).asin();
    let y = (tilt / 2.0).tan().powi(2);
    let ahead = y * (2.0 * mean_longitude).sin() - 2.0 * eccentricity * anomaly.sin()
        + 4.0 * eccentricity * y * anomaly.sin() * (2.0 * mean_longitude).cos()
        - 0.5 * y * y * (4.0 * mean_longitude).sin()
        - 1.25 * eccentricity * eccentricity * (2.0 * anomaly).sin();
    (declination, ahead.to_degrees() * 240.0)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn sun_in(zone: &str, day: Date, latitude: f64, longitude: f64) -> SunDay {
        sun_on(day, &TimeZone::get(zone).unwrap(), latitude, longitude)
    }

    fn clocks(zone: &str, day: Date, latitude: f64, longitude: f64) -> (String, String) {
        let SunDay::Rises { rise, set } = sun_in(zone, day, latitude, longitude) else { panic!("no sunrise") };
        let show = |at: Timestamp| at.in_tz(zone).unwrap().strftime("%d %H:%M").to_string();
        (show(rise), show(set))
    }

    #[test]
    fn the_sun_is_on_time_around_the_world() {
        // Published for Paris on that day: 08:41 to 16:56.
        assert_eq!(clocks("Europe/Paris", date(2026, 12, 22), 48.8566, 2.3522), ("22 08:41".into(), "22 16:56".into()));
        // The same day belongs to summer in the south, and the clocks are on the other side of the date line.
        let (rise, set) = clocks("Pacific/Auckland", date(2026, 12, 22), -36.85, 174.76);
        assert!(rise.starts_with("22 05:5") || rise.starts_with("22 06:0"), "{rise}");
        assert!(set.starts_with("22 20:3") || set.starts_with("22 20:4"), "{set}");
        // At the equator every day has about twelve hours.
        let SunDay::Rises { rise, set } = sun_in("Africa/Nairobi", date(2026, 6, 21), 0.0, 36.8) else { panic!() };
        assert!((set.as_second() - rise.as_second() - 12 * 3600 - 7 * 60).abs() < 120);
    }

    #[test]
    fn it_is_level_with_the_horizon_when_it_rises_and_sets() {
        for (latitude, longitude) in [(59.91, 10.75), (-36.85, 174.76), (0.0, -78.5)] {
            let SunDay::Rises { rise, set } = sun_in("UTC", date(2026, 12, 23), latitude, longitude) else { panic!() };
            assert!((sun_height(rise, latitude, longitude) - EDGE).abs() < 0.05);
            assert!((sun_height(set, latitude, longitude) - EDGE).abs() < 0.05);
            assert!(sun_height(rise + jiff::SignedDuration::from_hours(1), latitude, longitude) > 1.0);
        }
    }

    #[test]
    fn the_sun_can_stay_up_or_down_for_weeks() {
        let tromso = |month, day| sun_in("Europe/Oslo", date(2026, month, day), 69.65, 18.96);
        assert_eq!(tromso(12, 23), SunDay::StaysDown);
        assert_eq!(tromso(6, 21), SunDay::StaysUp);
        assert_eq!(sun_in("Antarctica/McMurdo", date(2026, 12, 21), -77.85, 166.67), SunDay::StaysUp);
        // Shortly before the midnight sun it sets after midnight, and still belongs to the day before.
        let SunDay::Rises { rise, set } = tromso(5, 16) else { panic!("it still sets") };
        assert!(set > rise && set.in_tz("Europe/Oslo").unwrap().date() == date(2026, 5, 17));
        // No day in the year jumps from one to the other without the days in between getting longer.
        let mut last: Option<i64> = None;
        for ahead in 0..365 {
            let day = date(2026, 1, 1).checked_add(jiff::Span::new().days(ahead)).unwrap();
            let long = match sun_in("Europe/Oslo", day, 69.65, 18.96) {
                SunDay::Rises { rise, set } => set.as_second() - rise.as_second(),
                SunDay::StaysUp => 86_400,
                SunDay::StaysDown => 0,
            };
            assert!((0..=86_400).contains(&long), "{day}: {long}");
            assert!(last.is_none_or(|last| (last - long).abs() < 2 * 3600 + 1800), "{day}: {last:?} to {long}");
            last = Some(long);
        }
    }
}
