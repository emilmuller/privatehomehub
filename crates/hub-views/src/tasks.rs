//! When a task of the assistant does its work and what that costs, in words.

use hub_protocol::ai::{AnswerWatch, Passing, PersonWatch, Schedule, TaskRun, Watch, When};
use hub_words::{Region, capital, dollars, listed};
use jiff::{Timestamp, ZonedDateTime, civil::Time, tz::TimeZone};

/// When it works, such as `Weekdays at 07:00 · Next on Thursday at 07:00`.
pub fn when(schedule: &Schedule, now: &ZonedDateTime, region: &Region) -> String {
    let zone = TimeZone::get(&schedule.time_zone).unwrap_or_else(|_| now.time_zone().clone());
    let soon = |at| soon(at, now.timestamp(), &zone, region);
    let looks = match (&schedule.watches, &schedule.when) {
        (Some(Watch::Happens(_)), When::EveryMinutes(_)) => "Every time it happens".into(),
        (Some(Watch::New(_)), When::EveryMinutes(_)) => String::new(),
        (Some(Watch::Happens(_) | Watch::Answer(_)), When::Once(at)) => format!("Until {}", soon(*at)),
        (Some(Watch::Home(_) | Watch::Private(_) | Watch::Group(_) | Watch::Person(_)), When::EveryMinutes(_))
        | (Some(_), When::EveryMinutes(..=10)) => "When it changes".into(),
        (_, when) => often(when, region),
    };
    let watches = schedule.watches.as_ref().map(|watch| match watch {
        Watch::WebPage(address) => {
            let host = address.split("//").nth(1).unwrap_or(address).split('/').next().unwrap_or_default();
            format!("Watches {}", host.trim_start_matches("www."))
        }
        Watch::Home(_) => "Watches shared data".into(),
        Watch::Private(_) => "Watches your private data".into(),
        Watch::Group(_) => "Watches the data of a group".into(),
        Watch::Person(PersonWatch { name, place, when, .. }) => match when {
            Passing::Comes => format!("When {name} arrives at {place}"),
            Passing::Leaves => format!("When {name} leaves {place}"),
        },
        Watch::Happens(what) => format!("Waits until {}", what.trim_end_matches('.')),
        Watch::New(kinds) => {
            let kinds: Vec<String> = kinds.iter().map(|kind| one(kind)).collect();
            format!("For every new {}", listed(&kinds))
        }
        Watch::Answer(AnswerWatch { from, .. }) => format!("Waits for a reply from {from}"),
    });
    let next = if !schedule.enabled {
        Some("Paused".into())
    } else if schedule.watches.is_some() {
        None
    } else {
        schedule.next_at.map(|at| soon(at))
    };
    let next = match (&schedule.when, next) {
        (When::Once(_), Some(next)) => Some(capital(&next)),
        (_, Some(next)) if schedule.enabled => Some(format!("Next: {next}")),
        (_, next) => next,
    };
    [watches, Some(looks), next].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// When it did its work last, and what it costs, such as `Last run an hour ago · $0.12 in the last 30 days`.
pub fn worked(schedule: &Schedule, now: &ZonedDateTime, region: &Region) -> String {
    let last = schedule.last_at.map(|at| format!("Last run {}", region.ago(at, now)));
    let cost =
        schedule.dollars.filter(|dollars| *dollars > 0.).map(|spent| format!("{} in the last 30 days", dollars(spent)));
    [last, cost].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// How many things a run has changed. None if it only looked.
pub fn changes(run: &TaskRun) -> Option<String> {
    match run.did.len() {
        0 => None,
        1 => Some("1 change".into()),
        count => Some(format!("{count} changes")),
    }
}

fn soon(at: Timestamp, now: Timestamp, zone: &TimeZone, region: &Region) -> String {
    let (then, today) = (zone.to_datetime(at), zone.to_datetime(now).date());
    let time = region.time(then.time());
    let days = then.date().since(today).map_or(i32::MAX, |span| span.get_days());
    match days {
        ..=0 => format!("today at {time}"),
        1 => format!("tomorrow at {time}"),
        2..=6 => format!("on {} at {time}", then.strftime("%A")),
        _ if then.year() == today.year() => format!("on {} at {time}", then.strftime("%-d %B")),
        _ => format!("on {} at {time}", then.strftime("%-d %B %Y")),
    }
}

/// The usual ways to repeat something, in words. Empty when there are none for it, and for what happens only once.
fn often(when: &When, region: &Region) -> String {
    const DAYS: [(&str, &str); 7] = [
        ("SUN", "Sunday"),
        ("MON", "Monday"),
        ("TUE", "Tuesday"),
        ("WED", "Wednesday"),
        ("THU", "Thursday"),
        ("FRI", "Friday"),
        ("SAT", "Saturday"),
    ];
    let every = |minutes: u32| match minutes {
        1 => "Every minute".into(),
        60 => "Every hour".into(),
        1440 => "Every day".into(),
        minutes if minutes % 1440 == 0 => format!("Every {} days", minutes / 1440),
        minutes if minutes % 60 == 0 => format!("Every {} hours", minutes / 60),
        minutes => format!("Every {minutes} minutes"),
    };
    let rule = match when {
        When::Once(_) => return String::new(),
        When::EveryMinutes(minutes) => return every(*minutes),
        When::Cron(rule) => rule.to_uppercase(),
    };
    let parts: Vec<&str> = rule.split_whitespace().collect();
    let &[minute, hour, day, month, weekday] = parts.as_slice() else { return String::new() };
    if let ("*", "*", "*", "*", Some(Ok(minutes))) =
        (hour, day, month, weekday, minute.strip_prefix("*/").map(str::parse))
    {
        return every(minutes);
    }
    let (Ok(minute), "*") = (minute.parse::<i8>(), month) else { return String::new() };
    if (hour, day, weekday) == ("*", "*", "*") {
        return every(60);
    }
    let times: Option<Vec<String>> =
        hour.split(',').map(|hour| Some(region.time(Time::new(hour.parse().ok()?, minute, 0, 0).ok()?))).collect();
    let Some(times) = times else { return String::new() };
    let name = |day: &str| {
        let number = day.parse::<usize>().ok().map(|day| day % 7);
        DAYS.iter()
            .enumerate()
            .find(|(index, (short, _))| number == Some(*index) || *short == day)
            .map(|(_, day)| day.1)
    };
    let days = match (day, weekday) {
        ("*", "*") => "Every day".into(),
        ("*", "1-5" | "MON-FRI") => "Every weekday".into(),
        ("*", "0,6" | "6,0" | "SAT,SUN" | "SUN,SAT" | "6-7" | "6,7") => "Every weekend".into(),
        ("*", days) => match days.split(',').map(name).collect::<Option<Vec<_>>>() {
            Some(names) => format!("Every {}", listed(&names)),
            None => return String::new(),
        },
        (day, "*") if day.parse::<u8>().is_ok() => format!("On day {day} of every month"),
        _ => return String::new(),
    };
    format!("{days} at {}", listed(&times))
}

/// What people call one thing of this kind.
fn one(kind: &str) -> String {
    match kind {
        "mail" => "email".into(),
        kind => kind.replace('_', " "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_become_words() {
        let region = Region::from_locale("nb-NO");
        let often = |when| often(&when, &region);
        let cron = |rule: &str| often(When::Cron(rule.into()));
        assert_eq!(cron("0 7 * * MON-FRI"), "Every weekday at 07:00");
        assert_eq!(cron("0 8,20 * * *"), "Every day at 08:00 and 20:00");
        assert_eq!(cron("0 18 * * 1,thu,7"), "Every Monday, Thursday and Sunday at 18:00");
        assert_eq!(cron("0 9 1 * *"), "On day 1 of every month at 09:00");
        assert_eq!(cron("*/30 * * * *"), "Every 30 minutes");
        assert_eq!(cron("0 9 * 1-3 FRI#2"), "");
        assert_eq!(often(When::EveryMinutes(180)), "Every 3 hours");
    }

    #[test]
    fn days_that_are_far_away_have_a_year() {
        let region = Region::from_locale("nb-NO");
        let soon = |at: &str| {
            let (at, now) = (at.parse().unwrap(), "2026-12-27T10:00:00Z".parse().unwrap());
            soon(at, now, &TimeZone::UTC, &region)
        };
        assert_eq!(soon("2026-12-28T07:00:00Z"), "tomorrow at 07:00");
        assert_eq!(soon("2027-01-02T07:00:00Z"), "on Saturday at 07:00");
        assert_eq!(soon("2027-05-01T07:00:00Z"), "on 1 May 2027 at 07:00");
    }
}
