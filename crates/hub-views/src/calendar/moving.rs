//! Taking an event to another day or time, and drawing one between the hours. An app says where the finger or the pointer
//! is, in minutes since midnight, and gets what that means.

use hub_protocol::calendar::{Occurrence, When};
use jiff::{
    ToSpan, Unit,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};

/// Everything snaps to a quarter of an hour.
pub const STEP: i64 = 15;
/// The least a new event takes, which is also what one place to click is.
const SLOT: i64 = 30;
/// The minutes of a day.
pub const DAY: i64 = 24 * 60;

/// The moment so many `minutes` after midnight.
pub fn minute(day: Date, minutes: i64) -> DateTime {
    day.to_datetime(Time::midnight()).saturating_add(minutes.minutes())
}

pub fn lasts_days(occurrence: &Occurrence) -> bool {
    matches!(occurrence.when, When::Days { .. })
}

/// When an event starts if the spot where it was grabbed goes to this day. The time stays. `grab` is how many minutes
/// after its start that spot is.
pub fn start_on(occurrence: &Occurrence, grab: i64, day: Date, zone: &TimeZone) -> DateTime {
    let start = zone.to_datetime(occurrence.starts_at);
    let grabbed = start.saturating_add(grab.minutes()).date();
    start.saturating_add(day - grabbed)
}

/// When it starts if that spot goes to this moment. It moves in steps, so that an event at twenty past stays at twenty
/// past.
pub fn start_at(occurrence: &Occurrence, grab: i64, to: DateTime, zone: &TimeZone) -> DateTime {
    if lasts_days(occurrence) {
        return start_on(occurrence, grab, to.date(), zone);
    }
    let start = zone.to_datetime(occurrence.starts_at);
    let grabbed = start.saturating_add(grab.minutes());
    let by = (to - grabbed).total((Unit::Minute, jiff::SpanRelativeTo::days_are_24_hours())).unwrap_or_default();
    start.saturating_add(((by / STEP as f64).round() as i64 * STEP).minutes())
}

/// How many minutes after its start something is grabbed that is drawn over whole days, in the `column` after
/// `drawn_from`.
pub fn grab_in_days(first: Date, drawn_from: Date, column: i64) -> i64 {
    let days = (drawn_from - first).get_days().max(0);
    (i64::from(days) + column) * DAY
}

/// Pulling over the hours: from an empty place it draws a new event, and from the end of an event it makes that longer or
/// shorter.
#[derive(Clone)]
pub struct Pull {
    /// The day of the column it began in.
    pub day: Date,
    what: What,
    /// Minutes since midnight where the pointer is. None until it moves.
    at: Option<i64>,
}

#[derive(Clone)]
enum What {
    /// The minute it began at.
    New(i64),
    End(Box<Occurrence>),
}

impl Pull {
    pub fn new_event(start: DateTime) -> Self {
        let from = i64::from(start.hour()) * 60 + i64::from(start.minute());
        Self { day: start.date(), what: What::New(from), at: None }
    }

    pub fn end_of(occurrence: &Occurrence, day: Date) -> Self {
        Self { day, what: What::End(Box::new(occurrence.clone())), at: None }
    }

    /// Goes to a minute of the day. Says whether that changes anything.
    pub fn go_to(&mut self, minutes: f32) -> bool {
        let at = Some(((minutes / STEP as f32).round() as i64 * STEP).clamp(0, DAY));
        std::mem::replace(&mut self.at, at) != at
    }

    /// From when to when the new event is, as far as it is drawn. A single place is nothing yet, because that is just a
    /// click.
    pub fn drawn(&self) -> Option<(DateTime, DateTime)> {
        let (What::New(from), Some(at)) = (&self.what, self.at) else { return None };
        let (from, to) = if at < *from { (at, from + SLOT) } else { (*from, at) };
        (to - from > SLOT).then(|| (minute(self.day, from), minute(self.day, to)))
    }

    /// The event as it was, and with its new end.
    pub fn stretched(&self, zone: &TimeZone) -> Option<(&Occurrence, Occurrence)> {
        let (What::End(before), Some(at)) = (&self.what, self.at) else { return None };
        let When::Times { start, end_time_zone, time_zone, .. } = &before.when else { return None };
        let earliest = before.starts_at.checked_add(STEP.minutes()).ok()?;
        let ends_at = zone.to_timestamp(minute(self.day, at)).ok()?.max(earliest);
        let there = TimeZone::get(end_time_zone.as_ref().unwrap_or(time_zone)).unwrap_or_else(|_| zone.clone());
        let when = When::Times {
            start: *start,
            end: there.to_datetime(ends_at),
            time_zone: time_zone.clone(),
            end_time_zone: end_time_zone.clone(),
        };
        Some((before, Occurrence { ends_at, when, ..(**before).clone() }))
    }

    /// Whether this event is the one that is getting longer or shorter.
    pub fn stretches(&self, occurrence: &Occurrence) -> bool {
        let What::End(before) = &self.what else { return false };
        self.at.is_some() && occurrence.event == before.event && occurrence.original == before.original
    }

    /// Shows an event the way it is being pulled.
    pub fn show(&self, visible: &mut [Occurrence], zone: &TimeZone) {
        let Some((before, after)) = self.stretched(zone) else { return };
        if let Some(found) = visible.iter_mut().find(|o| o.event == before.event && o.original == before.original) {
            *found = after;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::ahead::tests::event;

    #[test]
    fn stays_where_it_was_grabbed() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        // From 10:20 to 11:20, grabbed in the middle.
        let dentist = event("2026-12-22T09:20:00Z", "2026-12-22T10:20:00Z");
        let to = |to: &str| start_at(&dentist, 30, to.parse().unwrap(), &zone).to_string();
        assert_eq!(to("2026-12-22T10:50"), "2026-12-22T10:20:00");
        assert_eq!(to("2026-12-22T08:52"), "2026-12-22T08:20:00");
        assert_eq!(to("2026-12-24T11:05"), "2026-12-24T10:35:00");
        assert_eq!(start_on(&dentist, 30, "2026-12-25".parse().unwrap(), &zone).to_string(), "2026-12-25T10:20:00");
    }

    #[test]
    fn a_holiday_is_grabbed_on_one_of_its_days() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let mut holiday = event("2026-12-20T23:00:00Z", "2026-12-25T23:00:00Z");
        let day = |day: &str| -> Date { day.parse().unwrap() };
        holiday.when = When::Days { first: day("2026-12-21"), last: day("2026-12-25") };
        // Drawn from Tuesday on, and grabbed in the second column of that.
        let grab = grab_in_days(day("2026-12-21"), day("2026-12-22"), 1);
        assert_eq!(start_on(&holiday, grab, day("2026-12-24"), &zone).date(), day("2026-12-22"));
        assert_eq!(start_at(&holiday, grab, "2026-12-23T15:00".parse().unwrap(), &zone).date(), day("2026-12-21"));
    }

    #[test]
    fn a_new_event_goes_both_ways() {
        let start: DateTime = "2026-12-22T10:00".parse().unwrap();
        let pulled = |at| {
            let drawn = Pull { at, ..Pull::new_event(start) }.drawn();
            drawn.map(|(from, to)| format!("{} {}", from.time(), to.time()))
        };
        assert_eq!(pulled(None), None);
        assert_eq!(pulled(Some(10 * 60 + 15)), None, "that is a click");
        assert_eq!(pulled(Some(11 * 60 + 45)).as_deref(), Some("10:00:00 11:45:00"));
        assert_eq!(pulled(Some(9 * 60)).as_deref(), Some("09:00:00 10:30:00"));
    }

    #[test]
    fn an_end_stays_after_the_start() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        let dentist = event("2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z");
        let day = "2026-12-22".parse().unwrap();
        let end = |at: f32| {
            let mut pull = Pull::end_of(&dentist, day);
            assert!(pull.go_to(at));
            let (_, after) = pull.stretched(&zone).unwrap();
            assert_eq!(after.starts_at, dentist.starts_at);
            zone.to_datetime(after.ends_at).to_string()
        };
        assert_eq!(end(12. * 60. + 4.), "2026-12-22T12:00:00");
        assert_eq!(end(24. * 60.), "2026-12-23T00:00:00");
        assert_eq!(end(60.), "2026-12-22T10:35:00");
    }
}
