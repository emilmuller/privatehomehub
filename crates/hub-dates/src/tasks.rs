//! Tasks that repeat. They are due on a day, without a time, and somebody does them earlier or later than that.

use hub_protocol::calendar::{Repeat, TaskRepeat, When};
use jiff::{Span, ToSpan, civil::Date, tz::TimeZone};
use occur::builder::Freq;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Result, check_repeat,
    describe::{UNREADABLE, describe_from},
    repeat::{parse, part, starts, tidy_end},
};

/// How far ahead to look for the next time, a little further each time.
const YEARS: [i32; 6] = [1, 2, 4, 8, 16, 60];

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

/// How a task repeats, in words, such as `Every 2 weeks on Tuesday` or `2 weeks after completion`. Without a first day, it
/// says no more than the rule does.
pub fn describe_task(repeat: &TaskRepeat, first: impl Into<Option<Date>>) -> String {
    let first = first.into();
    let words = || describe_from(first, &repeat.repeat);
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

/// How something repeats, for whoever finds it in the database and not on a page that knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repeats {
    /// What people call that, such as `weekly`, if there is a word for it.
    pub often: Option<&'static str>,
    /// See [`describe_task`].
    pub words: String,
}

/// What a value of the database says about how something repeats, whoever has written it down: the way that events and tasks
/// have it, or only as a rule. Nothing if it is about something else, and no words if nobody can read it.
pub fn repeats_in(value: &Value, first: Option<Date>) -> Option<Repeats> {
    let repeat = match value {
        Value::Object(all) if all.contains_key("type") => TaskRepeat::deserialize(value).ok()?,
        Value::String(text) => {
            let rule = text.trim();
            let rule = rule.strip_prefix("RRULE:").unwrap_or(rule);
            let is_rule = !rule.contains(char::is_whitespace) && part(rule, "FREQ").is_some();
            let rule = is_rule.then(|| rule.to_owned())?;
            TaskRepeat { repeat: Repeat::Rule { rule }, after_done: false }
        }
        _ => return None,
    };
    let words = Some(describe_task(&repeat, first)).filter(|words| words != UNREADABLE).unwrap_or_default();
    Some(Repeats { often: often(&repeat.repeat), words })
}

/// Nothing for every second week, and nothing for several days of a week.
fn often(repeat: &Repeat) -> Option<&'static str> {
    let Repeat::Rule { rule } = repeat else { return None };
    let is_each = part(rule, "INTERVAL").is_none_or(|every| every == "1");
    let is_once =
        ["BYDAY", "BYMONTHDAY", "BYMONTH"].iter().all(|days| !part(rule, days).is_some_and(|days| days.contains(',')));
    match part(rule, "FREQ").filter(|_| is_each && is_once)? {
        "DAILY" => Some("daily"),
        "WEEKLY" => Some("weekly"),
        "MONTHLY" => Some("monthly"),
        "YEARLY" => Some("yearly"),
        _ => None,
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

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::{Anchor, DayRule, MoonPhase};
    use jiff::civil::date;
    use serde_json::json;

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
    fn a_value_of_the_database_says_how_something_repeats() {
        let says = |value: Value, first| repeats_in(&value, first).map(|it| (it.often.unwrap_or_default(), it.words));
        let sunday = Some(date(2027, 1, 3));
        for (value, first, often, words) in [
            (json!({ "type": "rule", "rule": "FREQ=WEEKLY;BYDAY=SU" }), None, "weekly", "Every Sunday"),
            (json!({ "type": "rule", "rule": "FREQ=WEEKLY" }), sunday, "weekly", "Every Sunday"),
            (json!({ "type": "rule", "rule": "FREQ=WEEKLY" }), None, "weekly", "Every week"),
            (
                json!({ "type": "rule", "rule": "FREQ=WEEKLY", "after_done": true }),
                None,
                "weekly",
                "1 week after completion",
            ),
            (json!("RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU"), None, "", "Every 2 weeks on Tuesday"),
            (json!("FREQ=YEARLY"), None, "yearly", "Every year"),
            (json!("FREQ=SOMETIMES"), None, "", ""),
        ] {
            assert_eq!(says(value.clone(), first), Some((often, words.to_owned())), "{value}");
        }
        for value in
            [json!({ "type": "bike", "color": "red" }), json!("The rule is FREQ=WEEKLY"), json!("weekly"), json!(7)]
        {
            assert_eq!(says(value.clone(), None), None, "{value}");
        }
    }

    #[test]
    fn a_task_and_an_event_repeat_in_the_same_words() {
        let kept = r#"{"type":"rule","rule":"FREQ=DAILY"}"#;
        let read: TaskRepeat = serde_json::from_str(kept).unwrap();
        assert_eq!((serde_json::to_string(&read).unwrap().as_str(), read.after_done), (kept, false));
        let read: Repeat = serde_json::from_str(r#"{"type":"rule","rule":"FREQ=DAILY","after_done":true}"#).unwrap();
        assert_eq!(read, Repeat::Rule { rule: "FREQ=DAILY".into() });
    }
}
