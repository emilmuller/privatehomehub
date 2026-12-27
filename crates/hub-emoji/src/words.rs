//! Finding emoji by words, and guessing one from the name of something. The words come from Unicode, which has them in many
//! languages, and `common.txt` adds what families put in a calendar.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use emojis::{Emoji, Group};
use parking_lot::Mutex;

use crate::{find, has_picture, unpack};

macro_rules! languages {
    ($($name:literal)*) => {
        const PACKED: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../data/words/", $name, ".txt.zst")))),*];
    };
}

languages! {
    "af" "ar" "az" "bg" "bn" "ca" "cs" "cy" "da" "de" "el" "en" "en-001" "es" "et" "eu" "fa" "fi" "fil" "fr" "ga" "he" "hi"
    "hr" "hu" "hy" "id" "is" "it" "ja" "ka" "kk" "ko" "lt" "lv" "mk" "mn" "ms" "nl" "no" "pl" "pt" "pt-PT" "ro" "ru" "sk"
    "sl" "sq" "sr" "sv" "sw" "ta" "te" "th" "tr" "uk" "ur" "vi" "zh" "zh-Hant"
}

/// What an emoji is called and found by, in one language.
struct Known {
    emoji: &'static Emoji,
    name: String,
    words: Vec<String>,
}

struct Language {
    known: Vec<Known>,
    /// How many emoji share a word. One that many have says little.
    used: HashMap<String, usize>,
}

/// The languages somebody writes in, the most likely first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Languages(Vec<&'static str>);

impl Languages {
    /// `locale` is what the system says, such as `nb-NO`, and `time_zone` such as `Europe/Oslo`. English is always among
    /// them, because so many use it.
    pub fn of(locale: &str, time_zone: Option<&str>) -> Self {
        let locale = locale.replace('_', "-");
        let mut parts = locale.split('-');
        let language = parts.next().unwrap_or_default().to_lowercase();
        let rest: Vec<_> = parts.collect();
        let mut found = Vec::new();
        let mut add =
            |name: &str| found.extend(PACKED.iter().find(|(known, _)| *known == name).map(|(known, _)| *known));
        match language.as_str() {
            "nb" | "nn" => add("no"),
            "iw" => add("he"),
            "in" => add("id"),
            "tl" => add("fil"),
            "zh" if rest.iter().any(|part| ["Hant", "TW", "HK", "MO"].contains(part)) => add("zh-Hant"),
            "pt" if rest.iter().any(|part| *part != "BR") => add("pt-PT"),
            "en" => {}
            other => add(other),
        }
        // Football is another game in America. Many computers elsewhere are set to American English, so where they are
        // says more.
        let is_american = match time_zone {
            Some(zone) => zone.starts_with("America/") || zone.starts_with("US/") || zone == "Pacific/Honolulu",
            None => rest.iter().any(|part| ["US", "CA"].contains(part)),
        };
        if !is_american {
            add("en-001");
        }
        add("en");
        Self(found)
    }

    fn known(&self) -> impl Iterator<Item = &'static Language> {
        self.0.iter().filter_map(|name| language(name))
    }
}

/// Reads a language when it is needed for the first time.
fn language(name: &'static str) -> Option<&'static Language> {
    static READ: LazyLock<Mutex<HashMap<&'static str, &'static Language>>> = LazyLock::new(Mutex::default);
    let mut read = READ.lock();
    if let Some(language) = read.get(name) {
        return Some(language);
    }
    let packed = PACKED.iter().find(|(known, _)| *known == name)?.1;
    let known: Vec<Known> = unpack(packed)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let emoji = find(parts.next()?).filter(|emoji| has_picture(emoji))?;
            let name = parts.next()?.to_lowercase();
            Some(Known { emoji, name, words: parts.map(str::to_lowercase).collect() })
        })
        .collect();
    let mut used = HashMap::new();
    for word in known.iter().flat_map(|known| known.words.iter().chain([&known.name]).collect::<HashSet<_>>()) {
        *used.entry(word.clone()).or_default() += 1;
    }
    let language: &'static Language = Box::leak(Box::new(Language { known, used }));
    read.insert(name, language);
    Some(language)
}

static COMMON: LazyLock<Vec<(&'static Emoji, Vec<&'static str>)>> = LazyLock::new(|| {
    let lines = include_str!("../data/common.txt").lines();
    lines
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(e, words)| Some((find(e)?, words.split('|').collect())))
        .collect()
});

/// Everything that fits these words, the best first.
pub fn search(words: &str, languages: &Languages) -> Vec<&'static Emoji> {
    let words = words.trim().to_lowercase();
    if words.is_empty() {
        return Vec::new();
    }
    let everywhere = Languages(PACKED.iter().map(|(name, _)| *name).collect());
    let found = search_in(&words, languages);
    if found.is_empty() { search_in(&words, &everywhere) } else { found }
}

fn search_in(words: &str, languages: &Languages) -> Vec<&'static Emoji> {
    /// Lower is better.
    fn place(text: &str, wanted: &str) -> Option<u8> {
        if text == wanted {
            return Some(0);
        }
        let mut starts = text.match_indices(wanted).map(|(at, _)| at);
        let at = starts.find(|at| starts_word(text, *at));
        match at {
            Some(0) => Some(1),
            Some(_) => Some(2),
            None if text.contains(wanted) => Some(4),
            None => None,
        }
    }
    let mut best: HashMap<&'static str, (u8, &'static Emoji)> = HashMap::new();
    let mut add = |emoji: &'static Emoji, place: u8| {
        let known = best.entry(emoji.as_str()).or_insert((place, emoji));
        known.0 = known.0.min(place);
    };
    if words.chars().count() > 1 {
        for (emoji, common) in COMMON.iter() {
            if let Some(place) = common.iter().filter_map(|known| place(known, words)).min().filter(|place| *place < 2)
            {
                add(emoji, place);
            }
        }
    }
    for known in languages.known().flat_map(|language| &language.known) {
        // Every word has to be there, in any order.
        let places = words.split_whitespace().map(|wanted| {
            let name = place(&known.name, wanted);
            let other = known.words.iter().filter_map(|word| place(word, wanted)).min().map(|place| place + 1);
            name.into_iter().chain(other).min()
        });
        if let Some(place) = places.max_by_key(|place| place.unwrap_or(u8::MAX)).flatten() {
            add(known.emoji, place);
        }
    }
    // People come last, because there are so many of them, for every little thing they do.
    let order = |emoji: &Emoji| {
        let order = ORDER.get(emoji.as_str()).copied().unwrap_or(usize::MAX);
        (!COMMON.iter().any(|(common, _)| common == &emoji), emoji.group() == Group::PeopleAndBody, order)
    };
    let mut best: Vec<_> = best.into_values().collect();
    best.sort_by_key(|(place, emoji)| (*place, order(emoji)));
    best.into_iter().map(|(_, emoji)| emoji).collect()
}

/// The order that Unicode gives them, which puts what belongs together side by side.
static ORDER: LazyLock<HashMap<&'static str, usize>> =
    LazyLock::new(|| emojis::iter().enumerate().map(|(index, emoji)| (emoji.as_str(), index)).collect());

/// Less than this is only a coincidence.
const SURE: f64 = 0.42;

/// What could stand for something with this name, such as a football for `Football practice`. The best comes first, and
/// there is nothing if nothing fits well. `people` are names that say nothing about it, such as a child called Rose.
pub fn suggest(name: &str, people: &[&str], languages: &Languages) -> Vec<&'static Emoji> {
    let mut name = name.to_lowercase();
    for word in people.iter().flat_map(|person| person.split_whitespace()).filter(|word| word.chars().count() > 1) {
        let word = word.to_lowercase();
        let places: Vec<_> = name.match_indices(&word).map(|(at, _)| at).collect();
        for at in places.into_iter().rev() {
            if starts_word(&name, at) && name[at + word.len()..].chars().next().is_none_or(|next| !next.is_alphabetic())
            {
                name.replace_range(at..at + word.len(), &" ".repeat(word.len()));
            }
        }
    }
    let name = name.trim();
    let mut best: HashMap<&'static str, (f64, &'static Emoji)> = HashMap::new();
    let mut add = |emoji: &'static Emoji, score: f64| {
        let known = best.entry(emoji.as_str()).or_insert((0., emoji));
        known.0 = known.0.max(score);
    };
    for (emoji, words) in COMMON.iter() {
        for word in words {
            // More words fit less by accident.
            let more = 0.2 * word.matches(' ').count() as f64;
            add(emoji, (1. + more) * fits(name, word));
        }
    }
    for (index, language) in languages.known().enumerate() {
        let trust = 1. - 0.04 * index as f64;
        for known in language.known.iter().filter(|known| is_plain(known.emoji)) {
            let rare = |word: &str| 1. / (1. + (language.used.get(word).copied().unwrap_or(1) as f64).ln() * 0.35);
            let of_name = fits(name, &known.name);
            // A country is only meant by its whole name.
            let of_words = known.words.iter().filter(|_| known.emoji.group() != Group::Flags);
            let of_words = of_words.map(|word| 0.8 * rare(word) * fits(name, word)).fold(0., f64::max);
            // Short ones are often only words between others.
            let of_part = known.name.split_whitespace().filter(|word| word.chars().count() > 3);
            let of_part = of_part.filter(|_| known.emoji.group() != Group::Flags);
            let of_part = of_part.map(|word| 0.72 * rare(word) * fits(name, word)).fold(0., f64::max);
            let kind = match known.emoji.group() {
                Group::SmileysAndEmotion => 0.6,
                Group::Symbols => 0.75,
                Group::PeopleAndBody => 0.95,
                _ => 1.,
            };
            // What families need in one language they need in the others.
            let usual = if COMMON.iter().any(|(emoji, _)| *emoji == known.emoji) { 1.25 } else { 1. };
            add(known.emoji, trust * kind * usual * of_name.max(of_words).max(of_part));
        }
    }
    let mut best: Vec<_> = best.into_values().filter(|(score, _)| *score >= SURE).collect();
    best.sort_by(|(a, x), (b, y)| b.total_cmp(a).then_with(|| ORDER.get(x.as_str()).cmp(&ORDER.get(y.as_str()))));
    best.into_iter().map(|(_, emoji)| emoji).collect()
}

/// What stands best for something with this English name. The hub asks for the same few names again and again, such as for
/// each day that a list has in the calendar, and going through all emoji takes a moment.
pub fn best(name: &str) -> Option<&'static Emoji> {
    /// More are not worth the memory.
    const MOST: usize = 2000;
    static KNOWN: LazyLock<Mutex<HashMap<String, Option<&'static Emoji>>>> = LazyLock::new(Mutex::default);
    let known = || KNOWN.lock();
    if let Some(emoji) = known().get(name) {
        return *emoji;
    }
    let emoji = suggest(name, &[], &Languages::of("en", None)).first().copied();
    let mut known = known();
    if known.len() >= MOST {
        known.clear();
    }
    known.insert(name.to_owned(), emoji);
    emoji
}

/// Leaves out what is there for a man, for a woman and for neither, and signs of the zodiac, which are names of people.
fn is_plain(emoji: &Emoji) -> bool {
    let is_of_one = emoji.as_str().contains(['♂', '♀', '👨', '👩']);
    let is_zodiac = emoji.as_str().chars().next().is_some_and(|sign| ('♈'..='♓').contains(&sign));
    !is_of_one && !is_zodiac
}

/// Small words that some emoji are found by, such as an egg that is fried "over easy". They say nothing about an event,
/// and are the beginning of many words in other languages.
const SMALL: [&str; 13] =
    ["over", "under", "with", "from", "down", "into", "onto", "after", "before", "about", "that", "this", "empty"];

/// How well a word stands for a text it is in, from 0 to 1.
fn fits(text: &str, word: &str) -> f64 {
    if SMALL.contains(&word) {
        return 0.;
    }
    let long = word.chars().count();
    if long < 2 && !word.chars().all(is_without_spaces) || long == 0 {
        return 0.;
    }
    let mut best: f64 = 0.;
    for (at, _) in text.match_indices(word) {
        let starts = starts_word(text, at);
        let ends = text[at + word.len()..].chars().next().is_none_or(|next| !next.is_alphanumeric());
        // Many languages write words together, such as Fußballtraining and Sommerurlaub, and some never leave a space.
        let whole = match (starts, ends) {
            _ if word.chars().all(is_without_spaces) => 0.9,
            (true, true) => 1.,
            (true, false) if long >= 5 => 0.8,
            (true, false) if long == 4 => 0.6,
            (false, true) if long >= 5 => 0.7,
            _ => 0.,
        };
        // What something is comes before the details, as in Pizza with friends.
        let before = text[..at].split_whitespace().count() as f64;
        best = best.max(whole * (1. - 0.06 * before.min(5.)));
    }
    best
}

fn starts_word(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_none_or(|before| !before.is_alphanumeric())
}

/// Chinese, Japanese and Thai.
fn is_without_spaces(letter: char) -> bool {
    matches!(letter, '\u{0e00}'..='\u{0e7f}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn languages(locale: &str, zone: &str) -> Languages {
        Languages::of(locale, Some(zone))
    }

    #[test]
    fn guesses_from_names() {
        let (oslo, chicago) = (languages("en-US", "Europe/Oslo"), languages("en-US", "America/Chicago"));
        let first = |name: &str, languages: &Languages| {
            suggest(name, &["Leo", "Rose Hill"], languages).first().map(|e| e.as_str())
        };
        let mut wrong = Vec::new();
        let mut check = |name: &str, languages: &Languages, wanted: &[&str]| {
            let found = first(name, languages);
            let is_right = found.map_or(wanted.is_empty(), |found| wanted.contains(&found));
            if !is_right {
                wrong.push(format!("{name}: {found:?}, not {wanted:?}"));
            }
        };
        for (name, wanted) in [
            ("Football practice", ["⚽"].as_slice()),
            ("Football", &["⚽"]),
            ("Leo's football match", &["⚽"]),
            ("Basketball", &["🏀"]),
            ("Volleyball training", &["🏐"]),
            ("Swimming with Leo", &["🏊"]),
            ("Dentist", &["🦷"]),
            ("Doctor's appointment", &["🩺"]),
            ("Piano lesson", &["🎹"]),
            ("Dinner with Rose", &["🍽️"]),
            ("Pizza night", &["🍕"]),
            ("Trash", &["🗑️"]),
            ("School holidays", &["🏫", "🏖️"]),
            ("Norway", &["🇳🇴"]),
            ("Trip to Japan", &["✈️", "🇯🇵"]),
            ("Taxi to the airport", &["🚕"]),
            ("Chess club", &["♟️"]),
            ("Golf", &["⛳", "🏌️"]),
            ("Beekeeping", &["🐝"]),
            ("Fishing", &["🎣"]),
            ("Museum", &["🏛️", "🖼️"]),
            ("Empty the dishwasher", &["🧽"]),
            ("Water the plants", &["🌱"]),
            ("Milk", &["🥛"]),
            ("Cheese", &["🧀"]),
            ("Ice cream", &["🍨"]),
            ("Take out the bins", &["🗑️"]),
            ("Vacuum the stairs", &["🧹"]),
            ("Mow the lawn", &["🌱"]),
            ("Change the sheets", &["🛏️"]),
            ("Sleepover", &["🛏️"]),
            ("Overnatting", &["🛏️"]),
            ("Undertegning", &[]),
            ("Rose Hill", &[]),
            ("Q3 review", &[]),
            ("Anna", &[]),
            ("", &[]),
        ] {
            check(name, &oslo, wanted);
        }
        check("Football practice", &chicago, &["🏈", "⚽"]);
        for (name, locale, wanted) in [
            ("Fotballtrening", "nb-NO", ["⚽"].as_slice()),
            ("Tannlege", "nb-NO", &["🦷"]),
            ("Svømmetrening", "nb-NO", &["🏊"]),
            ("Fußballtraining", "de-DE", &["⚽"]),
            ("Zahnarzt", "de-DE", &["🦷"]),
            ("Geburtstag von Leo", "de-DE", &["🎂"]),
            ("Fodbold", "da-DK", &["⚽"]),
            ("Fútbol", "es-ES", &["⚽"]),
            ("Dentiste", "fr-FR", &["🦷"]),
            ("サッカーの練習", "ja-JP", &["⚽"]),
        ] {
            check(name, &languages(locale, "Europe/Oslo"), wanted);
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn finds_by_words() {
        let oslo = languages("nb-NO", "Europe/Oslo");
        let first = |words: &str| search(words, &oslo).iter().take(4).map(|emoji| emoji.as_str()).collect::<Vec<_>>();
        for (words, wanted) in [
            ("foot", "⚽"),
            ("ball", "⚽"),
            ("fotball", "⚽"),
            ("dog", "🐕"),
            ("red heart", "❤️"),
            ("norge", "🇳🇴"),
            ("hockey", "🏒"),
            ("zahnarzt", "🦷"),
            ("tooth", "🦷"),
        ] {
            assert!(first(words).contains(&wanted), "{words}: {:?}", first(words));
        }
        assert!(first("qwertyuiop").is_empty());
    }
}
