//! Says when something is, the way people do.

use hub_protocol::calendar::When;
use hub_ui::region;
use jiff::{ToSpan, civil::Date};

/// Such as `Friday 25 December, 13:00 to 14:00`.
pub fn when(when: &When, today: Date) -> String {
    let time = |time| region().time(time);
    match when {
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

pub fn next_days(days: &[When]) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut year = None;
    for when in days.iter().take(4) {
        let day = when.start().date();
        let with_year = year.is_some_and(|year| year != day.year());
        words.push(day.strftime(if with_year { "%a %-d %b %Y" } else { "%a %-d %b" }).to_string());
        year = Some(day.year());
    }
    words.join("   ·   ")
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
