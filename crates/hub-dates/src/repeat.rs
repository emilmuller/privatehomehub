use std::sync::LazyLock;

use hub_protocol::calendar::{Repeat, When};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime, Time, date},
    tz::TimeZone,
};
use occur::{
    builder::{Freq, Rule},
    civil as other,
    options::{Compat, DtstartPolicy, Options},
    sets::{RecurrenceSet, Stamp},
};

use crate::{
    DateError, Result, check_rule, day_start,
    days::{CALENDARS, rule_days},
    time_zone,
};

/// Nothing is shown before or after these. Keeps every calculation finite.
const EARLIEST: Date = date(1600, 1, 1);
const LATEST: Date = date(2600, 1, 1);

/// How far ahead to look for the next time something happens. A leap month can take decades to come back.
const SEARCH_YEARS: i32 = 60;

/// One time an event happens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Happening {
    /// The start by the rule, which identifies this occurrence even after it was moved.
    pub original: DateTime,
    pub when: When,
    pub starts_at: Timestamp,
    /// The moment after the end. For whole days that is midnight.
    pub ends_at: Timestamp,
    /// Set if the rule is about an exact moment, such as a full moon.
    pub moment: Option<Timestamp>,
}

/// The times an event happens that overlap the time between two moments, in order. `viewer` is where whoever looks
/// is: a birthday lasts from midnight to midnight there.
pub fn expand(
    when: &When,
    repeat: Option<&Repeat>,
    from: Timestamp,
    to: Timestamp,
    viewer: &TimeZone,
) -> Result<Vec<Happening>> {
    let length = length(when);
    // Clocks around the world are at most a day apart, so a day more on both sides is always enough.
    let earliest = viewer.to_datetime(from).saturating_sub(length).saturating_sub(1.day());
    let latest = viewer.to_datetime(to).saturating_add(1.day());
    let starts = match repeat {
        None => vec![(when.start(), None)],
        Some(repeat) => starts(when, repeat, earliest, latest, viewer)?,
    };
    let mut found = Vec::with_capacity(starts.len());
    for (start, moment) in starts {
        let happening = place(when, start, moment, viewer)?;
        // Something without any length still shows if it is right at the beginning.
        let visible = happening.ends_at > from || happening.starts_at == from;
        if visible && happening.starts_at < to {
            found.push(happening);
        }
    }
    Ok(found)
}

/// The first `count` times an event happens.
pub fn next(when: &When, repeat: &Repeat, count: usize, viewer: &TimeZone) -> Result<Vec<Happening>> {
    let (start, mut found) = (when.start(), Vec::new());
    let mut from = start;
    // Most things happen again soon, so look a little further each time instead of far ahead at once.
    for years in [1, 2, 4, 8, 16, SEARCH_YEARS] {
        let to = start.saturating_add(years.years());
        found.extend(starts(when, repeat, from, to, viewer)?);
        if found.len() >= count {
            break;
        }
        from = to;
    }
    found.truncate(count);
    found.into_iter().map(|(start, moment)| place(when, start, moment, viewer)).collect()
}

/// Whether the rule itself makes an event happen at exactly this time.
pub fn happens_at(when: &When, repeat: &Repeat, start: DateTime, viewer: &TimeZone) -> Result<bool> {
    let after = start.saturating_add(1.second());
    Ok(starts(when, repeat, start, after, viewer)?.iter().any(|(found, _)| *found == start))
}

/// Brings a repeat that comes from outside into the form it is stored in, and moves the start to the first time the
/// event really happens: "every full moon" from today on does not begin today.
pub fn tidy_rule(when: &When, repeat: &Repeat, viewer: &TimeZone) -> Result<(When, Repeat)> {
    check_repeat(when, repeat)?;
    let repeat = tidy_end(when, repeat)?;
    let first = next(when, &repeat, 1, viewer)?.into_iter().next();
    let first = first.ok_or_else(|| DateError::Repeat("it never happens".into()))?;
    Ok((first.when, repeat))
}

/// The same for a repeat that somebody chooses now. Every other Friday begins on the next Friday, and not a week later
/// because the one of this week is over.
pub fn begin_rule(when: &When, repeat: &Repeat, viewer: &TimeZone) -> Result<(When, Repeat)> {
    let Repeat::Rule { rule } = repeat else { return tidy_rule(when, repeat, viewer) };
    let each_time = Repeat::Rule { rule: without_part(rule, "INTERVAL") };
    let (first, _) = tidy_rule(when, &each_time, viewer)?;
    tidy_rule(&first, repeat, viewer)
}

pub fn check_repeat(when: &When, repeat: &Repeat) -> Result<()> {
    check_when(when)?;
    match repeat {
        Repeat::Days { days, .. } => check_rule(days),
        Repeat::Rule { rule } => {
            if rule.len() > 1_000 {
                return Err(DateError::Repeat("it is too long".into()));
            }
            match parse(&local_until(rule, when)?)?.freq() {
                Freq::Secondly | Freq::Minutely => Err(DateError::Repeat("it happens too often".into())),
                _ => Ok(()),
            }
        }
    }
}

pub fn check_when(when: &When) -> Result<()> {
    let start = when.start().date();
    if start < EARLIEST || start >= LATEST {
        return Err(DateError::Repeat("the year is out of range".into()));
    }
    let backwards = match when {
        When::Days { first, last } => last < first,
        When::Times { start, end, time_zone: zone, end_time_zone } => {
            let (from, to) = (time_zone(zone)?, time_zone(end_time_zone.as_ref().unwrap_or(zone))?);
            moment(&to, *end)? < moment(&from, *start)?
        }
    };
    if backwards { Err(DateError::EndsBeforeStart) } else { Ok(()) }
}

/// Splits a repeating event in two at one of its occurrences: the repeat for the part before it and the one for the
/// part from it on.
pub fn stop_before(when: &When, repeat: &Repeat, at: DateTime, viewer: &TimeZone) -> Result<(Repeat, Repeat)> {
    Ok(match repeat {
        Repeat::Days { days, .. } => {
            let until = Some(at.date().saturating_sub(1.day()));
            (Repeat::Days { days: days.clone(), until }, repeat.clone())
        }
        Repeat::Rule { rule } => {
            let end = match when {
                When::Days { .. } => basic_date(at.date().saturating_sub(1.day())),
                When::Times { .. } => basic_time(at.saturating_sub(1.second())),
            };
            let before = with_part(&without_part(&without_part(rule, "COUNT"), "UNTIL"), "UNTIL", &end);
            let after = match parse(rule)?.count() {
                Some(count) => {
                    let gone = starts(when, repeat, when.start(), at, viewer)?.len() as u32;
                    with_part(&without_part(rule, "COUNT"), "COUNT", &count.saturating_sub(gone).max(1).to_string())
                }
                None => rule.clone(),
            };
            (Repeat::Rule { rule: before }, Repeat::Rule { rule: after })
        }
    })
}

/// Changes a rule along with the day of the event: when "weekly on Tuesday" is dragged to a Wednesday, it becomes
/// "weekly on Wednesday". Rules where it is not clear what that would mean stay as they are.
pub fn move_rule(repeat: &Repeat, from: Date, to: Date) -> Repeat {
    let moved = || {
        let Repeat::Rule { rule } = repeat else { return None };
        let bare = without_part(rule, "UNTIL");
        let known = say_when::Rule::parse(&bare)?;
        // Only if nothing in the rule was lost on the way.
        if parse(&known.to_string()).ok()? != parse(&bare).ok()? {
            return None;
        }
        let day = |day: Date| say_when::Day::new(day.year().into(), day.month() as u32, day.day() as u32);
        let mut moved = known.moved(day(from)?, day(to)?).to_string();
        if let Some(until) = part(rule, "UNTIL") {
            moved = with_part(&moved, "UNTIL", until);
        }
        Some(Repeat::Rule { rule: moved })
    };
    moved().unwrap_or_else(|| repeat.clone())
}

/// The repeat without its last day, and that day if it has one.
pub fn without_end(repeat: &Repeat) -> (Repeat, Option<Date>) {
    match repeat {
        Repeat::Days { days, until } => (Repeat::Days { days: days.clone(), until: None }, *until),
        Repeat::Rule { rule } => {
            let until = part(rule, "UNTIL").and_then(|until| until.get(..8)?.parse().ok());
            (Repeat::Rule { rule: if until.is_some() { without_part(rule, "UNTIL") } else { rule.clone() } }, until)
        }
    }
}

/// Lets it end on this day, whatever ended it before.
pub fn end_on(when: &When, repeat: &Repeat, last: Date) -> Repeat {
    match repeat {
        Repeat::Days { days, .. } => Repeat::Days { days: days.clone(), until: Some(last) },
        Repeat::Rule { rule } => {
            let end = match when {
                When::Days { .. } => basic_date(last),
                When::Times { .. } => basic_time(last.at(23, 59, 59, 0)),
            };
            Repeat::Rule { rule: with_part(&without_part(&without_part(rule, "COUNT"), "UNTIL"), "UNTIL", &end) }
        }
    }
}

type Start = (DateTime, Option<Timestamp>);

/// When an event starts by its rule, from one time up to but not including another, on the clocks of its own zone.
pub(crate) fn starts(
    when: &When,
    repeat: &Repeat,
    from: DateTime,
    to: DateTime,
    viewer: &TimeZone,
) -> Result<Vec<Start>> {
    let first = when.start();
    let (from, to) = (from.max(first), to.min(LATEST.to_datetime(Time::midnight())));
    if from >= to {
        return Ok(vec![]);
    }
    match repeat {
        Repeat::Days { days, until } => {
            let zone = match when {
                When::Days { .. } => viewer.clone(),
                When::Times { time_zone: zone, .. } => time_zone(zone)?,
            };
            let mut last = to.date().saturating_add(1.day());
            if let Some(until) = until {
                last = last.min(until.saturating_add(1.day()));
            }
            let found = rule_days(days, from.date(), last, &zone).into_iter();
            let found = found.map(|found| (found.day.to_datetime(first.time()), found.moment));
            Ok(found.filter(|(start, _)| *start >= from && *start < to).collect())
        }
        Repeat::Rule { rule } => {
            // Worked out on the clocks of the event's own zone, without the zone: at nine is at nine, all year.
            let stamp: fn(DateTime) -> Option<Stamp> = match when {
                When::Days { .. } => |at| Some(Stamp::Date(to_other(at)?.date())),
                When::Times { .. } => |at| Some(Stamp::Floating(to_other(at)?)),
            };
            // A day has no time, so a range that ends during a day has to include it.
            let to = if matches!(when, When::Days { .. }) && to.time() != Time::midnight() {
                to.date().saturating_add(1.day()).to_datetime(Time::midnight())
            } else {
                to
            };
            let odd = || DateError::Repeat("the year is out of range".into());
            let set = RecurrenceSet::new(stamp(first).ok_or_else(odd)?)
                .with_options(OPTIONS.clone())
                .and_then(|set| set.with_rrule(parse_raw(rule)?))
                .map_err(wrong)?;
            let found = set.between(&stamp(from).ok_or_else(odd)?, &stamp(to).ok_or_else(odd)?).map_err(wrong)?;
            Ok(found.iter().filter_map(|found| Some((from_other(found.local())?, None))).collect())
        }
    }
}

/// A start the rule does not land on is not an occurrence, as in Google Calendar.
static OPTIONS: LazyLock<Options> = LazyLock::new(|| {
    let compat = Compat::strict().with_dtstart(DtstartPolicy::OnlyIfMatching);
    Options::default().with_calendars(CALENDARS.clone()).with_compat(compat)
});

fn wrong(error: occur::Error) -> DateError {
    DateError::Repeat(error.to_string())
}

fn parse_raw(rule: &str) -> std::result::Result<Rule, occur::Error> {
    Rule::parse_with(rule, &OPTIONS)
}

pub(crate) fn parse(rule: &str) -> Result<Rule> {
    parse_raw(rule).map_err(wrong)
}

pub(crate) fn tidy_end(when: &When, repeat: &Repeat) -> Result<Repeat> {
    Ok(match repeat {
        Repeat::Rule { rule } => Repeat::Rule { rule: local_until(rule, when)? },
        days @ Repeat::Days { .. } => days.clone(),
    })
}

/// Rewrites the end of a rule to the clocks of the event: a date for whole days and a local time for the rest. Other
/// calendars usually write it in UTC.
fn local_until(rule: &str, when: &When) -> Result<String> {
    let rule = rule.trim().trim_start_matches("RRULE:").to_ascii_uppercase();
    let Some(until) = part(&rule, "UNTIL") else { return Ok(rule) };
    let odd = || DateError::Repeat("the last day is not a date".into());
    let digits = until.trim_end_matches('Z');
    let day: Date = digits.get(..8).and_then(|day| day.parse().ok()).ok_or_else(odd)?;
    let time = match digits.get(9..) {
        Some(time) if !time.is_empty() => Some(Time::strptime("%H%M%S", time).map_err(|_| odd())?),
        _ => None,
    };
    let text = match (when, time) {
        (When::Days { .. }, _) => basic_date(day),
        (When::Times { .. }, None) => basic_time(day.at(23, 59, 59, 0)),
        (When::Times { time_zone: zone, .. }, Some(time)) => {
            let at = day.to_datetime(time);
            let utc = until.ends_with('Z').then(|| TimeZone::UTC.to_timestamp(at).ok()).flatten();
            basic_time(match utc {
                Some(moment) => time_zone(zone)?.to_datetime(moment),
                None => at,
            })
        }
    };
    Ok(with_part(&without_part(&rule, "UNTIL"), "UNTIL", &text))
}

/// The rule as iCalendar files need it, where the end has to be in UTC if the event has a time zone.
pub fn rule_for_files(rule: &str, when: &When) -> Result<String> {
    let (Some(until), When::Times { time_zone: zone, .. }) = (part(rule, "UNTIL"), when) else {
        return Ok(rule.to_owned());
    };
    let odd = |_| DateError::Repeat("the last day is not a date".into());
    let until = moment(&time_zone(zone)?, DateTime::strptime("%Y%m%dT%H%M%S", until).map_err(odd)?)?;
    let until = format!("{}Z", basic_time(TimeZone::UTC.to_datetime(until)));
    Ok(with_part(&without_part(rule, "UNTIL"), "UNTIL", &until))
}

fn basic_date(day: Date) -> String {
    day.strftime("%Y%m%d").to_string()
}

fn basic_time(at: DateTime) -> String {
    at.strftime("%Y%m%dT%H%M%S").to_string()
}

pub(crate) fn part<'a>(rule: &'a str, name: &str) -> Option<&'a str> {
    rule.split(';').find_map(|part| part.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value))
}

pub(crate) fn without_part(rule: &str, name: &str) -> String {
    let keep = |part: &&str| part.split_once('=').is_none_or(|(key, _)| key != name);
    rule.split(';').filter(keep).collect::<Vec<_>>().join(";")
}

pub(crate) fn with_part(rule: &str, name: &str, value: &str) -> String {
    format!("{rule};{name}={value}")
}

/// How long an event lasts on the clock. A night shift still ends at seven when clocks change during it.
fn length(when: &When) -> jiff::Span {
    match when {
        When::Days { first, last } => (*last - *first).get_days().max(0).days(),
        When::Times { start, end, .. } => *end - *start,
    }
}

/// Puts one occurrence where it belongs.
fn place(when: &When, start: DateTime, exact: Option<Timestamp>, viewer: &TimeZone) -> Result<Happening> {
    let end = start.saturating_add(length(when));
    let (placed, starts_at, ends_at) = match when {
        When::Days { .. } => (
            When::Days { first: start.date(), last: end.date() },
            day_start(start.date(), viewer),
            day_start(end.date().saturating_add(1.day()), viewer),
        ),
        When::Times { time_zone: zone, end_time_zone, .. } => {
            let from = time_zone(zone)?;
            let to = end_time_zone.as_ref().map_or(Ok(from.clone()), |zone| time_zone(zone))?;
            let starts_at = moment(&from, start)?;
            let when = When::Times { start, end, time_zone: zone.clone(), end_time_zone: end_time_zone.clone() };
            (when, starts_at, moment(&to, end)?.max(starts_at))
        }
    };
    Ok(Happening { original: start, when: placed, starts_at, ends_at, moment: exact })
}

/// A time that clocks skip in spring is taken an hour later, and one they show twice in autumn is the first.
fn moment(zone: &TimeZone, at: DateTime) -> Result<Timestamp> {
    zone.to_timestamp(at).map_err(|_| DateError::Repeat("the year is out of range".into()))
}

fn to_other(at: DateTime) -> Option<other::DateTime> {
    let day = other::Date::new(at.year().into(), at.month() as u8, at.day() as u8)?;
    other::DateTime::new(day, at.hour() as u8, at.minute() as u8, at.second() as u8)
}

fn from_other(at: other::DateTime) -> Option<DateTime> {
    let day = at.date();
    let day = Date::new(day.year().try_into().ok()?, day.month() as i8, day.day() as i8).ok()?;
    Some(day.at(at.hour() as i8, at.minute() as i8, at.second() as i8, 0))
}
