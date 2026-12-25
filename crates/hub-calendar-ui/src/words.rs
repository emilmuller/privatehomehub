//! Says when something is, the way people do.

use hub_protocol::calendar::When;
use hub_ui::region;
use jiff::{ToSpan, civil::Date, tz::TimeZone};

/// What the clocks say here at that time. Whole days are the same everywhere.
pub fn here(when: &When) -> When {
    let When::Times { start, end, time_zone, end_time_zone } = when else { return when.clone() };
    let local = |time: jiff::civil::DateTime, zone: &str| {
        let there = time.in_tz(zone).ok()?;
        Some(there.with_time_zone(TimeZone::system()).datetime())
    };
    let ends_in = end_time_zone.as_ref().unwrap_or(time_zone);
    let start = local(*start, time_zone).unwrap_or(*start);
    let end = local(*end, ends_in).unwrap_or(*end);
    When::Times { start, end, time_zone: hub_client::time_zone(), end_time_zone: None }
}

/// Such as `Friday 25 December, 13:00 to 14:00`, as the clocks show it here.
pub fn when(when: &When, today: Date) -> String {
    let time = |time| region().time(time);
    match &here(when) {
        When::Days { first, last } if first == last => day(*first, today),
        When::Days { first, last } => format!("{} to {}", day(*first, today), day(*last, today)),
        When::Times { start, end, .. } if start.date() == end.date() => {
            format!("{}, {} to {}", day(start.date(), today), time(start.time()), time(end.time()))
        }
        When::Times { start, end, .. } => {
            let next = start.date().tomorrow().is_ok_and(|next| next == end.date());
            let until = if next { String::new() } else { format!("{}, ", day(end.date(), today)) };
            format!("{}, {} to {until}{}", day(start.date(), today), time(start.time()), time(end.time()))
        }
    }
}

/// Such as `Today`, `Friday 25 December` or `Friday 25 December 2028`.
pub fn day(day: Date, today: Date) -> String {
    match (day - today).get_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ if day.year() == today.year() || (day - today).get_days().abs() < 120 => {
            day.strftime("%A %-d %B").to_string()
        }
        _ => day.strftime("%A %-d %B %Y").to_string(),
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

pub fn days_after(day: Date, days: i32) -> Date {
    day.saturating_add(days.days())
}
/// With a capital letter at the beginning.
pub fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn whole_days_stay_where_they_are() {
        let days = When::Days { first: date(2027, 1, 4), last: date(2027, 1, 5) };
        assert_eq!(here(&days), days);
        let start = date(2027, 1, 4).at(12, 0, 0, 0);
        let here_too = |zone: &str| When::Times {
            start,
            end: start.saturating_add(1.hour()),
            time_zone: zone.into(),
            end_time_zone: None,
        };
        let shown = here(&here_too("Asia/Tokyo"));
        assert_eq!(shown.end().duration_since(shown.start()).as_hours(), 1);
    }
}
