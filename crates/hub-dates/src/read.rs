//! Reads events written in plain English, such as `Swimming with Emma every Tuesday at 5pm until June`.

use std::ops::Range;

use hub_protocol::calendar::{
    Anchor, DayRule, EventDraft, Meaning, MoonPhase, ReadText, Repeat, Shift, TextPart, When,
};
use jiff::{
    ToSpan,
    civil::{Date, Time, Weekday, date},
};
use say_when::{
    Calendar, Day, EventContext, Locale, Mention, NamedDate, NamedDay, Offset, OffsetUnit, Options, Reader,
    Shift as Moved, WordRole,
};
use uuid::Uuid;

use crate::{Result, catalogue, describe, rule_days, tidy_rule, time_zone};

/// Someone who can be mentioned, and whose birthday can be.
#[derive(Debug, Clone)]
pub struct KnownPerson {
    pub id: Uuid,
    pub name: String,
    pub birthday: Option<Date>,
}

/// Phrases for things that happen many times a year, which no yearly rule covers.
const MOONS: [(&str, MoonPhase); 4] = [
    ("every full moon", MoonPhase::Full),
    ("every new moon", MoonPhase::New),
    ("every first quarter moon", MoonPhase::FirstQuarter),
    ("every last quarter moon", MoonPhase::LastQuarter),
];

/// Longer texts are notes, not events.
const LONGEST: usize = 500;

/// Never fails on what was typed: whatever is not understood stays in the title.
pub fn read_event(typed: &ReadText, people: &[KnownPerson]) -> Result<EventDraft> {
    let zone = time_zone(&typed.time_zone)?;
    let today = typed.now.date();
    let text: String = typed.text.chars().take(LONGEST).collect();

    // The same length in spaces, so that positions in the text stay right.
    let moon = MOONS.iter().find_map(|(phrase, phase)| {
        let start = text.to_ascii_lowercase().find(phrase)?;
        Some((start..start + phrase.len(), *phase))
    });
    let mut rest = text.clone();
    if let Some((range, _)) = &moon {
        rest.replace_range(range.clone(), &" ".repeat(range.len()));
    }

    let (mentions, mentioned) = mentions(&rest, people);
    let reader = Reader::new(Options::new(Locale::Uk))
        .with_calendar(Calendar { named_days: named_days(today, &zone), ..Calendar::default() })
        .with_named_dates(birthdays(people));
    // Something without a time is at the next full hour, which is what most calendars suggest.
    let next_hour = typed.now.date().at(typed.now.hour(), 0, 0, 0).saturating_add(1.hour());
    let mut context = EventContext::new(to_day(today), to_time(next_hour.time()));
    context.fallback_day = to_day(next_hour.date());
    context.mentions = mentions;
    let moved = offset_before_each(&rest, &reader);
    if let Some((range, _)) = &moved {
        rest.replace_range(range.clone(), &" ".repeat(range.len()));
    }
    let found = reader.event(&rest, &context);

    let (first, last) = (from_day(found.start_day), from_day(found.end_day));
    let all_day = !found.read.time && found.read.meal.is_none() && (found.read.day || moon.is_some());
    let when = match (found.start_time, found.end_time) {
        (Some(start), end) if !all_day => {
            let start = first.to_datetime(from_time(start));
            let end = end.map_or(start.saturating_add(1.hour()), |end| last.to_datetime(from_time(end)));
            When::Times { start, end: end.max(start), time_zone: typed.time_zone.clone(), end_time_zone: None }
        }
        _ => When::Days { first, last: last.max(first).max(end_of_feast(&rest, first, &zone)) },
    };

    let repeat = match &moon {
        Some((_, phase)) => {
            let anchor = Anchor::Moon { phase: *phase, from: None, time_zone: None };
            Some(Repeat::Days { days: DayRule { anchor, shifts: vec![] }, until: None })
        }
        None => found.repeat.as_ref().and_then(|found| {
            let mut rule = found.repeat.rule.clone();
            rule.offset = moved.as_ref().map(|(_, offset)| *offset).or(rule.offset);
            to_repeat(&rule)
        }),
    };
    // The day itself was read, but what repeats is some time before it, which can come sooner.
    let when = if moved.is_some() && repeat.is_some() { starting(&when, today) } else { when };
    // A repeat that cannot be worked out is not offered. The person can still set one by hand.
    let (when, repeat) = match repeat.map(|repeat| tidy_rule(&when, &repeat, &zone)) {
        Some(Ok((when, repeat))) => (when, Some(repeat)),
        _ => (when, None),
    };

    let mut words: Vec<TextPart> = found
        .words
        .iter()
        .map(|word| TextPart { start: word.start, end: word.end, meaning: meaning(word.role) })
        .collect();
    for range in moon.map(|(range, _)| range).into_iter().chain(moved.map(|(range, _)| range)) {
        words.push(TextPart { start: range.start, end: range.end, meaning: Meaning::Repeat });
    }
    words.sort_by_key(|word| word.start);
    let people = found.mentioned.iter().filter_map(|index| mentioned.get(*index).copied()).collect();
    Ok(EventDraft {
        title: found.title.split_whitespace().collect::<Vec<_>>().join(" "),
        repeats: repeat.as_ref().map(|repeat| describe(&when, repeat)),
        when,
        repeat,
        location: found.location.clone().unwrap_or_default(),
        people,
        words,
    })
}

/// Finds `a week before each` in `Order flowers a week before each Mother's Day`.
fn offset_before_each(text: &str, reader: &Reader) -> Option<(Range<usize>, Offset)> {
    let lower = text.to_ascii_lowercase();
    let at = ["before", "after"].iter().find_map(|word| {
        let each = [" each ", " every "].iter().find_map(|each| lower.find(&format!(" {word}{each}")))?;
        Some(each + 1 + word.len())
    })?;
    // The longest of the last few words that makes sense: "3 days before" and not only "days before".
    let starts = text[..at].match_indices(' ').map(|(space, _)| space + 1).chain([0]);
    let mut starts: Vec<usize> = starts.collect();
    starts.sort_unstable();
    let from = starts.len().saturating_sub(4);
    starts[from..].iter().find_map(|start| Some((*start..at, reader.offset(&text[*start..at])?)))
}

/// The same event on another day.
fn starting(when: &When, day: Date) -> When {
    let mut when = when.clone();
    match &mut when {
        When::Days { first, last } => (*first, *last) = (day, day.saturating_add(*last - *first)),
        When::Times { start, end, .. } => {
            let moved = day.to_datetime(start.time());
            (*start, *end) = (moved, moved.saturating_add(*end - *start));
        }
    }
    when
}

/// Ramadan is not only its first day.
fn end_of_feast(text: &str, first: Date, zone: &jiff::tz::TimeZone) -> Date {
    let lower = text.to_lowercase();
    let feast = catalogue::all().iter().find(|special| {
        special.days > 1
            && special.names.iter().any(|name| lower.contains(&name.to_lowercase()))
            && !rule_days(&special.rule, first, first.saturating_add(1.day()), zone).is_empty()
    });
    feast.map_or(first, |feast| first.saturating_add(i32::from(feast.days - 1).days()))
}

fn meaning(role: WordRole) -> Meaning {
    match role {
        WordRole::Mention(_) => Meaning::Person,
        WordRole::Day | WordRole::Time | WordRole::Length | WordRole::TimeZone => Meaning::When,
        WordRole::Repeat => Meaning::Repeat,
        WordRole::Place => Meaning::Place,
        _ => Meaning::Title,
    }
}

/// People whose full name or first name is in the text. A first name two people share means neither of them.
fn mentions(text: &str, people: &[KnownPerson]) -> (Vec<Mention>, Vec<Uuid>) {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '-').collect();
    let first_name = |person: &KnownPerson| person.name.split_whitespace().next().unwrap_or_default().to_lowercase();
    let mut found: Vec<(usize, Mention, Uuid)> = Vec::new();
    for person in people {
        let full = person.name.to_lowercase();
        let first = first_name(person);
        let shared = people.iter().filter(|other| first_name(other) == first).count() > 1;
        let written = if full.contains(' ') && lower.contains(&full) {
            full
        } else if !shared && !first.is_empty() && words.contains(&first.as_str()) {
            first
        } else {
            continue;
        };
        let Some(at) = lower.find(&written) else { continue };
        // Lower case can have another length in a few languages. Then the name is only part of the title.
        let Some(original) = text.get(at..at + written.len()).filter(|part| part.to_lowercase() == written) else {
            continue;
        };
        // "Emma's birthday" is a day and not a person to invite.
        let after = &lower[at + written.len()..];
        if ["'s birthday", "\u{2019}s birthday", "'s bday"].iter().any(|word| after.starts_with(word)) {
            continue;
        }
        found.push((at, Mention::new(original, original), person.id));
    }
    found.sort_by_key(|(at, ..)| *at);
    found.into_iter().map(|(_, mention, id)| (mention, id)).unzip()
}

fn birthdays(people: &[KnownPerson]) -> Vec<NamedDate> {
    let named = people.iter().filter_map(|person| {
        let birthday = person.birthday?;
        let first = person.name.split_whitespace().next()?.to_owned();
        Some(NamedDate {
            names: vec![person.name.clone(), first],
            what: vec!["birthday".into(), "bday".into()],
            month: birthday.month() as u32,
            day: birthday.day() as u32,
            label: Some(format!("{}'s birthday", person.name)),
        })
    });
    named.collect()
}

fn named_days(today: Date, zone: &jiff::tz::TimeZone) -> Vec<NamedDay> {
    let (from, to) = (today.saturating_sub(1.year()), today.saturating_add(3.years()));
    let mut named = Vec::new();
    for special in catalogue::all() {
        for found in rule_days(&special.rule, from, to, zone) {
            let last = found.day.saturating_add(i32::from(special.days - 1).days());
            named.push(NamedDay::lasting(to_day(found.day), to_day(last), special.names.iter().copied()));
        }
    }
    named
}

/// Turns what was read into the form events are stored in. Nothing if there is no such form.
fn to_repeat(rule: &say_when::Rule) -> Option<Repeat> {
    let Some(name) = &rule.on else {
        if rule.offset.is_some() {
            return None;
        }
        let mut plain = rule.clone();
        plain.skips_days_off = false;
        return Some(Repeat::Rule { rule: plain.to_string() });
    };
    // Every other Easter is not something people do.
    if rule.interval > 1 || rule.count.is_some() {
        return None;
    }
    let mut days = match catalogue::by_name(name) {
        Some(special) => special.rule.clone(),
        None => {
            // One of the few days the reader knows by itself. All of them are on the same date every year.
            let mut fixed = rule.clone();
            (fixed.offset, fixed.until) = (None, None);
            let reader = Reader::new(Options::new(Locale::Uk));
            let repeat = say_when::Repeat::schedule(fixed, to_day(date(2023, 1, 1)));
            let day = from_day(*reader.next_days(&repeat, to_day(date(2023, 1, 1)), 1).first()?);
            DayRule { anchor: Anchor::Date { month: day.month(), day: day.day() }, shifts: vec![] }
        }
    };
    if let Some(offset) = &rule.offset {
        let weekday = |weekday, before| Shift::Weekday { weekday, before, strictly: true };
        match offset.shift {
            Moved::By { count, unit: OffsetUnit::Day } => {
                days.shifts.push(Shift::Days { days: count.try_into().ok()? })
            }
            Moved::By { count, unit: OffsetUnit::Week } => {
                days.shifts.push(Shift::Days { days: i32::try_from(count).ok()?.checked_mul(7)? });
            }
            Moved::Weekday { weekday: day, before } => days.shifts.push(weekday(from_weekday(day), before)),
            Moved::Weekend { before: false } => days.shifts.push(weekday(Weekday::Saturday, false)),
            Moved::Weekend { before: true } => {
                // The whole weekend has to be over, so a Sunday belongs to its own weekend.
                days.shifts.push(weekday(Weekday::Sunday, true));
                days.shifts.push(Shift::Days { days: -1 });
            }
            _ => return None,
        }
    }
    Some(Repeat::Days { days, until: rule.until.map(from_day) })
}

fn from_weekday(day: say_when::Weekday) -> Weekday {
    Weekday::from_monday_zero_offset(day.from_monday() as i8).unwrap_or(Weekday::Monday)
}

fn to_day(day: Date) -> Day {
    let known = Day::new(day.year().into(), day.month() as u32, day.day() as u32);
    known.unwrap_or_else(|| Day::new(1970, 1, 1).expect("the first day of 1970 exists"))
}

fn from_day(day: Day) -> Date {
    let (year, month, day) = day.ymd();
    Date::new(year as i16, month as i8, day as i8).unwrap_or_default()
}

fn to_time(time: Time) -> say_when::Time {
    say_when::Time::from_minutes(i64::from(time.hour()) * 60 + i64::from(time.minute()))
}

fn from_time(time: say_when::Time) -> Time {
    Time::constant(time.hour() as i8, time.minute() as i8, 0, 0)
}
