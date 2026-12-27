//! Whether a line says no more than its sources do, as far as a program can tell.
//!
//! What a model writes is often a little different from what it read: a number is off, or a “maybe” is gone. So the words
//! that a line rests on have to be in the source, letter by letter, and so does every number of the line.

use std::collections::HashSet;

use hub_search::Folded;
use jiff::civil::Date;
use uuid::Uuid;

/// What a line rests on.
pub struct Ground<'a> {
    /// Everything that the source says.
    pub says: &'a str,
    /// The words in it that say what the line says.
    pub quote: &'a str,
    /// The day on which it was said or written.
    pub on: Option<Date>,
}

const DIGITS: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];

/// Fewer letters are in nearly every text.
const SHORTEST_QUOTE: usize = 3;

const MONTHS: [[&str; 2]; 12] = [
    ["january", "januar"],
    ["february", "februar"],
    ["march", "mars"],
    ["april", "april"],
    ["may", "mai"],
    ["june", "juni"],
    ["july", "juli"],
    ["august", "august"],
    ["september", "september"],
    ["october", "oktober"],
    ["november", "november"],
    ["december", "desember"],
];

const WEEKDAYS: [[&str; 2]; 7] = [
    ["monday", "mandag"],
    ["tuesday", "tirsdag"],
    ["wednesday", "onsdag"],
    ["thursday", "torsdag"],
    ["friday", "fredag"],
    ["saturday", "lordag"],
    ["sunday", "sondag"],
];

/// Whoever says “next Friday” or “last summer” means a day that is not far from when they said it.
pub const DAYS_AROUND: i32 = 400;

/// Words that make a statement weaker, or turn it around.
const DOUBTS: &[&str] = &[
    "maybe",
    "perhaps",
    "might",
    "probably",
    "possibly",
    "unsure",
    "guess",
    "if",
    "kanskje",
    "muligens",
    "antagelig",
    "antakelig",
    "sannsynligvis",
    "tror",
    "usikker",
    "hvis",
    "dersom",
    "måske",
    "kanske",
    "vielleicht",
    "wahrscheinlich",
    "falls",
    "wenn",
    "peutetre",
    "probablement",
    "quiza",
    "quizas",
];
const DENIALS: &[&str] = &[
    "not",
    "never",
    "no",
    "none",
    "without",
    "nobody",
    "nothing",
    "cannot",
    "dont",
    "doesnt",
    "didnt",
    "isnt",
    "arent",
    "wasnt",
    "wont",
    "cant",
    "ikke",
    "aldri",
    "ingen",
    "intet",
    "uten",
    "ingenting",
    "ikkje",
    "inte",
    "aldrig",
    "nicht",
    "nie",
    "kein",
    "keine",
    "ohne",
    "pas",
    "jamais",
    "sans",
    "nunca",
    "sin",
];

/// Whether an id stands in these words.
pub fn has_id(text: &str) -> bool {
    const LENGTH: usize = 36;
    let mut words = text.split(|letter: char| !letter.is_ascii_hexdigit() && letter != '-');
    words.any(|word| word.len() == LENGTH && word.parse::<Uuid>().is_ok())
}

/// Says what is wrong with the line, in words for whoever wrote it.
pub fn proven(line: &str, grounds: &[Ground]) -> Result<(), String> {
    if grounds.is_empty() {
        return Err("It has no source. Every line needs one, except headings, which begin with ##".into());
    }
    for ground in grounds.iter().filter(|ground| !ground.quote.trim().is_empty()) {
        says_quote(ground)?;
    }
    if grounds.iter().all(|ground| Folded::new(ground.quote).text.is_empty()) {
        return Err("Quote the words of the source that say it".into());
    }
    if let Some(number) = unknown_number(&without_worked_out_days(line, grounds), grounds) {
        if has_id(line) {
            return Err("There is an id in the text. Ids only belong into sources".into());
        }
        return Err(format!(
            "The number {number} is in none of the sources that you named. If you read it somewhere else, name that too. \
             Write numbers and days as they were said. A day that you worked out from them goes in brackets behind the \
             words, such as “next Friday (6 March 2026)”"
        ));
    }
    Ok(())
}

/// The line without the days in brackets that somebody has worked out from words like “next Friday”. Whoever reads the
/// line sees both. If the words have a number themselves, it is that one that counts.
fn without_worked_out_days(line: &str, grounds: &[Ground]) -> String {
    let has_words_only = |ground: &&Ground| {
        let quote = Folded::new(ground.quote).text;
        !quote.is_empty() && numbers_in(&quote).next().is_none()
    };
    let said: Vec<Date> = grounds.iter().filter(has_words_only).filter_map(|ground| ground.on).collect();
    let (mut left, mut rest) = (String::new(), line);
    while let Some((before, (inside, after))) = rest.split_once('(').and_then(|(a, b)| Some((a, b.split_once(')')?))) {
        left += before;
        if !said.iter().any(|on| is_a_day_around(inside, *on)) {
            left += &format!(" {inside} ");
        }
        rest = after;
    }
    left + rest
}

/// Whether this is a day and nothing else, such as “Friday 6 March 2026”, and not far from when it was said.
fn is_a_day_around(words: &str, on: Date) -> bool {
    let words = Folded::new(words).text;
    let weekday_of = |word: &str| WEEKDAYS.iter().position(|names| names.contains(&word));
    let (weekdays, others): (Vec<&str>, Vec<&str>) = words.split(' ').partition(|word| weekday_of(word).is_some());
    let is_part = |word: &&str| word.parse::<i16>().is_ok() || MONTHS.iter().any(|names| names.contains(word));
    if !others.iter().all(is_part) {
        return false;
    }
    let numbers: Vec<i16> = numbers_in(&others.join(" ")).filter_map(|number| number.parse().ok()).collect();
    let days: Vec<[i16; 3]> = match numbers[..] {
        [a, b, c] => vec![[a, b, c], [c, b, a], [c, a, b]],
        [a, b] => (-1..=1).map(|more| on.year() + more).flat_map(|year| [[year, a, b], [year, b, a]]).collect(),
        _ => vec![],
    };
    days.into_iter().any(|[year, month, day]| {
        let day = Date::new(year, month.try_into().unwrap_or_default(), day.try_into().unwrap_or_default());
        day.is_ok_and(|day| {
            let is_near = on.until(day).is_ok_and(|span| span.get_days().abs() <= DAYS_AROUND);
            let named = usize::try_from(day.weekday().to_monday_zero_offset()).ok();
            is_near && weekdays.iter().all(|word| weekday_of(word) == named)
        })
    })
}

/// Whether the words that somebody quotes are in the source.
pub fn says_quote(ground: &Ground) -> Result<(), String> {
    let quote = Folded::new(ground.quote).text;
    if quote.chars().count() < SHORTEST_QUOTE || !has_words(&Folded::new(ground.says).text, &quote) {
        return Err(format!(
            "The source does not say “{}”. Quote its own words, without leaving any out",
            ground.quote.trim()
        ));
    }
    Ok(())
}

/// The first number in a text that none of the sources has.
pub fn unknown_number(text: &str, grounds: &[Ground]) -> Option<String> {
    let mut numbers = HashSet::new();
    for ground in grounds {
        numbers.extend(numbers_in(&Folded::new(ground.says).text));
        if let Some(on) = ground.on {
            // Whoever says “1 March” in December means the next one.
            let year = i32::from(on.year());
            numbers.extend([year, year + 1, i32::from(on.month()), i32::from(on.day())].map(|n| n.to_string()));
        }
    }
    let folded = Folded::new(text).text;
    numbers_in(&folded).find(|number| !numbers.contains(number))
}

/// The numbers of a text that are not among these words, without the zeros in front, and with months as numbers.
pub fn numbers_not_in(words: &str, text: &str) -> Vec<String> {
    let there: HashSet<String> = numbers_in(&Folded::new(words).text).collect();
    numbers_in(&Folded::new(text).text).filter(|number| !there.contains(number)).collect()
}

/// A word that makes the source less sure than the line, and what is said there.
#[derive(Debug, PartialEq, Eq)]
pub struct Doubt<'a> {
    pub word: String,
    pub sentence: &'a str,
}

/// What somebody should look at once more, because the source sounds less sure than the line.
pub fn doubt<'a>(line: &str, ground: &Ground<'a>) -> Option<Doubt<'a>> {
    let line = Folded::new(line).text;
    let has = |text: &str, words: &[&str]| -> Option<String> {
        text.split(' ').find(|word| words.contains(word)).map(str::to_owned)
    };
    let said = sentence_around(ground.says, ground.quote)?;
    // Folding makes two words of “don't”.
    let folded = Folded::new(said).text.replace(" t ", "t ");
    [DOUBTS, DENIALS].iter().find_map(|words| {
        let word = has(&folded, words)?;
        has(&line, words).is_none().then(|| Doubt { word, sentence: said.trim() })
    })
}

/// Whether these words are in the text, without looking at signs and capitals.
pub fn says(text: &str, words: &str) -> bool {
    has_words(&Folded::new(text).text, &Folded::new(words).text)
}

fn sentence_around<'a>(says: &'a str, quote: &str) -> Option<&'a str> {
    let folded = Folded::new(says);
    let quote = Folded::new(quote).text;
    let at = folded.text.find(&quote).filter(|_| !quote.is_empty())?;
    let (start, end) = (folded.original(at), folded.original(at + quote.len() - 1));
    let is_end = |letter: char| matches!(letter, '.' | '!' | '?' | '\n' | ';');
    let start = says[..start].rfind(is_end).map_or(0, |at| at + 1);
    let end = says[end..].find(is_end).map_or(says.len(), |at| end + at);
    Some(&says[start..end])
}

/// Whether these words are in the text, one after the other, and none of them only as a part of another one.
fn has_words(text: &str, words: &str) -> bool {
    text.match_indices(words).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + words.len()..]);
        (before.is_empty() || before.ends_with(' ')) && (after.is_empty() || after.starts_with(' '))
    })
}

/// Every number, without the zeros in front, and the months as numbers.
fn numbers_in(folded: &str) -> impl Iterator<Item = String> {
    let words: Vec<&str> = folded.split(' ').collect();
    let has_number = |at: Option<usize>| at.and_then(|at| words.get(at)).is_some_and(|word| word.contains(DIGITS));
    // “She may come” is not about a month.
    let is_other = |at: usize| words[at] == "may" && !has_number(at.checked_sub(1)) && !has_number(Some(at + 1));
    let months: Vec<Option<usize>> = (0..words.len())
        .map(|at| MONTHS.iter().position(|names| names.contains(&words[at])).filter(|_| !is_other(at)))
        .collect();
    words.into_iter().zip(months).flat_map(|(word, month)| {
        let month = month.map(|month| (month + 1).to_string());
        let parts = word.split(|letter: char| !letter.is_ascii_digit()).filter(|part| !part.is_empty());
        let numbers = parts.map(|part| match part.trim_start_matches('0') {
            "" => "0".to_owned(),
            number => number.to_owned(),
        });
        month.into_iter().chain(numbers).collect::<Vec<_>>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: &str = "Dear parents, Oskar maybe has an allergy to nuts. The check is on 3 March at 09:30.\n\
                          He can't swim yet.";

    fn ground(quote: &str) -> [Ground<'_>; 1] {
        [Ground { says: LETTER, quote, on: Some(jiff::civil::date(2026, 2, 14)) }]
    }

    #[test]
    fn a_line_says_what_its_source_says() {
        assert!(proven("The check is on 3 March.", &ground("the check is on 3 march")).is_ok());
        assert!(proven("Kontrollen er 3. mars klokken 9.30.", &ground("on 3 March at 09:30")).is_ok());
        assert!(proven("Said on 14 February 2026.", &ground("dear parents")).is_ok());
        assert!(proven("The parents may come.", &ground("dear parents")).is_ok());
        for (line, quote) in [
            ("The check is on 4 March.", "The check is on 3 March"),
            ("The check is on 3 April.", "The check is on 3 March"),
            ("The check is on 3 May.", "The check is on 3 March"),
            ("Oskar has an allergy to nuts.", "has an allergy to all nuts"),
            ("Oskar has an allergy to nuts.", ""),
            ("He has one.", "all"),
        ] {
            assert!(proven(line, &ground(quote)).is_err(), "{line} {quote}");
        }
        assert!(proven("Anything", &[]).is_err());
        let id = "019b3c5e-7a41-7f02-9d3e-5b1c2f4a6e80";
        let why = proven(&format!("The check is on 3 March ({id})."), &ground("The check is on 3 March")).unwrap_err();
        assert!(why.contains("an id in the text"), "{why}");
        assert!(has_id(id) && !has_id("a-b-c 019b3c5e") && !has_id(&"a".repeat(36)));
    }

    #[test]
    fn a_day_that_was_worked_out_stands_beside_the_words() {
        let said = "We have a party on New Year's Eve, and Oskar swims next Friday. The dentist is on 15 March.";
        let is_fine = |line: &str, quote| {
            let on = Some(jiff::civil::date(2026, 12, 26));
            proven(line, &[Ground { says: said, quote, on }]).is_ok()
        };
        let eve = "party on New Year's Eve";
        for day in ["Thursday 31 December 2026", "31 December", "2026-12-31", "31.12.2026", "torsdag 31. desember 2026"]
        {
            assert!(is_fine(&format!("The party is on New Year's Eve ({day})."), eve), "{day}");
        }
        assert!(is_fine("Oskar svømmer neste fredag (lørdag 2. januar 2027).", "swims next Friday"));
        for line in [
            "The party is on 31 December 2026.",
            "The party is on New Year's Eve (Friday 31 December 2026).",
            "The party is on New Year's Eve (31 December 2028).",
            "The party is on New Year's Eve (31 February 2026).",
            "The party is on New Year's Eve (31 guests).",
            "The party is on New Year's Eve (31 December 2026) with 40 guests.",
        ] {
            assert!(!is_fine(line, eve), "{line}");
        }
        assert!(!is_fine("The dentist is on 15 March (16 March).", "The dentist is on 15 March"));
        let why = proven("On 31 December.", &[Ground { says: said, quote: eve, on: None }]).unwrap_err();
        assert!(why.contains("in brackets behind the words"), "{why}");
    }

    #[test]
    fn a_doubt_is_not_lost() {
        fn doubt(line: &str, quote: &'static str) -> Option<(String, &'static str)> {
            super::doubt(line, &ground(quote)[0]).map(|doubt| (doubt.word, doubt.sentence))
        }
        assert_eq!(
            doubt("Oskar has an allergy to nuts.", "has an allergy to nuts"),
            Some(("maybe".into(), "Dear parents, Oskar maybe has an allergy to nuts"))
        );
        assert_eq!(doubt("Oskar is perhaps allergic to nuts.", "has an allergy to nuts"), None);
        assert_eq!(doubt("Oskar can swim.", "swim yet"), Some(("cant".into(), "He can't swim yet")));
        assert_eq!(doubt("The check is on 3 March.", "The check is on 3 March"), None);
    }
}
