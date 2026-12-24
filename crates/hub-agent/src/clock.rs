//! Times the way people and models write them, and when something is due next.

use croner::parser::CronParser;
use hub_protocol::ai::When;
use jiff::{
    SignedDuration, Timestamp,
    civil::{DateTime, Time},
    tz::TimeZone,
};

pub fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or(TimeZone::UTC)
}

/// Whether clocks in both time zones agree all through this year.
pub fn shows_the_same(one: &str, other: &str) -> bool {
    let (Ok(one), Ok(other)) = (TimeZone::get(one), TimeZone::get(other)) else { return false };
    let now = Timestamp::now();
    (0..53).all(|week| {
        let at = now + SignedDuration::from_hours(week * 7 * 24);
        one.to_offset(at) == other.to_offset(at)
    })
}

/// Such as `Tuesday, 2026-12-22 21:30 (Europe/Oslo)`.
pub fn written(at: Timestamp, zone: &TimeZone) -> String {
    let name = zone.iana_name().unwrap_or("UTC");
    format!("{} ({name})", at.to_zoned_datetime(zone.clone()).strftime("%A, %Y-%m-%d %H:%M"))
}

/// Like [`written`]. Midnight stands for a whole day, because hardly anything else begins then.
pub fn written_briefly(at: Timestamp, zone: &TimeZone) -> String {
    let local = zone.to_datetime(at);
    if local.time() == Time::midnight() { local.strftime("%A, %Y-%m-%d").to_string() } else { written(at, zone) }
}

/// Reads a local time such as `2026-12-24T08:00`, or one with an offset.
pub fn read(text: &str, zone: &TimeZone) -> Result<Timestamp, String> {
    let text = text.trim();
    if let Ok(at) = text.parse::<Timestamp>() {
        return Ok(at);
    }
    let local: DateTime = text.parse().map_err(|_| format!("{text} is not a time such as 2026-12-24T08:00"))?;
    Ok(local.to_zoned_datetime(zone.clone()).map_err(|error| error.to_string())?.timestamp())
}

/// The first moment after `after`. None when there is none.
pub fn next(when: &When, zone: &TimeZone, after: Timestamp) -> Result<Option<Timestamp>, String> {
    match when {
        When::Once(at) => Ok((*at > after).then_some(*at)),
        When::EveryMinutes(minutes) => Ok(Some(after + SignedDuration::from_mins((*minutes).max(1).into()))),
        When::Cron(pattern) => {
            let cron = CronParser::new().parse(pattern).map_err(|error| format!("{pattern} is not valid: {error}"))?;
            match cron.find_next_occurrence(&after.to_zoned_datetime(zone.clone()), false) {
                Ok(at) => Ok(Some(at.timestamp())),
                Err(croner::errors::CronError::TimeSearchLimitExceeded) => Ok(None),
                Err(error) => Err(error.to_string()),
            }
        }
    }
}

/// The shortest time between two moments a rule describes. None when it happens once.
pub fn shortest_gap(when: &When, zone: &TimeZone, from: Timestamp) -> Result<Option<SignedDuration>, String> {
    let mut last = None;
    let mut shortest = None;
    let mut at = from;
    // Rules can be irregular, such as every minute between eight and nine.
    for _ in 0..200 {
        let Some(next) = next(when, zone, at)? else { break };
        if let Some(last) = last {
            let gap = next.duration_since(last);
            shortest = Some(shortest.map_or(gap, |known: SignedDuration| known.min(gap)));
        }
        last = Some(next);
        at = next;
    }
    Ok(shortest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_clocks_agree() {
        assert!(shows_the_same("Europe/Oslo", "Europe/Berlin"));
        assert!(!shows_the_same("Europe/London", "Europe/Berlin"));
        // The same in winter only.
        assert!(!shows_the_same("Africa/Lagos", "Europe/Berlin"));
        assert!(!shows_the_same("Europe/Oslo", "nowhere"));
    }

    #[test]
    fn rules_follow_the_clock_on_the_wall() {
        let oslo = zone("Europe/Oslo");
        let eight = When::Cron("0 8 * * MON-FRI".into());
        // Summer time starts on Sunday, 28 March 2027.
        let friday = read("2027-03-26T09:00", &oslo).unwrap();
        let monday = next(&eight, &oslo, friday).unwrap().unwrap();
        assert_eq!(written(monday, &oslo), "Monday, 2027-03-29 08:00 (Europe/Oslo)");
        assert_eq!(monday.duration_since(friday), SignedDuration::from_hours(70));
        assert_eq!(next(&When::Once(friday), &oslo, monday).unwrap(), None);
        assert!(next(&When::Cron("often".into()), &oslo, friday).is_err());
        assert_eq!(
            shortest_gap(&When::Cron("*/10 8 * * *".into()), &oslo, friday).unwrap(),
            Some(SignedDuration::from_mins(10))
        );
    }
}
