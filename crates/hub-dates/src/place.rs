//! Finds where an event is.
//!
//! The reader takes a place to be everything after `at` until something it reads as a time, so small words such as
//! `from` or `during` end up in it, and a place between two days keeps it from seeing that they belong together. The
//! place is therefore found here, and taken out of the text before the reader looks for the time.

use std::{ops::Range, sync::LazyLock};

use regex::Regex;
use say_when::{ReadWord, WordRole};

use crate::rewrite::{MONTH, Piece, Rewritten, WEEKDAY};

/// Where the place is in the text, and the word before it.
pub(crate) struct Place {
    pub whole: Range<usize>,
    pub name: Range<usize>,
}

/// Words that something is done to and not at.
pub(crate) fn without_other_uses_of_at(text: &mut Rewritten) {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        let pattern = r"(?i)\b(?:looks?|looking|glance|stare|laugh|smile|shout|yell|aim|throw|good|better) (at)\b";
        Regex::new(pattern).expect("a valid pattern")
    });
    text.replace_all(&PATTERN, |found| {
        let (whole, at) = (found.get(0)?.range(), found.get(1)?.range());
        // Any word that the reader makes nothing of.
        Some(vec![Piece::Kept(whole.start..at.start), Piece::new("upon", at)])
    });
}

/// Finds the place with the help of what the reader made of the words.
pub(crate) fn find(text: &str, words: &[ReadWord]) -> Option<Place> {
    let is = |word: &ReadWord, known: &[&str]| known.contains(&plain(&text[word.start..word.end]).as_str());
    let at = words.windows(2).position(|pair| {
        let place = pair[0].role == WordRole::Place
            || (pair[0].role == WordRole::Title && matches!(pair[1].role, WordRole::Mention(_)));
        place && is(&pair[0], &["at", "@"])
    })?;
    let first = at + 1;
    // A place can be called after a day: "at the Friday Club".
    let named = if is(&words[first], &["the"]) { first + 2 } else { first + 1 };
    let mut end = (named..words.len())
        .find(|&index| {
            let word = &words[index];
            is_when(word.role) || is(word, &["with"]) || STARTS_TIME.is_match(&text[word.start..])
        })
        .unwrap_or(words.len());
    // What leads to a time belongs to it. Something else can be called "Over the Rainbow".
    while end > named.min(words.len()) && words.get(end).is_some_and(|next| is_when(next.role)) {
        if !is(&words[end - 1], &LEADS) {
            break;
        }
        end -= 1;
    }
    let trimmed = text[words[first].start..words[end - 1].end].trim_end_matches([',', ';', ':', '-', '–', ' ']);
    let name = words[first].start..words[first].start + trimmed.len();
    (!name.is_empty()).then_some(Place { whole: words[at].start..words[end - 1].end, name })
}

fn plain(word: &str) -> String {
    word.trim_end_matches([',', '.', ';', ':', '!', '?']).to_lowercase()
}

fn is_when(role: WordRole) -> bool {
    use WordRole::*;
    matches!(role, Day | Time | Length | Repeat | TimeZone)
}

/// Words that say how what comes after them is meant when it is a time.
const LEADS: [&str; 27] = [
    "on",
    "at",
    "from",
    "to",
    "until",
    "till",
    "til",
    "between",
    "by",
    "before",
    "after",
    "around",
    "about",
    "in",
    "during",
    "over",
    "for",
    "starting",
    "beginning",
    "since",
    "through",
    "within",
    "the",
    "all",
    "of",
    "and",
    "",
];

/// The beginning of something about time, whether the reader understands all of it or not.
static STARTS_TIME: LazyLock<Regex> = LazyLock::new(|| {
    let weekday = r"(?:mon|tues|wednes|thurs|fri|satur|sun)days?";
    let date =
        format!(r"(?:\d{{1,2}}(?:st|nd|rd|th|\.)? {MONTH}|{MONTH} \d{{1,2}}|\d{{4}}-\d\d-\d\d|\d{{1,2}}/\d{{1,2}})");
    let clock = r"(?:\d{1,2}[:.]\d\d|\d{1,2} ?[ap]\.?m|noon|midnight|half \d|(?:quarter|five|ten|twenty|twenty-five) (?:past|to) \d)";
    let part = "(?:morning|afternoon|evening|night|weekend|week|month|year|spring|summer|autumn|fall|winter)s?";
    let unit = "(?:minute|min|hour|day|night|weekend|week|month|year)s?";
    let count = r"(?:an?|\d+|half an|two|three|four|five|six|seven|eight|nine|ten)";
    let alone = format!(
        "{date}|{clock}|{weekday}|today|tonight|tomorrow|(?:this|next|every|each|coming) (?:{part}|{WEEKDAY}|{MONTH}|day|other|second|third|last|first|{count}) ?|daily|weekly|monthly|yearly|weekdays|weekends|(?:once|twice|{count} times) (?:an?|per|every) {unit}|all day|{count} {unit} (?:before|after)|the day (?:before|after)|the \\d{{1,2}}(?:st|nd|rd|th)"
    );
    let leads = "(?:on|from|to|until|till|til|between|by|before|after|around|about|in|during|over|starting|beginning|since|through|within|at|and|early|late)";
    let numbered = "(?:on|from|until|till|til|between|by|before|after|around|starting|at)";
    let pattern = format!(
        r"(?i)^(?:(?:{leads} )+(?:the )?(?:{alone}|{part}|{MONTH}|{WEEKDAY})|{numbered} (?:the )?\d{{1,2}}|(?:for|in) {count} {unit}|{alone})\b{{end-half}}"
    );
    Regex::new(&pattern).expect("a valid pattern")
});
