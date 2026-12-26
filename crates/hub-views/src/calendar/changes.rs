//! What becomes of an event when somebody makes one, moves it or changes when it is.

use hub_protocol::calendar::*;
use jiff::{
    ToSpan,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use uuid::Uuid;

/// An event with nothing but a time.
pub fn empty(calendar: Uuid, when: When) -> EventDetails {
    let reminders = if matches!(when, When::Times { .. }) { vec![30] } else { vec![] };
    EventDetails {
        calendar,
        title: String::new(),
        when,
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders,
        people: vec![],
        guests: Some(vec![]),
        about: vec![],
        meeting: None,
    }
}

/// When it is after it was moved so that it starts at `start`, as clocks show it here.
pub fn moved_when(moved: &Occurrence, start: DateTime, zone: &TimeZone) -> When {
    match &moved.when {
        When::Days { first, last } => {
            When::Days { first: start.date(), last: start.date().saturating_add(*last - *first) }
        }
        When::Times { start: before, end, time_zone, end_time_zone } => {
            let there = TimeZone::get(time_zone).unwrap_or_else(|_| zone.clone());
            let start = match zone.to_timestamp(start) {
                Ok(moment) => there.to_datetime(moment),
                Err(_) => start,
            };
            When::Times {
                start,
                end: end.saturating_add(start - *before),
                time_zone: time_zone.clone(),
                end_time_zone: end_time_zone.clone(),
            }
        }
    }
}

pub fn place(occurrence: &mut Occurrence, when: &When, zone: &TimeZone) {
    let moment = |clock: DateTime, there: &TimeZone, otherwise| there.to_timestamp(clock).unwrap_or(otherwise);
    let (starts_at, ends_at) = (occurrence.starts_at, occurrence.ends_at);
    (occurrence.starts_at, occurrence.ends_at) = match when {
        When::Days { first, last } => {
            let after = last.saturating_add(1.day());
            let midnight = |day: Date| day.to_datetime(jiff::civil::Time::midnight());
            (moment(midnight(*first), zone, starts_at), moment(midnight(after), zone, ends_at))
        }
        When::Times { start, end, time_zone, end_time_zone } => {
            let named = |name: &str| TimeZone::get(name).unwrap_or_else(|_| zone.clone());
            let there = named(end_time_zone.as_ref().unwrap_or(time_zone));
            (moment(*start, &named(time_zone), starts_at), moment(*end, &there, ends_at))
        }
    };
    occurrence.when = when.clone();
}
