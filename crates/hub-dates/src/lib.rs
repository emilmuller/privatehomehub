//! Works out when things happen. No I/O, no clock and no database: whoever calls says what day it is and where.
//!
//! - [`expand`] turns an event that repeats into the times it happens.
//! - [`next_due`] says when a task that repeats is due again.
//! - [`rule_days`] finds days that move around, such as full moons, Easter or the first Sunday of Advent.
//! - [`catalogue`] holds the feasts and other special days of many cultures as such rules.
//! - [`holidays`] knows the public holidays of almost every country.
//! - [`sun_on`] knows when the sun comes up and goes down, anywhere, and [`sun_stands`] and [`moon_stands`] where they are.
//! - [`night_lights`] knows when to go outside for the northern lights.
//! - [`rule`] is a repeat as it stands in the fields of a form.
//! - [`who`] reads who does a task, and [`task`] everything else about it.
//! - [`read`] understands events the way people write them, in English and the languages in `languages`.
//! - [`days_in`] finds the days that a longer text speaks of.

pub mod catalogue;
mod days;
mod describe;
mod heaven;
pub mod holidays;
mod language;
mod lights;
mod mentions;
mod place;
pub mod read;
mod repeat;
mod rewrite;
pub mod rule;
mod sky;
mod sun;
pub mod task;
mod tasks;
pub mod who;

pub use days::{RuleDay, check_rule, rule_days};
pub use describe::{describe, weekday_name};
pub use heaven::{Moon, Stand, moon_stands, sun_stands};
pub use lights::{NightLights, is_dark, night_lights};
pub use mentions::days_in;
pub use repeat::{
    Happening, begin_rule, check_repeat, check_when, end_on, expand, happens_at, move_rule, next, rule_for_files,
    stop_before, tidy_rule, without_end,
};
pub use sky::{moon_phases, sun_turn};
pub use sun::{sun_height, sun_on, sun_over};
pub use tasks::{Repeats, days_due, describe_task, first_due, next_due, repeats_in};

use jiff::{
    Timestamp,
    civil::{Date, DateTime, Time},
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

/// A time the way the database writes it in JSON, such as `2027-01-06T14:15:00`. One with an offset is a moment that is the
/// same everywhere, and this says what time it is then in this zone. Nothing for a day, and for any other text.
pub fn written_time(text: &str, zone: &TimeZone) -> Option<DateTime> {
    if text.len() < "2027-01-06T14:15:00".len() || text.as_bytes().get(10) != Some(&b'T') {
        return None;
    }
    let exact = text.parse::<Timestamp>().map(|at| zone.to_datetime(at));
    exact.or_else(|_| text.parse::<DateTime>()).ok()
}

/// The moment a day begins somewhere. Not always midnight: some places change their clocks right then.
pub fn day_start(day: Date, zone: &TimeZone) -> Timestamp {
    zone.to_timestamp(day.to_datetime(Time::midnight())).unwrap_or(Timestamp::MAX)
}
