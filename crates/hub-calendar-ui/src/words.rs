//! Says when something is, on the clock of this computer.

use hub_client::protocol::calendar::When;
use hub_ui::region;
use hub_views::calendar;
pub use hub_views::calendar::{day, week_number};
use jiff::{ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};

/// What the clocks say here at that time. Whole days are the same everywhere.
pub fn here(when: &When) -> When {
    calendar::here(when, &TimeZone::system())
}

/// Such as `Friday 25 December, 13:00 to 14:00`, as the clocks show it here.
pub fn when(when: &When) -> String {
    calendar::when(when, &ZonedDateTime::now(), region())
}

/// The same in two parts, such as `Friday 25 December` and `13:00 to 14:00`.
pub fn day_and_time(when: &When) -> (String, Option<String>) {
    calendar::day_and_time(when, &ZonedDateTime::now(), region())
}

/// What the clocks show where it is, if that is another time. Such as `Ends at 13:35 Lisbon time`.
pub fn there(when: &When) -> Option<String> {
    calendar::zones::there(when, &ZonedDateTime::now(), region())
}

pub fn days_after(day: Date, days: i32) -> Date {
    day.saturating_add(days.days())
}
