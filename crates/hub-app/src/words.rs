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

/// Says times the way a clock shows them that may be somewhere else, such as the one at home while somebody travels.
#[derive(Debug, Clone)]
pub struct ClockAt(TimeZone);

impl ClockAt {
    /// Where this person is.
    pub fn here() -> Self {
        Self(TimeZone::system())
    }

    /// Where the time zone with this name is, or here if nobody knows it.
    pub fn zone(name: Option<&str>) -> Self {
        name.and_then(|name| TimeZone::get(name).ok()).map_or_else(Self::here, Self)
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.0
    }

    /// Whether it shows another time than the clocks here.
    pub fn is_other(&self) -> bool {
        let now = Timestamp::now();
        self.0.to_offset(now) != TimeZone::system().to_offset(now)
    }

    fn now(&self) -> ZonedDateTime {
        Timestamp::now().to_zoned_datetime(self.0.clone())
    }

    /// See [`time`].
    pub fn time(&self, moment: Timestamp) -> String {
        region().time(self.0.to_datetime(moment).time())
    }

    /// See [`when`].
    pub fn when(&self, moment: Timestamp) -> String {
        format!("{} at {}", day_name(self.0.to_datetime(moment).date(), self.now().date()), self.time(moment))
    }

    /// See [`ago`].
    pub fn ago(&self, moment: Timestamp) -> String {
        region().ago(moment, &self.now())
    }

    /// See [`since`].
    pub fn since(&self, moment: Timestamp) -> String {
        let at = region().at(moment, &self.now());
        at.strip_prefix("at ").or_else(|| at.strip_prefix("on ")).unwrap_or(&at).to_owned()
    }
}

/// When something happened, the way people say it.
pub fn ago(moment: Timestamp) -> String {
    ClockAt::here().ago(moment)
}

/// The same for something that stays on the screen, where “a minute ago” would soon be wrong.
pub fn at(moment: Timestamp) -> String {
    region().at(moment, &ZonedDateTime::now())
}

/// The same after the word “since”: `14:05`, or `yesterday at 14:05`.
pub fn since(moment: Timestamp) -> String {
    ClockAt::here().since(moment)
}

/// The same at the start of a line, with the day in words: `Today at 14:05`, or `Tuesday 4 March at 14:05`.
pub fn when(moment: Timestamp) -> String {
    ClockAt::here().when(moment)
}

/// The same as short as it can be, for lists.
pub fn short_time(moment: Timestamp, now: &ZonedDateTime) -> String {
    region().shortly(moment, now)
}

/// Such as `14:05`, for something whose day is written elsewhere.
pub fn time(moment: Timestamp) -> String {
    ClockAt::here().time(moment)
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
