//! When a task does its work and what that costs, in words.

use hub_app::words::{ago, capital};
use hub_client::protocol::ai::{AnswerWatch, Passing, PersonWatch, Schedule, TaskRun, Watch, When};
use jiff::{Timestamp, tz::TimeZone};

/// When it works, such as `Weekdays at 07:00 · Next on Thursday at 07:00`.
pub fn when(schedule: &Schedule, now: Timestamp) -> String {
    let zone = TimeZone::get(&schedule.time_zone).unwrap_or(TimeZone::system());
    let looks = match (&schedule.watches, &schedule.when) {
        (Some(Watch::Happens(_)), When::EveryMinutes(_)) => "Every time it happens".into(),
        (Some(Watch::New(_)), When::EveryMinutes(_)) => String::new(),
        (Some(Watch::Happens(_) | Watch::Answer(_)), When::Once(at)) => format!("Until {}", soon(*at, now, &zone)),
        (Some(Watch::Home(_) | Watch::Private(_) | Watch::Group(_) | Watch::Person(_)), When::EveryMinutes(_))
        | (Some(_), When::EveryMinutes(..=10)) => "When it changes".into(),
        (_, when) => often(when),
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
            format!("For every new {}", list(&kinds))
        }
        Watch::Answer(AnswerWatch { from, .. }) => format!("Waits for a reply from {from}"),
    });
    let next = if !schedule.enabled {
        Some("Paused".into())
    } else if schedule.watches.is_some() {
        None
    } else {
        schedule.next_at.map(|at| soon(at, now, &zone))
    };
    let next = match (&schedule.when, next) {
        (When::Once(_), Some(next)) => Some(capital(&next)),
        (_, Some(next)) if schedule.enabled => Some(format!("Next: {next}")),
        (_, next) => next,
    };
    [watches, Some(looks), next].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// Who works on it, since when, and what that costs, such as `Last worked on it an hour ago · Haiku · $0.12 in 30 days`.
pub fn worked(schedule: &Schedule) -> String {
    let last = schedule.last_at.map(|at| format!("Last run {}", ago(at)));
    let cost = schedule.dollars.filter(|dollars| *dollars > 0.).map(|dollars| match dollars {
        ..0.01 => "less than $0.01 in the last 30 days".into(),
        _ => format!("${dollars:.2} in the last 30 days"),
    });
    [last, schedule.model.clone(), cost].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// How many things a run has changed. None if it only looked.
pub fn changes(run: &TaskRun) -> Option<String> {
    match run.did.len() {
        0 => None,
        1 => Some("1 change".into()),
        count => Some(format!("{count} changes")),
    }
}

fn soon(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let (then, today) = (zone.to_datetime(at), zone.to_datetime(now).date());
    let time = hub_ui::region().time(then.time());
    let days = then.date().since(today).map_or(i32::MAX, |span| span.get_days());
    match days {
        ..=0 => format!("today at {time}"),
        1 => format!("tomorrow at {time}"),
        2..=6 => format!("on {} at {time}", then.strftime("%A")),
        _ => format!("on {} at {time}", then.strftime("%-d %B")),
    }
}

/// The usual ways to repeat something, in words. Empty when there are none for it, and for what happens only once.
fn often(when: &When) -> String {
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
    let times: Option<Vec<String>> = hour
        .split(',')
        .map(|hour| Some(hub_ui::region().time(jiff::civil::Time::new(hour.parse().ok()?, minute, 0, 0).ok()?)))
        .collect();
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
            Some(names) => format!("Every {}", list(&names)),
            None => return String::new(),
        },
        (day, "*") if day.parse::<u8>().is_ok() => format!("On day {day} of every month"),
        _ => return String::new(),
    };
    format!("{days} at {}", list(&times))
}

/// What people call one thing of this kind.
fn one(kind: &str) -> String {
    match kind {
        "mail" => "email".into(),
        kind => kind.replace('_', " "),
    }
}

/// Such as `Monday, Tuesday and Friday`.
fn list(words: &[impl AsRef<str>]) -> String {
    let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_become_words() {
        let time = |hour| hub_ui::region().time(jiff::civil::time(hour, 0, 0, 0));
        let cron = |rule: &str| often(&When::Cron(rule.into()));
        assert_eq!(cron("0 7 * * MON-FRI"), format!("Every weekday at {}", time(7)));
        assert_eq!(cron("0 8,20 * * *"), format!("Every day at {} and {}", time(8), time(20)));
        assert_eq!(cron("0 18 * * 1,thu,7"), format!("Every Monday, Thursday and Sunday at {}", time(18)));
        assert_eq!(cron("0 9 1 * *"), format!("On day 1 of every month at {}", time(9)));
        assert_eq!(cron("*/30 * * * *"), "Every 30 minutes");
        assert_eq!(cron("0 9 * 1-3 FRI#2"), "");
        assert_eq!(often(&When::EveryMinutes(180)), "Every 3 hours");
    }
}
