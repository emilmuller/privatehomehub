//! Works out when things happen. No I/O, no clock and no database: whoever calls says what day it is and where.
//!
//! - [`expand`] turns an event that repeats into the times it happens.
//! - [`rule_days`] finds days that move around, such as full moons, Easter or the first Sunday of Advent.
//! - [`catalogue`] holds the feasts and other special days of many cultures as such rules.
//! - [`holidays`] knows the public holidays of almost every country.
//! - [`sun_on`] knows when the sun comes up and goes down, anywhere, and [`sun_stands`] and [`moon_stands`] where they are.
//! - [`read`] understands events the way people write them, in English and the languages in `languages`.

pub mod catalogue;
mod days;
mod describe;
mod heaven;
pub mod holidays;
mod language;
mod place;
pub mod read;
mod repeat;
mod rewrite;
mod sky;
mod sun;

pub use days::{RuleDay, check_rule, rule_days};
pub use describe::describe;
pub use heaven::{Moon, Stand, moon_stands, sun_stands};
pub use repeat::{
    Happening, check_repeat, check_when, expand, happens_at, move_rule, next, rule_for_files, stop_before, tidy_rule,
};
pub use sky::{moon_phases, sun_turn};
pub use sun::{sun_height, sun_on};

use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::{Offset, TimeZone},
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DateError {
    #[error("the time zone {0} does not exist")]
    TimeZone(String),
    #[error("this repeat is not valid: {0}")]
    Repeat(String),
    #[error("it ends before it starts")]
    EndsBeforeStart,
}

pub type Result<T> = std::result::Result<T, DateError>;

/// Finds a time zone by its name, such as `Europe/Copenhagen`, or by its distance from UTC, such as `+02:00`.
pub fn time_zone(name: &str) -> Result<TimeZone> {
    let found = if name.starts_with(['+', '-']) { fixed_zone(name) } else { TimeZone::get(name).ok() };
    found.ok_or_else(|| DateError::TimeZone(name.chars().take(64).collect()))
}

fn fixed_zone(name: &str) -> Option<TimeZone> {
    let (hours, minutes) = name.get(1..)?.split_once(':')?;
    let seconds = (hours.parse::<u8>().ok()? as i32 * 60 + minutes.parse::<u8>().ok()? as i32) * 60;
    let seconds = if name.starts_with('-') { -seconds } else { seconds };
    Some(TimeZone::fixed(Offset::from_seconds(seconds).ok()?))
}

/// The moment a day begins somewhere. Not always midnight: some places change their clocks right then.
pub fn day_start(day: Date, zone: &TimeZone) -> Timestamp {
    zone.to_timestamp(day.to_datetime(Time::midnight())).unwrap_or(Timestamp::MAX)
}
