//! How it stands with new versions of the hub: a title, and a few words about it.

use hub_protocol::updates::{Doing, LastUpdate, NewVersion, Updates};
use hub_words::{Region, capital, size};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

const WHILE_IT_UPDATES: &str =
    "Your hub will be offline for a minute or two. If the update fails, the current version is restored.";

/// What the hub does now, or can do.
pub fn now(hub: &Updates, now: &ZonedDateTime, region: &Region) -> (String, String) {
    if let Some(obstacle) = &hub.obstacle {
        return (format!("Your hub is on version {}", hub.version), obstacle.clone());
    }
    let looked = || match hub.looked_at {
        Some(at) => format!("Version {}. Last checked {}.", hub.version, region.ago(at, now)),
        None => format!("Version {}.", hub.version),
    };
    let Some(NewVersion { version, bytes, failed, .. }) = &hub.next else {
        return match hub.doing {
            Doing::Looking => ("Checking for updates…".into(), looked()),
            _ => ("Your hub is up to date".into(), looked()),
        };
    };
    match hub.doing {
        Doing::Getting { done } => {
            (format!("Downloading version {version}"), format!("{:.0} % of {}.", done * 100., size(*bytes as i64)))
        }
        Doing::Installing => (format!("Installing version {version}"), WHILE_IT_UPDATES.into()),
        _ if *failed => (
            format!("Couldn't update to version {version}"),
            format!("Your hub is back on version {}. No data was lost.", hub.version),
        ),
        Doing::Ready { at: Some(at) } => {
            (format!("Version {version} will be installed {}", when(at, now.time_zone())), WHILE_IT_UPDATES.into())
        }
        Doing::Nothing | Doing::Looking | Doing::Ready { at: None } => {
            (format!("Version {version} is available"), WHILE_IT_UPDATES.into())
        }
    }
}

/// In the time of whoever looks, not in that of the hub.
fn when(at: Timestamp, zone: &TimeZone) -> String {
    let at = at.to_zoned_datetime(zone.clone());
    match at.hour() {
        0..=5 => at.strftime("tonight at %-H:%M").to_string(),
        _ => at.strftime("at %-H:%M").to_string(),
    }
}

/// How the last update went.
pub fn last(last: &LastUpdate, now: &ZonedDateTime, region: &Region) -> (String, String) {
    let LastUpdate { from, to, at, went_back } = last;
    let when = capital(&region.ago(*at, now));
    match went_back {
        // The programs from before were too broken to say what they were.
        None if from.is_empty() => (format!("Updated to version {to}"), format!("{when}.")),
        None => (format!("Updated to version {to}"), format!("{when}, from version {from}.")),
        Some(reason) => {
            let before = if from.is_empty() { "the previous version".into() } else { format!("version {from}") };
            let reason = capital(reason.trim_end_matches('.'));
            (format!("Couldn't update to version {to}"), format!("{when}, restored {before}. {reason}."))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_it_updates() {
        let zone = TimeZone::get("Europe/Paris").unwrap();
        assert_eq!(when("2026-12-22T02:30:00Z".parse().unwrap(), &zone), "tonight at 3:30");
        assert_eq!(when("2026-12-22T09:05:00Z".parse().unwrap(), &zone), "at 10:05");
    }

    #[test]
    fn says_how_the_last_one_went() {
        let now: ZonedDateTime = "2026-12-22T12:00[Europe/Paris]".parse().unwrap();
        let from = |from: &str, went_back: Option<&str>| LastUpdate {
            from: from.into(),
            to: "0.5".into(),
            at: now.timestamp(),
            went_back: went_back.map(str::to_owned),
        };
        let say_from = |before, went_back| last(&from(before, went_back), &now, &Region::from_locale("nb-NO"));
        let say = |went_back| say_from("0.4", went_back);
        assert_eq!(say(None), ("Updated to version 0.5".into(), "Just now, from version 0.4.".into()));
        let (title, words) = say(Some("the disk is full."));
        assert_eq!(title, "Couldn't update to version 0.5");
        assert_eq!(words, "Just now, restored version 0.4. The disk is full.");
        assert_eq!(say_from("", None).1, "Just now.");
        assert_eq!(
            say_from("", Some("the disk is full")).1,
            "Just now, restored the previous version. The disk is full."
        );
    }
}
