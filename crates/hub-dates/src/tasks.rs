//! Tasks that repeat. They are due on a day, without a time, and somebody does them earlier or later than that.

use hub_protocol::calendar::{Repeat, TaskRepeat, When};
use jiff::{Span, ToSpan, civil::Date, tz::TimeZone};
use occur::builder::Freq;

use crate::{
    Result, check_repeat, describe,
    repeat::{parse, part, starts, tidy_end},
};

/// How far ahead to look for the next time, a little further each time.
const YEARS: [i32; 6] = [1, 2, 4, 8, 16, 60];

const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

/// The days on which something that repeats is due, from one day to another, both included. `first` is the day that the
/// repeats are counted from.
pub fn days_due(repeat: &Repeat, first: Date, from: Date, to: Date, zone: &TimeZone) -> Result<Vec<Date>> {
    let when = When::Days { first, last: first };
    let (from, end) = (from.at(0, 0, 0, 0), to.saturating_add(1.day()).at(0, 0, 0, 0));
    Ok(starts(&when, &tidy_end(&when, repeat)?, from, end, zone)?.into_iter().map(|(start, _)| start.date()).collect())
}

/// The next day it is due after this one, which is the day it was done if it counts from there. Nothing if that was the
/// last time.
pub fn next_due(repeat: &TaskRepeat, first: Date, after: Date, zone: &TimeZone) -> Result<Option<Date>> {
    if repeat.after_done
        && let Some((span, until)) = span(&repeat.repeat)?
    {
        let next = after.saturating_add(span);
        return Ok(Some(next).filter(|next| until.is_none_or(|until| *next <= until)));
    }
    let mut from = after.saturating_add(1.day());
    for years in YEARS {
        let to = after.saturating_add(years.years());
        if let Some(next) = days_due(&repeat.repeat, first, from, to, zone)?.first() {
            return Ok(Some(*next));
        }
        from = to.saturating_add(1.day());
    }
    Ok(None)
}

/// The first day that something is due that begins on this day or later: "every full moon" from today on does not begin
/// today. Also makes sure that a repeat from outside can be worked out.
pub fn first_due(repeat: &TaskRepeat, from: Date, zone: &TimeZone) -> Result<Option<Date>> {
    check_repeat(&When::Days { first: from, last: from }, &repeat.repeat)?;
    if repeat.after_done && span(&repeat.repeat)?.is_some() {
        return Ok(Some(from));
    }
    let counted_from_due = TaskRepeat { repeat: repeat.repeat.clone(), after_done: false };
    next_due(&counted_from_due, from, from.saturating_sub(1.day()), zone)
}

/// How a task repeats, in words, such as `Every 2 weeks on Tuesday` or `2 weeks after completion`.
pub fn describe_task(repeat: &TaskRepeat, first: Date) -> String {
    let words = || describe(&When::Days { first, last: first }, &repeat.repeat);
    if !repeat.after_done {
        return words();
    }
    match span(&repeat.repeat) {
        Ok(Some((span, until))) => {
            let parts =
                [(span.get_days(), "day"), (span.get_weeks(), "week"), (span.get_months(), "month")].into_iter();
            let parts = parts.chain([(i32::from(span.get_years()), "year")]).filter(|(count, _)| *count > 0);
            let words: Vec<String> =
                parts.map(|(count, unit)| format!("{count} {unit}{}", if count == 1 { "" } else { "s" })).collect();
            let until = until.map_or_else(String::new, |until| until.strftime(", until %-d %B %Y").to_string());
            format!("{} after completion{until}", words.join(" "))
        }
        _ => format!("{}, after completion", words()),
    }
}

/// How often a rule is, whatever its days, and the last day it can be on. Nothing for days that only come when they come,
/// such as a full moon.
fn span(repeat: &Repeat) -> Result<Option<(Span, Option<Date>)>> {
    let Repeat::Rule { rule } = repeat else { return Ok(None) };
    let known = parse(rule)?;
    let every = part(rule, "INTERVAL").and_then(|every| every.parse::<i32>().ok()).unwrap_or(1).clamp(1, 1000);
    let span = match known.freq() {
        Freq::Yearly => every.years(),
        Freq::Monthly => every.months(),
        Freq::Weekly => every.weeks(),
        _ => every.days(),
    };
    let until = part(rule, "UNTIL").and_then(|until| until.get(..8)?.parse().ok());
    Ok(Some((span, until)))
}

/// The repeats that make sense for something that starts on this day, in words and as rules.
pub fn common_repeats(day: Date) -> Vec<(String, String)> {
    let weekday = WEEKDAYS[day.weekday().to_monday_zero_offset() as usize];
    let nth = (day.day() - 1) / 7 + 1;
    let is_last = day.day() + 7 > day.days_in_month();
    let rules = [
        Some("FREQ=DAILY".to_owned()),
        Some(format!("FREQ=WEEKLY;BYDAY={weekday}")),
        Some(format!("FREQ=WEEKLY;INTERVAL=2;BYDAY={weekday}")),
        Some("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR".to_owned()),
        Some(format!("FREQ=MONTHLY;BYMONTHDAY={}", day.day())),
        (nth <= 4).then(|| format!("FREQ=MONTHLY;BYDAY={nth}{weekday}")),
        is_last.then(|| format!("FREQ=MONTHLY;BYDAY=-1{weekday}")),
        Some(format!("FREQ=YEARLY;BYMONTH={};BYMONTHDAY={}", day.month(), day.day())),
    ];
    let when = When::Days { first: day, last: day };
    let named = |rule: String| (describe(&when, &Repeat::Rule { rule: rule.clone() }), rule);
    rules.into_iter().flatten().map(named).collect()
}

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::{Anchor, DayRule, MoonPhase};
    use jiff::civil::date;

    use super::*;

    fn repeat(rule: &str, after_done: bool) -> TaskRepeat {
        TaskRepeat { repeat: Repeat::Rule { rule: rule.into() }, after_done }
    }

    fn next(repeat: &TaskRepeat, first: Date, after: Date) -> Option<Date> {
        next_due(repeat, first, after, &TimeZone::UTC).unwrap()
    }

    #[test]
    fn it_is_due_again_on_its_days_or_some_time_after_it_was_done() {
        // Saturday 26 December 2026.
        let (first, done_late) = (date(2026, 12, 26), date(2026, 12, 29));
        let fixed = repeat("FREQ=WEEKLY;INTERVAL=2;BYDAY=SA", false);
        assert_eq!(next(&fixed, first, done_late), Some(date(2027, 1, 9)));
        assert_eq!(next(&fixed, first, date(2027, 1, 2)), Some(date(2027, 1, 9)), "not the Saturday between them");
        let counted = repeat("FREQ=WEEKLY;INTERVAL=2;BYDAY=SA", true);
        assert_eq!(next(&counted, first, done_late), Some(date(2027, 1, 12)));
        // A month without this day ends earlier.
        assert_eq!(next(&repeat("FREQ=MONTHLY", true), first, date(2027, 1, 31)), Some(date(2027, 2, 28)));
        let ends = repeat("FREQ=DAILY;INTERVAL=3;UNTIL=20270101", true);
        assert_eq!((next(&ends, first, first), next(&ends, first, date(2026, 12, 30))), (Some(done_late), None));
        assert_eq!(next(&repeat("FREQ=DAILY;COUNT=2", false), first, date(2026, 12, 27)), None);
        let until = repeat("FREQ=DAILY;UNTIL=20261227T225959Z", false);
        assert_eq!(
            (next(&until, first, first), next(&until, first, date(2026, 12, 27))),
            (Some(date(2026, 12, 27)), None)
        );
    }

    #[test]
    fn it_begins_on_the_first_day_that_fits() {
        let first = |repeat: &TaskRepeat, from| first_due(repeat, from, &TimeZone::UTC).unwrap();
        let friday = date(2026, 12, 25);
        assert_eq!(first(&repeat("FREQ=WEEKLY;BYDAY=SA", false), friday), Some(date(2026, 12, 26)));
        assert_eq!(first(&repeat("FREQ=WEEKLY;BYDAY=SA", true), friday), Some(friday));
        let moon = Anchor::Moon { phase: MoonPhase::Full, from: None, time_zone: None };
        let moon = Repeat::Days { days: DayRule { anchor: moon, shifts: vec![] }, until: None };
        for after_done in [false, true] {
            let moon = TaskRepeat { repeat: moon.clone(), after_done };
            assert_eq!(first(&moon, friday), Some(date(2027, 1, 22)));
        }
        assert!(first_due(&repeat("FREQ=SOMETIMES", false), friday, &TimeZone::UTC).is_err());
    }

    #[test]
    fn it_says_how_it_repeats() {
        let first = date(2026, 12, 26);
        let says = |rule: &str, after_done| describe_task(&repeat(rule, after_done), first);
        assert_eq!(says("FREQ=WEEKLY;BYDAY=SA", false), "Every Saturday");
        assert_eq!(says("FREQ=WEEKLY;BYDAY=SA", true), "1 week after completion");
        assert_eq!(says("FREQ=DAILY;INTERVAL=10", true), "10 days after completion");
        assert_eq!(
            says("FREQ=MONTHLY;INTERVAL=3;UNTIL=20271001T235959", true),
            "3 months after completion, until 1 October 2027"
        );
    }

    #[test]
    fn a_task_and_an_event_repeat_in_the_same_words() {
        let kept = r#"{"type":"rule","rule":"FREQ=DAILY"}"#;
        let read: TaskRepeat = serde_json::from_str(kept).unwrap();
        assert_eq!((serde_json::to_string(&read).unwrap().as_str(), read.after_done), (kept, false));
        let read: Repeat = serde_json::from_str(r#"{"type":"rule","rule":"FREQ=DAILY","after_done":true}"#).unwrap();
        assert_eq!(read, Repeat::Rule { rule: "FREQ=DAILY".into() });
    }

    #[test]
    fn common_repeats_follow_the_day() {
        let names = |day| common_repeats(day).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        let fourth = names(date(2026, 12, 25));
        assert!(fourth.contains(&"Every month on the 4th Friday".into()));
        assert!(fourth.contains(&"Every month on the last Friday".into()));
        let fifth = names(date(2026, 12, 31));
        assert!(!fifth.iter().any(|name| name.contains("4th") || name.contains("5th")));
        assert!(fifth.contains(&"Every month on the last Thursday".into()));
    }
}
