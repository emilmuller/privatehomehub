use std::sync::Arc;

use hub_home::Reading;
use hub_web::{ApiError, SignedIn};
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date, fmt::strtime, tz::TimeZone};
use serde::Deserialize;
use uuid::Uuid;

/// Who looks, when, and where. It also has the words for days and times, so that all parts of the hub say them the same
/// way.
#[derive(Debug, Clone)]
pub struct Asked {
    /// The account.
    pub user: Uuid,
    pub person: Uuid,
    pub now: Timestamp,
    pub zone: TimeZone,
    /// Whether their clocks count to 24.
    pub clock_24: bool,
}

impl Asked {
    /// What everybody shares who asks the same a moment later, see [`Reading`]. The answer is a few seconds old at most.
    pub async fn share<T, E>(&self, what: &str, find: impl Future<Output = Result<T, E>>) -> Result<Arc<T>, E>
    where
        T: Send + Sync + 'static,
    {
        let Self { user, person, now, zone, clock_24 } = self;
        let zone = zone.iana_name().map_or_else(|| format!("{zone:?}"), str::to_owned);
        let minute = now.as_second() / 60;
        Reading::of(format!("{what} {zone} {clock_24} {minute}"), [*user, *person], find).await
    }
}

/// What an app sends along in the query, because only it knows.
#[derive(Debug, Clone, Deserialize)]
pub struct Here {
    /// Such as `Europe/Copenhagen`.
    pub time_zone: String,
    #[serde(default = "yes")]
    pub clock_24: bool,
}

fn yes() -> bool {
    true
}

/// What goes on past midnight still belongs to the evening before, for this long.
pub const NIGHT: SignedDuration = SignedDuration::from_hours(6);

impl Here {
    pub fn asked(&self, me: &SignedIn) -> Result<Asked, ApiError> {
        let zone = hub_dates::time_zone(&self.time_zone).map_err(|error| ApiError::bad_request(error.to_string()))?;
        Ok(Asked { user: me.user_id, person: me.person_id, now: Timestamp::now(), zone, clock_24: self.clock_24 })
    }
}

impl Asked {
    pub fn today(&self) -> Date {
        self.day_of(self.now)
    }

    pub fn day_of(&self, moment: Timestamp) -> Date {
        self.zone.to_datetime(moment).date()
    }

    /// Such as `16:30`, or `4:30 pm`.
    pub fn clock(&self, moment: Timestamp) -> String {
        hub_words::clock(self.zone.to_datetime(moment).time(), self.clock_24)
    }

    /// Such as `today`, `tomorrow`, `on Wednesday` or `on 4 January`.
    pub fn on(&self, day: Date) -> String {
        match (day - self.today()).get_days() {
            0 => "today".into(),
            1 => "tomorrow".into(),
            2..=6 => strtime::format("on %A", day).unwrap_or_default(),
            _ => strtime::format("on %-d %B", day).unwrap_or_default(),
        }
    }

    /// Such as `Wednesday at 16:30`, or `Today at 16:30`. For the start of a sentence.
    pub fn at(&self, moment: Timestamp) -> String {
        let day = self.on(self.day_of(moment));
        let day = day.strip_prefix("on ").unwrap_or(&day);
        let mut letters = day.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        format!("{} at {}", first.chain(letters).collect::<String>(), self.clock(moment))
    }

    /// When something ends that is on during this day, for after `until`: `17:45`, or `Friday at 16:00` if it goes on
    /// longer than the night after.
    pub fn end(&self, moment: Timestamp, day: Date) -> String {
        let midnight = hub_dates::day_start(day.saturating_add(1.day()), &self.zone);
        if moment <= midnight.saturating_add(NIGHT).unwrap_or(moment) {
            return self.clock(moment);
        }
        let day = self.on(self.day_of(moment));
        format!("{} at {}", day.strip_prefix("on ").unwrap_or(&day), self.clock(moment))
    }

    /// The moment so many hours from now.
    pub fn hours_ahead(&self, hours: i64) -> Timestamp {
        self.now.saturating_add(hours.hours()).unwrap_or(Timestamp::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_times_are_said_the_way_people_do() {
        let zone = TimeZone::get("Europe/Copenhagen").unwrap();
        let now = "2026-12-24T09:00:00Z".parse().unwrap();
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone, clock_24: true };
        assert_eq!(asked.at("2026-12-24T15:30:00Z".parse().unwrap()), "Today at 16:30");
        assert_eq!(asked.at("2026-12-28T08:00:00Z".parse().unwrap()), "Monday at 09:00");
        assert_eq!(asked.on("2027-01-04".parse().unwrap()), "on 4 January");
        let ends = |moment: &str| asked.end(moment.parse().unwrap(), asked.today());
        assert_eq!(ends("2026-12-24T16:45:00Z"), "17:45");
        assert_eq!(ends("2026-12-25T01:00:00Z"), "02:00", "a party goes on past midnight");
        assert_eq!(ends("2026-12-25T15:00:00Z"), "tomorrow at 16:00");
        assert_eq!(ends("2026-12-28T15:00:00Z"), "Monday at 16:00");
        let asked = Asked { clock_24: false, ..asked };
        assert_eq!(asked.at("2026-12-25T08:00:00Z".parse().unwrap()), "Tomorrow at 9 am");
    }
}
