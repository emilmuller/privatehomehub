//! Moon phases, equinoxes and solstices, after Jean Meeus' "Astronomical Algorithms".

use astro::{
    lunar::{Phase, time_of_phase},
    nutation::nutation,
    sun::geocent_ecl_pos,
    time::{CalType, Date as AstroDate, Month, delta_t},
};
use hub_protocol::calendar::{MoonPhase, SunTurn};
use jiff::{Timestamp, civil::date, tz::TimeZone};

const UNIX_EPOCH_JULIAN: f64 = 2_440_587.5;
const SECONDS_PER_DAY: f64 = 86_400.0;

/// Astronomers count in a time that ignores the slowing of the earth. `delta_t` is the difference to our clocks.
fn timestamp(julian: f64, year: i16, month: u8) -> Option<Timestamp> {
    let seconds = (julian - UNIX_EPOCH_JULIAN) * SECONDS_PER_DAY - delta_t(year.into(), month);
    Timestamp::from_second(seconds.round() as i64).ok()
}

/// All times the moon reaches a phase in a year, plus at least one before and after it, in order.
pub fn moon_phases(year: i16, phase: MoonPhase) -> Vec<Timestamp> {
    let phase = match phase {
        MoonPhase::New => Phase::New,
        MoonPhase::FirstQuarter => Phase::First,
        MoonPhase::Full => Phase::Full,
        MoonPhase::LastQuarter => Phase::Last,
    };
    let mut found: Vec<Timestamp> = Vec::with_capacity(16);
    // Asking for the phase near a date can skip to a neighbour, so ask twice a month and drop repeated answers.
    for month in -2..=14i16 {
        let (y, m) = (year + (month - 1).div_euclid(12), (month - 1).rem_euclid(12) as u8 + 1);
        for day in [1.0, 15.0] {
            let date = AstroDate { year: y, month: astro_month(m), decimal_day: day, cal_type: CalType::Gregorian };
            found.extend(timestamp(time_of_phase(&date, &phase), y, m));
        }
    }
    found.sort_unstable();
    found.dedup_by(|later, earlier| later.as_second() - earlier.as_second() < 24 * 60 * 60);
    found
}

/// When a season begins.
pub fn sun_turn(year: i16, turn: SunTurn) -> Option<Timestamp> {
    let (month, longitude) = match turn {
        SunTurn::MarchEquinox => (3, 0.0_f64),
        SunTurn::JuneSolstice => (6, 90.0),
        SunTurn::SeptemberEquinox => (9, 180.0),
        SunTurn::DecemberSolstice => (12, 270.0),
    };
    let start = TimeZone::UTC.to_timestamp(date(year, month, 21).at(0, 0, 0, 0)).ok()?;
    let mut julian = start.as_second() as f64 / SECONDS_PER_DAY + UNIX_EPOCH_JULIAN;
    for _ in 0..8 {
        let (position, distance) = geocent_ecl_pos(julian);
        // Light needs eight minutes to get here, in which the earth moves on.
        let aberration = (-20.4898 / 3600.0 / distance).to_radians();
        let apparent = position.long + nutation(julian).0 + aberration;
        let missing = longitude.to_radians() - apparent;
        // The sine takes care of angles that are a full turn apart.
        let step = 58.0 * missing.sin();
        julian += step;
        if step.abs() < 1e-6 {
            break;
        }
    }
    timestamp(julian, year, month as u8)
}

fn astro_month(month: u8) -> Month {
    use Month::*;
    [Jan, Feb, Mar, Apr, May, June, July, Aug, Sept, Oct, Nov, Dec][usize::from(month - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minutes between a found moment and the one in the tables of the US Naval Observatory.
    fn off_by(found: Timestamp, table: &str) -> i64 {
        (found.as_second() - table.parse::<Timestamp>().unwrap().as_second()).abs() / 60
    }

    #[test]
    fn moon_phases_match_the_tables() {
        let full = moon_phases(2026, MoonPhase::Full);
        let in_2026 = full.iter().filter(|at| at.to_string().starts_with("2026")).count();
        assert_eq!(in_2026, 13);
        for table in ["2026-01-03T10:03:00Z", "2026-05-31T08:45:00Z", "2026-12-24T01:28:00Z"] {
            assert!(full.iter().any(|at| off_by(*at, table) <= 1), "{table} is not in {full:?}");
        }
        let new = moon_phases(2026, MoonPhase::New);
        for table in ["2026-02-17T12:01:00Z", "2026-08-12T17:37:00Z"] {
            assert!(new.iter().any(|at| off_by(*at, table) <= 1), "{table} is not in {new:?}");
        }
    }

    #[test]
    fn no_phase_is_missing_or_doubled() {
        for year in 1950..2150 {
            for phase in [MoonPhase::New, MoonPhase::FirstQuarter, MoonPhase::Full, MoonPhase::LastQuarter] {
                for pair in moon_phases(year, phase).windows(2) {
                    let days = (pair[1].as_second() - pair[0].as_second()) as f64 / SECONDS_PER_DAY;
                    assert!((29.1..30.0).contains(&days), "{days} days between {pair:?}");
                }
            }
        }
    }

    #[test]
    fn seasons_match_the_tables() {
        for (turn, table) in [
            (SunTurn::MarchEquinox, "2026-03-20T14:46:00Z"),
            (SunTurn::JuneSolstice, "2026-06-21T08:24:00Z"),
            (SunTurn::SeptemberEquinox, "2026-09-23T00:05:00Z"),
            (SunTurn::DecemberSolstice, "2026-12-21T20:50:00Z"),
        ] {
            let found = sun_turn(2026, turn).unwrap();
            assert!(off_by(found, table) <= 1, "{found} instead of {table}");
        }
    }
}
