//! Reads events the way people write them, such as `Swimming with Emma every Tuesday at 5pm until June`.

use std::{cmp::Reverse, ops::Range, sync::LazyLock};

use hub_protocol::{
    Audience,
    calendar::{
        Anchor, DayRule, EventDraft, Guest, Meaning, MoonPhase, ReadText, Repeat, Shift, TaskRepeat, TextPart, When,
    },
};
use jiff::{
    ToSpan,
    civil::{Date, DateTime, Time, Weekday, date},
};
use regex::Regex;
use say_when::{
    Calendar, Day, EventContext, Locale, Mention, NamedDate, NamedDay, Offset, OffsetUnit, Options, ReadWord, Reader,
    Shift as Moved, WordRole,
};
use uuid::Uuid;

use crate::{
    Result, begin_rule,
    catalogue::{self, SpecialDay},
    describe, language, next, place,
    rewrite::{Piece, Rewritten},
    rule_days, time_zone,
};

/// Someone who can be mentioned, and whose birthday can be.
#[derive(Debug, Clone)]
pub struct KnownPerson {
    pub id: Uuid,
    pub name: String,
    pub birthday: Option<Date>,
    /// Does not live here. There can be hundreds of them, so their first name alone says little: `with May` is one of
    /// them, and `in May` is not.
    pub is_contact: bool,
}

/// Phrases for things that happen many times a year, which no yearly rule covers.
const MOONS: [(&str, MoonPhase); 4] = [
    ("full moon", MoonPhase::Full),
    ("new moon", MoonPhase::New),
    ("first quarter moon", MoonPhase::FirstQuarter),
    ("last quarter moon", MoonPhase::LastQuarter),
];

/// Longer texts are notes, not events.
const LONGEST: usize = 500;

/// Never fails on what was typed: whatever is not understood stays in the title.
pub fn read_event(typed: &ReadText, people: &[KnownPerson]) -> Result<EventDraft> {
    read_event_on(None, typed, people)
}

/// The same for somebody who has chosen a day already, such as in a calendar. It is on that one unless the text says
/// another.
pub fn read_event_on(day: Option<Date>, typed: &ReadText, people: &[KnownPerson]) -> Result<EventDraft> {
    let zone = time_zone(&typed.time_zone)?;
    let today = typed.now.date();
    let text: String = typed.text.chars().take(LONGEST).collect();

    let mut rest = Rewritten::new(&text);
    rest.read_dates_in_figures();
    language::translate(&mut rest, &names(people, &text));
    if typed.clock_24 {
        rest.use_24_hours();
    }
    rest.read_weeks(today);
    let special = catalogue::mentioned(rest.text());
    rest.simplify(&special);
    // What the reader does not know is read here and taken out of the text.
    let reader = Reader::new(Options::new(Locale::Uk))
        .with_calendar(Calendar { named_days: named_days(&special, today, &zone), ..Calendar::default() })
        .with_named_dates(birthdays(people));
    without_brackets(&mut rest, &reader, today);
    place::without_other_uses_of_at(&mut rest);
    let moved = offset_before_each(rest.text(), &reader).map(|(range, offset)| (rest.replace(range, ""), offset));
    let moon = MOONS.iter().find_map(|(phrase, phase)| {
        let text = rest.text().to_ascii_lowercase();
        let (start, each) = ["every", "each"].iter().find_map(|each| {
            let each = format!("{each} {phrase}");
            Some((text.find(&each)?, each.len()))
        })?;
        // Read as every day, so that a time and an end are understood as well.
        Some((rest.replace(start..start + each, "every day"), *phase))
    });
    let from_now = from_now(rest.text()).map(|(range, minutes)| {
        let start = typed.now.saturating_add(minutes.minutes());
        (rest.replace(range, ""), start)
    });

    let (mentions, mentioned) = mentions(rest.text(), people);
    // Something without a time is at the next full hour, which is what most calendars suggest.
    let next_hour = today.at(typed.now.hour(), 0, 0, 0).saturating_add(1.hour());
    let suggested = from_now.as_ref().map(|(_, start)| *start);
    let mut context = EventContext::new(to_day(today), to_time(suggested.unwrap_or(next_hour).time()));
    context.fallback_day = to_day(suggested.map(DateTime::date).or(day).unwrap_or(today));
    context.mentions = mentions;
    let mut found = reader.event(rest.text(), &context);
    let invited = found.mentioned.iter().filter_map(|index| mentioned.get(*index).copied());
    let (guests, invited): (Vec<_>, Vec<_>) = invited.partition(|person| person.is_contact);
    let place = place::find(rest.text(), &found.words).map(|place| {
        let name = text[rest.original(place.name)].to_owned();
        (rest.replace(place.whole, ""), name)
    });
    if place.is_some() {
        // Without the place, nothing stands between the words that say when.
        context.mentions = self::mentions(rest.text(), people).0;
        found = reader.event(rest.text(), &context);
    }

    let (first, last) = (from_day(found.start_day), from_day(found.end_day));
    // A part of the day, such as the morning, is a time as well.
    let timed = found.read.time
        || found.read.meal.is_some()
        || from_now.is_some()
        || found.words.iter().any(|word| word.role == WordRole::Time);
    let all_day = !timed && (found.read.day || found.repeat.is_some() || moon.is_some());
    let when = match (found.start_time, found.end_time) {
        (Some(start), end) if !all_day => {
            let start = first.to_datetime(from_time(start));
            let end = end.map_or(start.saturating_add(1.hour()), |end| last.to_datetime(from_time(end)));
            let end = end.max(start);
            // A time without a day is the next one that comes, unless it is on right now.
            let is_later = !found.read.day && suggested.is_none() && day.is_none() && end <= typed.now;
            let days = i32::from(is_later).days();
            When::Times {
                start: start.saturating_add(days),
                end: end.saturating_add(days),
                time_zone: typed.time_zone.clone(),
                end_time_zone: None,
            }
        }
        _ => When::Days { first, last: last.max(first).max(end_of_feast(&special, first, &zone)) },
    };

    let repeat = match &moon {
        Some((_, phase)) => {
            let days = DayRule { anchor: Anchor::Moon { phase: *phase, from: None, time_zone: None }, shifts: vec![] };
            let days = match &moved {
                Some((_, offset)) => shifted(days, offset),
                None => Some(days),
            };
            let until = found.repeat.as_ref().and_then(|found| found.repeat.rule.until).map(from_day);
            days.map(|days| Repeat::Days { days, until })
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
    let (when, repeat) = match repeat.map(|repeat| begin_rule(&when, &repeat, &zone)) {
        Some(Ok((when, repeat))) => (not_over(when, &repeat, typed.now, &zone), Some(repeat)),
        _ => (when, None),
    };

    let mut words: Vec<TextPart> =
        found.words.iter().map(|word| part(rest.original(word.start..word.end), meaning(word.role))).collect();
    words.extend(place.iter().map(|(range, _)| part(range.clone(), Meaning::Place)));
    words.extend(moon.map(|(range, _)| part(range, Meaning::Repeat)));
    words.extend(moved.map(|(range, _)| part(range, Meaning::Repeat)));
    words.extend(from_now.map(|(range, _)| part(range, Meaning::When)));
    words.sort_by_key(|word| word.start);
    // Several words that stand for the same part of the original.
    words.dedup_by_key(|word| (word.start, word.end));
    Ok(EventDraft {
        title: title(&text, &rest, &found.words, people),
        repeats: repeat.as_ref().map(|repeat| describe(&when, repeat)),
        when,
        repeat,
        location: place.map(|(_, name)| name).unwrap_or_default(),
        people: invited.into_iter().map(|person| person.id).collect(),
        guests: guests.into_iter().map(guest).collect(),
        calendar: None,
        words,
    })
}

/// Reads a task the way people write it. What sets it apart from an event is that it can be due again some time after it was
/// done: `Clean the filter 3 months after it was last done`.
pub fn read_task(typed: &ReadText, people: &[KnownPerson]) -> Result<(EventDraft, Option<TaskRepeat>)> {
    let Some((range, rule)) = after_completion(&typed.text) else {
        let draft = read_event(typed, people)?;
        let repeat = draft.repeat.clone().map(|repeat| TaskRepeat { repeat, after_done: false });
        return Ok((draft, repeat));
    };
    // With as much room in its place, all other words stay where they were.
    let mut rest = typed.clone();
    rest.text.replace_range(range.clone(), &" ".repeat(range.len()));
    let mut draft = read_event(&rest, people)?;
    draft.repeat = None;
    draft.repeats = None;
    // An event without a time gets the next hour.
    if !draft.words.iter().any(|word| word.meaning == Meaning::When) {
        draft.when = When::Days { first: typed.now.date(), last: typed.now.date() };
    }
    draft.words.push(part(range, Meaning::Repeat));
    draft.words.sort_by_key(|word| word.start);
    Ok((draft, Some(TaskRepeat { repeat: Repeat::Rule { rule }, after_done: true })))
}

/// Finds `3 months after completion` or `every week after it was done`, in English and Norwegian.
fn after_completion(text: &str) -> Option<(Range<usize>, String)> {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        let numbers = format!("{}|{}|an?|en|ei|ett|et", NUMBERS.join("|"), NORWEGIAN_NUMBERS.join("|"));
        let units = "days?|weeks?|months?|years?|dag(?:er|ar)?|uker?|veker?|måned(?:er)?|månad(?:er|ar)?|mnd|år";
        let who = "it|this|that|I|we|they|someone|somebody|you|den|det|dette|jeg|vi|du|noen|man";
        let done = "done|completed?|finish(?:ed)?|did|gjort|gjorde|gjør|ferdig|fullført|utført";
        let after = format!(
            r"completion|completing it|finishing it|doing it|fullføring|(?:(?:at|{who}|last|sist|being|is|was|has|have|been|got|er|ble|vart|var|har|blir|[a-z]+['\u{{2019}}](?:s|ve))\s+){{1,5}}(?:{done})(?:\s+(?:it|den|det|last|sist))*"
        );
        let pattern = format!(
            r"(?i)\b(?:(?:every|each|hver|hvert|kvar|kvart)\s+)?(?:(\d{{1,3}}|{numbers})\s+)?({units})\s+(?:after|etter)\s+(?:{after})\b"
        );
        Regex::new(&pattern).expect("a valid pattern")
    });
    let found = PATTERN.captures(text)?;
    let count = match found.get(1).map(|count| count.as_str().to_lowercase()) {
        None => 1,
        Some(count) => {
            let named = |names: &[&str]| names.iter().position(|known| *known == count).map(|at| at as u32 + 2);
            let named = named(&NUMBERS).or_else(|| named(&NORWEGIAN_NUMBERS));
            named.or_else(|| count.parse().ok()).unwrap_or(1)
        }
    };
    let unit = match found[2].to_lowercase().chars().next()? {
        'd' => "DAILY",
        'w' | 'u' | 'v' => "WEEKLY",
        'm' => "MONTHLY",
        _ => "YEARLY",
    };
    let every = if count > 1 { format!(";INTERVAL={count}") } else { String::new() };
    (count > 0).then(|| (found.get(0).map_or(0..0, |whole| whole.range()), format!("FREQ={unit}{every}")))
}

const NORWEGIAN_NUMBERS: [&str; 11] = ["to", "tre", "fire", "fem", "seks", "sju", "åtte", "ni", "ti", "elleve", "tolv"];

/// Who can see the contact is for whoever knows that to say.
fn guest(person: &KnownPerson) -> Guest {
    Guest::new(person.id, person.name.clone(), Audience::Private)
}

fn part(range: Range<usize>, meaning: Meaning) -> TextPart {
    TextPart { start: range.start, end: range.end, meaning }
}

/// Finds `in 20 minutes` or `in an hour`.
fn from_now(text: &str) -> Option<(Range<usize>, i64)> {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        let numbers = format!("{}|half an|an?", NUMBERS.join("|"));
        let pattern = format!(r"(?i)\bin (\d{{1,3}}|{numbers}) ?(minutes?|mins?|hours?|hrs?|h)\b");
        Regex::new(&pattern).expect("a valid pattern")
    });
    let found = PATTERN.captures(text)?;
    let range = found.get(0)?.range();
    let hour = found[2].to_ascii_lowercase().starts_with('h');
    let count = found[1].to_ascii_lowercase();
    let minutes = match count.as_str() {
        "half an" => return hour.then_some((range, 30)),
        "a" | "an" => 1,
        number => match NUMBERS.iter().position(|known| *known == number) {
            Some(index) => index as i64 + 2,
            None => number.parse().ok()?,
        },
    };
    Some((range, if hour { minutes * 60 } else { minutes }))
}

const NUMBERS: [&str; 11] =
    ["two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];

/// Something that repeats starts with the first time that is still to come.
fn not_over(when: When, repeat: &Repeat, now: DateTime, zone: &jiff::tz::TimeZone) -> When {
    let over = |when: &When| matches!(when, When::Times { start, .. } if *start < now);
    if !over(&when) {
        return when;
    }
    let later = next(&when, repeat, 30, zone).unwrap_or_default().into_iter().map(|found| found.when);
    later.into_iter().find(|when| !over(when)).unwrap_or(when)
}

/// What is left of the text as it was written, and the name of a day if it describes the event: a `New Year's Eve party`
/// is not only a party, but `Party on New Year's Eve` is.
fn title(text: &str, rest: &Rewritten, words: &[ReadWord], people: &[KnownPerson]) -> String {
    // Another place than the first one is part of the title.
    let is_title = |role| matches!(role, WordRole::Title | WordRole::Mention(_) | WordRole::Place);
    let mut kept: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for run in words.chunk_by(|a, b| a.role == b.role) {
        at += run.len();
        let whole = run[0].start..run[run.len() - 1].end;
        let describes = words.get(at).is_some_and(|word| is_title(word.role));
        if is_title(run[0].role) {
            kept.extend(run.iter().map(|word| rest.original(word.start..word.end)));
        } else if run[0].role == WordRole::Day && describes && is_name_of_day(&rest.text()[whole.clone()], people) {
            kept.push(rest.original(whole));
        }
    }
    // With nothing else, the day is what it is about: `Christmas at grandma's`.
    if kept.is_empty() {
        let days = words.chunk_by(|a, b| a.role == b.role).filter(|run| run[0].role == WordRole::Day);
        let mut days = days.map(|run| run[0].start..run[run.len() - 1].end);
        kept.extend(days.find(|day| is_name_of_day(&rest.text()[day.clone()], people)).map(|day| rest.original(day)));
    }
    // Several words that stand for the same part of the original.
    kept.dedup();
    let kept: Vec<&str> = kept.into_iter().flat_map(|range| text[range].split_whitespace()).collect();
    let title = kept.join(" ");
    let title = title.trim_end_matches([' ', ',', ';', ':', '\u{2013}', '-']);
    // "Quarterly review" leaves "review" when the repeat is taken out. It was a sentence, so it starts like one.
    let mut letters = title.chars();
    match letters.next() {
        Some(first) if !text.trim_start().starts_with(char::is_lowercase) => {
            first.to_uppercase().chain(letters).collect()
        }
        _ => title.into(),
    }
}

fn is_name_of_day(text: &str, people: &[KnownPerson]) -> bool {
    let text = text.to_lowercase().replace('\u{2019}', "'");
    let text = text.strip_prefix("on ").unwrap_or(&text);
    let birthday = text.strip_suffix("'s birthday").is_some_and(|who| {
        people.iter().any(|person| {
            let name = person.name.to_lowercase();
            name == who || name.split_whitespace().next() == Some(who)
        })
    });
    birthday || catalogue::by_name(text).is_some()
}

/// "Camping (Friday to Sunday)" says when as much as "Camping, Friday to Sunday".
fn without_brackets(text: &mut Rewritten, reader: &Reader, today: Date) {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^()]+)\)").expect("a valid pattern"));
    text.replace_all(&PATTERN, |found| {
        let inside = found.get(1)?;
        reader.when(inside.as_str(), to_day(today))?;
        Some(vec![Piece::Kept(inside.range())])
    });
}

/// Every part of the names people have, in lower case. Of contacts only what is written in the text just like that: one of
/// so many can be called like a day or a month.
fn names(people: &[KnownPerson], text: &str) -> Vec<String> {
    let parts = people.iter().flat_map(|person| person.name.split_whitespace().map(|part| (part, person.is_contact)));
    parts.filter(|(part, is_contact)| !is_contact || text.contains(part)).map(|(part, _)| part.to_lowercase()).collect()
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
fn end_of_feast(special: &[&SpecialDay], first: Date, zone: &jiff::tz::TimeZone) -> Date {
    let feast = special.iter().find(|special| {
        special.days > 1 && !rule_days(&special.rule, first, first.saturating_add(1.day()), zone).is_empty()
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

fn is_in_word(sign: char) -> bool {
    sign.is_alphanumeric() || sign == '-'
}

/// Where these words are in a text, and not only a part of longer ones.
fn places_of(words: &str, text: &str) -> Vec<usize> {
    let is_whole = |at: &usize| {
        let (before, after) = (&text[..*at], &text[*at + words.len()..]);
        !before.ends_with(is_in_word) && !after.starts_with(is_in_word)
    };
    if words.is_empty() { vec![] } else { text.match_indices(words).map(|(at, _)| at).filter(is_whole).collect() }
}

/// Whether the next name is somebody to do it with, as after `lunch with Emma, Leo and`.
fn is_with(before: &str, names: &[String]) -> bool {
    let mut words = before.rsplit(|sign| !is_in_word(sign)).filter(|word| !word.is_empty());
    words.find(|word| *word != "and" && !names.iter().any(|name| name == word)) == Some("with")
}

/// People whose full name or first name is in the text. A first name two people share means neither of them, but those who
/// live here come before contacts.
fn mentions<'a>(text: &str, people: &'a [KnownPerson]) -> (Vec<Mention>, Vec<&'a KnownPerson>) {
    let lower = text.to_lowercase();
    let first_name = |person: &KnownPerson| person.name.split_whitespace().next().unwrap_or_default().to_lowercase();
    let names = names(people, text);
    let mut found: Vec<(Range<usize>, Mention, &KnownPerson)> = Vec::new();
    for person in people {
        let full = person.name.to_lowercase();
        let first = first_name(person);
        let shares = |other: &&KnownPerson| (!other.is_contact || person.is_contact) && first_name(other) == first;
        let shared = people.iter().filter(shares).count() > 1;
        let written_out = places_of(&full, &lower);
        // A company with its full name is where something is, and not who comes.
        let written_out = written_out.into_iter().find(|at| !(person.is_contact && lower[..*at].ends_with("at ")));
        let (at, written) = match written_out.filter(|_| full.contains(' ')) {
            Some(at) => (at, full),
            None if shared => continue,
            None => {
                let is_meant = |at: &usize| !person.is_contact || is_with(&lower[..*at], &names);
                let Some(at) = places_of(&first, &lower).into_iter().find(is_meant) else { continue };
                (at, first)
            }
        };
        // Lower case can have another length in a few languages. Then the name is only part of the title.
        let Some(original) = text.get(at..at + written.len()).filter(|part| part.to_lowercase() == written) else {
            continue;
        };
        // "Emma's birthday" is a day and not a person to invite.
        let after = &lower[at + written.len()..];
        if ["'s birthday", "\u{2019}s birthday", "'s bday"].iter().any(|word| after.starts_with(word)) {
            continue;
        }
        found.push((at..at + written.len(), Mention::new(original, original), person));
    }
    // "Emma Berg" is not also the Emma who lives here.
    found.sort_by_key(|(at, ..)| (at.start, Reverse(at.end)));
    found.dedup_by(|(next, ..), (longer, ..)| next.end <= longer.end && next.len() < longer.len());
    found.into_iter().map(|(_, mention, person)| (mention, person)).unzip()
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

fn named_days(special: &[&SpecialDay], today: Date, zone: &jiff::tz::TimeZone) -> Vec<NamedDay> {
    let mut named = Vec::new();
    for special in special {
        // A moon phase means the coming one. Of yearly ones, the last one can be meant too.
        let often = matches!(special.rule.anchor, Anchor::Moon { from: None, .. });
        let (from, to, most) = if often {
            (today, today.saturating_add(2.months()), 1)
        } else {
            (today.saturating_sub(1.year()), today.saturating_add(3.years()), usize::MAX)
        };
        for found in rule_days(&special.rule, from, to, zone).into_iter().take(most) {
            let last = found.day.saturating_add(i32::from(special.days - 1).days());
            named.push(NamedDay::lasting(to_day(found.day), to_day(last), special.names.iter().copied()));
        }
    }
    named
}

/// Turns what was read into the form events are stored in. Nothing if there is no such form.
fn to_repeat(rule: &say_when::Rule) -> Option<Repeat> {
    let Some(name) = &rule.on else {
        if let Some(offset) = &rule.offset {
            // Days with a fixed date, such as Halloween, come as that date.
            let (Some(month), &[day], 1, None) = (rule.by_month, &rule.by_month_day[..], rule.interval, rule.count)
            else {
                return None;
            };
            let anchor = Anchor::Date { month: month as i8, day: day as i8 };
            let days = shifted(DayRule { anchor, shifts: vec![] }, offset)?;
            return Some(Repeat::Days { days, until: rule.until.map(from_day) });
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
        days = shifted(days, offset)?;
    }
    Some(Repeat::Days { days, until: rule.until.map(from_day) })
}

fn shifted(mut days: DayRule, offset: &Offset) -> Option<DayRule> {
    let weekday = |weekday, before| Shift::Weekday { weekday, before, strictly: true };
    match offset.shift {
        Moved::By { count, unit: OffsetUnit::Day } => days.shifts.push(Shift::Days { days: count.try_into().ok()? }),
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
    Some(days)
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
