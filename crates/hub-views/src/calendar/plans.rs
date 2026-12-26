//! What a day is made of, and whose time it takes.

use hub_protocol::{Audience, calendar::*};
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use uuid::Uuid;

use super::ahead::covered_title;

/// Something on a day, and whose time it takes.
pub struct Plan {
    pub occurrence: Occurrence,
    /// What to call it, and where it is.
    pub title: String,
    pub place: String,
    /// Its own colour, or else the one of its calendar.
    pub color: String,
    pub icon: Option<String>,
    /// Nobody, if it does not say. Then it is for everybody.
    pub whose: Vec<Uuid>,
    /// Something about the day itself, such as a holiday or a birthday, that takes nobody's time.
    pub is_mark: bool,
    /// Whether not everybody at home can see it.
    pub is_private: bool,
}

impl Plan {
    /// The same where anybody in the room can read along: when a private one is, but not what.
    pub fn covered(self) -> Self {
        if !self.is_private {
            return self;
        }
        let title = covered_title(&self.occurrence).into();
        Self { title, place: String::new(), icon: Some("🔒".into()), ..self }
    }
}

/// What of all this is on during a day, and whose time it takes.
pub fn plans_on(day: Date, zone: &TimeZone, occurrences: &[Occurrence], calendars: &[Calendar], me: Uuid) -> Vec<Plan> {
    let (from, to) = (hub_dates::day_start(day, zone), hub_dates::day_start(day.saturating_add(1.day()), zone));
    let plan = |it: &Occurrence| {
        let calendar = calendars.iter().find(|calendar| calendar.id == it.calendar);
        let is_mark = match calendar.map(|calendar| &calendar.details.content) {
            // The weather and the photos of a day have places of their own.
            Some(CalendarContent::Provided { .. }) if !it.look.is_happening() => return None,
            Some(CalendarContent::Events) => false,
            Some(
                CalendarContent::Holidays { .. } | CalendarContent::SpecialDays { .. } | CalendarContent::Live { .. },
            ) => true,
            _ => !it.look.is_happening(),
        };
        let color = it.color.clone().or_else(|| Some(calendar?.details.color.clone())).unwrap_or_default();
        let icon = it.icon.clone().or_else(|| calendar?.details.icon.clone());
        Some(Plan {
            title: it.title.clone(),
            place: it.location.clone(),
            whose: it.whose(calendar, me),
            occurrence: it.clone(),
            color,
            icon,
            is_mark,
            is_private: calendar.is_some_and(|calendar| calendar.audience != Audience::Home),
        })
    };
    // Something without a length is on, too.
    let is_on = |it: &&Occurrence| it.starts_at < to && (it.ends_at > from || it.starts_at >= from);
    let is_on = |it: &&Occurrence| it.status != EventStatus::Cancelled && is_on(it);
    occurrences.iter().filter(is_on).filter_map(plan).collect()
}

/// Whether both are the same task, on the same day.
pub fn is_same(one: &Occurrence, other: &Occurrence) -> bool {
    (one.calendar, one.event, one.starts_at) == (other.calendar, other.event, other.starts_at)
        && one.title == other.title
}

/// Somebody writes `85`, and it is understood as a year to come.
pub fn born(day: Date, today: Date) -> Option<Date> {
    let day = if day.year() > today.year() + 1 { day.checked_sub(100.years()).ok()? } else { day };
    (day <= today).then_some(day)
}
