//! One voice for the whole app: short, friendly, and always with what to do next.

use gpui_kit::SharedString;
use hub_client::Error;
use hub_ui::region;
pub use hub_words::{
    and, capital, count, day_name, dollars, due, length, listed, listed_in_short, many, playback_time, sentence,
    shortened, size,
};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

pub fn explain(error: &Error) -> SharedString {
    error.explain().into()
}

/// When something happened, the way people say it.
pub fn ago(moment: Timestamp) -> String {
    region().ago(moment, &ZonedDateTime::now())
}

/// The same for something that stays on the screen, where “a minute ago” would soon be wrong.
pub fn at(moment: Timestamp) -> String {
    region().at(moment, &ZonedDateTime::now())
}

/// The same after the word “since”: `14:05`, or `yesterday at 14:05`.
pub fn since(moment: Timestamp) -> String {
    let at = at(moment);
    at.strip_prefix("at ").or_else(|| at.strip_prefix("on ")).unwrap_or(&at).to_owned()
}

/// The same at the start of a line, with the day in words: `Today at 14:05`, or `Tuesday 4 March at 14:05`.
pub fn when(moment: Timestamp) -> String {
    let (then, now) = (TimeZone::system().to_datetime(moment), ZonedDateTime::now());
    format!("{} at {}", day_name(then.date(), now.date()), region().time(then.time()))
}

/// The same as short as it can be, for lists.
pub fn short_time(moment: Timestamp, now: &ZonedDateTime) -> String {
    region().shortly(moment, now)
}

/// Such as `14:05`, for something whose day is written elsewhere.
pub fn time(moment: Timestamp) -> String {
    region().time(TimeZone::system().to_datetime(moment).time())
}

/// When something will happen. Always a day and a time, because people plan with it.
pub fn until(moment: Timestamp) -> String {
    region().planned(TimeZone::system().to_datetime(moment))
}

/// The same where only the date matters, and it may be another year.
pub fn date(moment: Timestamp) -> String {
    moment.to_zoned_datetime(TimeZone::system()).strftime("%-d %B %Y").to_string()
}

/// The same where the time is not certain.
pub fn day(moment: Timestamp) -> String {
    moment.to_zoned_datetime(TimeZone::system()).strftime("%A %-d %B").to_string()
}
