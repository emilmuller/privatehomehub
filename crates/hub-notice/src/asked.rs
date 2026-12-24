use hub_protocol::Role;
use hub_web::{ApiError, SignedIn};
use jiff::{Timestamp, ToSpan, civil::Date, fmt::strtime, tz::TimeZone};
use serde::Deserialize;
use uuid::Uuid;

/// Who looks, when, and where. It also has the words for days and times, so that all parts of the hub say them the same
/// way.
#[derive(Debug, Clone)]
pub struct Asked {
    /// The account.
    pub user: Uuid,
    pub person: Uuid,
    /// Whether they look after the hub.
    pub is_owner: bool,
    pub now: Timestamp,
    pub zone: TimeZone,
    /// Whether their clocks count to 24.
    pub clock_24: bool,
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

impl Here {
    pub fn asked(&self, me: &SignedIn) -> Result<Asked, ApiError> {
        let zone = hub_dates::time_zone(&self.time_zone).map_err(|error| ApiError::bad_request(error.to_string()))?;
        Ok(Asked {
            user: me.user_id,
            person: me.person_id,
            is_owner: me.role == Role::Owner,
            now: Timestamp::now(),
            zone,
            clock_24: self.clock_24,
        })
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
        let time = self.zone.to_datetime(moment).time();
        let format = match (self.clock_24, time.minute()) {
            (true, _) => "%H:%M",
            (false, 0) => "%-I %P",
            (false, _) => "%-I:%M %P",
        };
        strtime::format(format, time).unwrap_or_default()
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
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), is_owner: false, now, zone, clock_24: true };
        assert_eq!(asked.at("2026-12-24T15:30:00Z".parse().unwrap()), "Today at 16:30");
        assert_eq!(asked.at("2026-12-28T08:00:00Z".parse().unwrap()), "Monday at 09:00");
        assert_eq!(asked.on("2027-01-04".parse().unwrap()), "on 4 January");
        let asked = Asked { clock_24: false, ..asked };
        assert_eq!(asked.at("2026-12-25T08:00:00Z".parse().unwrap()), "Tomorrow at 9 am");
    }
}
