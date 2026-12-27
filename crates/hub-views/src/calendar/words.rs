//! Says when an event is, the way people do.

use hub_protocol::calendar::When;
use hub_words::Region;
pub use hub_words::planned_day as day;
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};

/// What the clocks of `zone` say at that time. Whole days are the same everywhere.
pub fn here(when: &When, zone: &TimeZone) -> When {
    let When::Times { start, end, time_zone, end_time_zone } = when else { return when.clone() };
    let local = |time: jiff::civil::DateTime, there: &str| {
        Some(time.in_tz(there).ok()?.with_time_zone(zone.clone()).datetime())
    };
    let ends_in = end_time_zone.as_ref().unwrap_or(time_zone);
    let start = local(*start, time_zone).unwrap_or(*start);
    let end = local(*end, ends_in).unwrap_or(*end);
    When::Times { start, end, time_zone: zone.iana_name().unwrap_or("UTC").to_owned(), end_time_zone: None }
}

/// Such as `Friday 25 December, 13:00 to 14:00`, as the clocks show it where the person is.
pub fn when(when: &When, now: &ZonedDateTime, region: &Region) -> String {
    match day_and_time(when, now, region) {
        (days, None) => days,
        (day, Some(time)) => format!("{day}, {time}"),
    }
}

/// The same in two parts, such as `Friday 25 December` and `13:00 to 14:00`. Whole days have no time.
pub fn day_and_time(when: &When, now: &ZonedDateTime, region: &Region) -> (String, Option<String>) {
    let (today, time) = (now.date(), |time| region.time(time));
    match &here(when, now.time_zone()) {
        When::Days { first, last } if first == last => (day(*first, today), None),
        When::Days { first, last } => (format!("{} to {}", day(*first, today), day(*last, today)), None),
        When::Times { start, end, .. } => {
            // Everybody knows that something from 22:00 to 02:00 ends on the next day.
            let ends_soon = end.date() == start.date() || start.date().tomorrow().is_ok_and(|next| next == end.date());
            let until = if ends_soon { String::new() } else { format!("{}, ", day(end.date(), today)) };
            (day(start.date(), today), Some(format!("{} to {until}{}", time(start.time()), time(end.time()))))
        }
    }
}

/// Such as `21 to 27 Dec` and `2026`.
pub fn span(first: Date, last: Date) -> (String, String) {
    let year = last.strftime(" %Y").to_string();
    let words = if first.month() == last.month() {
        format!("{} to {}", first.day(), last.strftime("%-d %b"))
    } else {
        format!("{} to {}", first.strftime("%-d %b"), last.strftime("%-d %b"))
    };
    (words, year)
}

/// The week number as calendars print it (ISO 8601).
pub fn week_number(day: Date) -> i8 {
    // The week belongs to the year that its Thursday is in.
    day.iso_week_date().week()
}

#[cfg(test)]
mod tests {
    use jiff::{ToSpan, civil::date};

    use super::*;

    #[test]
    fn whole_days_stay_where_they_are() {
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let days = When::Days { first: date(2027, 1, 4), last: date(2027, 1, 5) };
        assert_eq!(here(&days, &zone), days);
        let start = date(2027, 1, 4).at(20, 0, 0, 0);
        let end = start.saturating_add(1.hour());
        let there = When::Times { start, end, time_zone: "Asia/Tokyo".into(), end_time_zone: None };
        assert_eq!(here(&there, &zone).start(), date(2027, 1, 4).at(12, 0, 0, 0));
        let now = "2027-01-03T10:00[Europe/Oslo]".parse().unwrap();
        assert_eq!(when(&there, &now, &Region::from_locale("nb-NO")), "Tomorrow, 12:00 to 13:00");
        let night = When::Times {
            start: date(2027, 1, 4).at(22, 0, 0, 0),
            end: date(2027, 1, 5).at(2, 0, 0, 0),
            time_zone: "Europe/Oslo".into(),
            end_time_zone: None,
        };
        assert_eq!(when(&night, &now, &Region::from_locale("nb-NO")), "Tomorrow, 22:00 to 02:00");
    }
}
