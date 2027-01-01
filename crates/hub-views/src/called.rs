//! Finds something in the app by what people call it, which often is not what the app calls it.
//!
//! Every page, every part of one and everything that can be made has a name. Next to that it can say what else people
//! type when they look for it, such as `font size, bigger text` for the text size, separated by commas. Those words are
//! in English and Norwegian, like the ones that the hub reads dates in. Nobody ever sees them.

use std::{borrow::Cow, ops::Range};

use hub_words::search_key;

/// How well something fits what somebody typed. The best is the least.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The name begins with that.
    Begins,
    /// The name has it somewhere.
    Has,
    /// The name has all of the words, in another order.
    HasWords,
    /// People call it that.
    Called,
    /// The name and what people call it have every word that matters: "how do i make the text bigger".
    Means,
    /// Something that people call it begins with that. A single word often is about something else: "school" begins the
    /// school calendar, and is a lot more.
    Begun,
    /// Every word that matters is somewhere in what people call it, but not in one of the phrases.
    Touches,
    /// The same as in `Means`, but one of the words is spelled wrong.
    Misspelled,
}

impl Fit {
    /// How good it is next to what somebody has in their hub, from 0 to 1. What the hub finds by a word gets about 0.8.
    pub fn good(self) -> f32 {
        match self {
            Self::Begins | Self::Has | Self::HasWords | Self::Called => 1.0,
            Self::Means => 0.75,
            Self::Begun | Self::Touches | Self::Misspelled => 0.5,
        }
    }
}

/// Words that say nothing about what somebody looks for.
const SMALL: [&str; 82] = [
    "a",
    "an",
    "the",
    "my",
    "our",
    "your",
    "to",
    "of",
    "for",
    "in",
    "on",
    "at",
    "is",
    "are",
    "i",
    "me",
    "we",
    "it",
    "this",
    "that",
    "with",
    "and",
    "or",
    "from",
    "do",
    "does",
    "how",
    "can",
    "want",
    "would",
    "like",
    "please",
    "where",
    "change",
    "set",
    "edit",
    "open",
    "show",
    "see",
    "find",
    "turn",
    "use",
    "choose",
    "pick",
    "get",
    "go",
    "some",
    "all",
    "too",
    "much",
    "many",
    "have",
    "has",
    "be",
    "en",
    "et",
    "ei",
    "min",
    "mitt",
    "mine",
    "til",
    "av",
    "pa",
    "er",
    "jeg",
    "vi",
    "hvordan",
    "hvor",
    "kan",
    "vil",
    "og",
    "det",
    "setting",
    "settings",
    "innstillinger",
    "endre",
    "bytt",
    "bytte",
    "vis",
    "finn",
    "apne",
    "velg",
];
/// All of these are the same to whoever looks for how to make something.
const NEW: [&str; 11] = ["new", "add", "create", "make", "upload", "start", "legg", "ny", "nytt", "lag", "opprett"];
/// What can stand behind a word without making it another one.
const ENDINGS: [&str; 8] = ["s", "es", "ed", "er", "en", "et", "r", "ing"];
/// Shorter words are too close to each other to guess what somebody meant.
const LONG: usize = 6;

/// What somebody typed.
pub struct Typed {
    whole: String,
    words: Vec<String>,
    /// Those that say what it is about.
    that_matter: Vec<String>,
}

impl Typed {
    pub fn new(typed: &str) -> Self {
        let whole = key(typed.trim());
        let words: Vec<String> = words(&whole).collect();
        let that_matter = words.iter().filter(|word| *word != NEW[0] && !SMALL.contains(&word.as_str()));
        Self { that_matter: that_matter.cloned().collect(), words, whole }
    }

    /// Whether all of it is in the name of something, in any order.
    pub fn names(&self, name: &str) -> bool {
        matches!(self.fits(name, ""), Some(Fit::Begins | Fit::Has | Fit::HasWords))
    }

    /// How well something fits that has this name, and that people also call one of these. `None` if somebody looks for
    /// something else.
    pub fn fits(&self, name: &str, also: &str) -> Option<Fit> {
        if self.words.is_empty() {
            return None;
        }
        let name = key(name);
        // Where a word begins: "keys" are not the passkeys.
        let mut places = name.match_indices(&self.whole).map(|(at, _)| at);
        match places.find(|at| !name[..*at].ends_with(char::is_alphanumeric)) {
            Some(0) => return Some(Fit::Begins),
            Some(_) => return Some(Fit::Has),
            None => {}
        }
        // "Todo" is "To-do", and "log in" is "Login".
        let joined = |text: &str| text.chars().filter(|letter| letter.is_alphanumeric()).collect::<String>();
        let whole = joined(&self.whole);
        if whole.len() > 2 && joined(&name).starts_with(&whole) {
            return Some(Fit::Begins);
        }
        let name: Vec<String> = words(&name).collect();
        if self.words.iter().all(|word| name.iter().any(|known| is_same(word, known))) {
            return Some(Fit::HasWords);
        }
        let also = key(also);
        let phrases: Vec<&str> = also.split(',').map(str::trim).filter(|phrase| !phrase.is_empty()).collect();
        if phrases.contains(&&*self.whole) {
            return Some(Fit::Called);
        }
        // One or two letters begin far too much.
        let begins = self.whole.len() > 2 && phrases.iter().any(|phrase| phrase.starts_with(&self.whole));
        let phrases: Vec<Vec<String>> = phrases.iter().map(|phrase| words(phrase).collect()).collect();
        let means = |is_same: fn(&str, &str) -> bool| match self.that_matter.as_slice() {
            [] => false,
            [word] if word.len() < 3 => false,
            // A single word has to be what it is all about. "Photo" is not for the photo of a person.
            [word] => {
                let is_it = |phrase: &Vec<String>| {
                    let mut words = phrase.iter().filter(|word| *word != NEW[0] && !SMALL.contains(&word.as_str()));
                    words.next().is_some_and(|known| is_same(word, known)) && words.next().is_none()
                };
                name.iter().any(|known| is_same(word, known)) || phrases.iter().any(is_it)
            }
            all => {
                let has_all = |phrase: &[String]| {
                    all.iter().all(|word| name.iter().chain(phrase).any(|known| is_same(word, known)))
                };
                has_all(&[]) || phrases.iter().any(|phrase| has_all(phrase))
            }
        };
        let known = name.iter().chain(phrases.iter().flatten());
        let touches = self.that_matter.iter().all(|word| known.clone().any(|known| is_same(word, known)));
        match () {
            () if means(is_same) => Some(Fit::Means),
            () if begins => Some(Fit::Begun),
            () if self.that_matter.len() > 1 && touches => Some(Fit::Touches),
            () if means(is_nearly_same) => Some(Fit::Misspelled),
            () => None,
        }
    }

    /// Where the words that matter are in a text of somebody, such as a message. `None` if one of them is missing.
    pub fn found_in(&self, text: &str) -> Option<FoundIn> {
        // One letter begins far too much.
        if self.whole.chars().count() < 2 {
            return None;
        }
        let wanted = if self.that_matter.is_empty() { &self.words } else { &self.that_matter };
        let mut best: Vec<(f32, Range<usize>)> = vec![(0., 0..0); wanted.len()];
        for (at, word) in words_and_places(text) {
            for (best, typed) in best.iter_mut().zip(wanted) {
                let fit = how_same(typed, &word);
                if fit > best.0 {
                    *best = (fit, at.clone());
                }
            }
        }
        if best.is_empty() || best.iter().any(|(fit, _)| *fit == 0.) {
            return None;
        }
        let good = ALL_WORDS * best.iter().map(|(fit, _)| fit).sum::<f32>() / best.len() as f32;
        let mut places: Vec<Range<usize>> = best.into_iter().map(|(_, at)| at).collect();
        places.sort_by_key(|at| at.start);
        places.dedup();
        Some(FoundIn { places, good })
    }

    /// The same for the name of something, which is better the less else it says.
    pub fn found_in_name(&self, name: &str) -> Option<f32> {
        let found = self.found_in(name)?;
        let share = found.places.len() as f32 / words_and_places(name).count() as f32;
        Some(found.good + (1. - ALL_WORDS) * share)
    }

    /// Whether the first name of somebody is among the words.
    pub fn has_first_name(&self, name: &str) -> bool {
        words_and_places(name).next().is_some_and(|(_, first)| self.words.iter().any(|word| *word == first))
    }
}

/// What the hub gives a text that has all words, from 0 to 1. A name that says nothing else gets all of it.
const ALL_WORDS: f32 = 0.81;

/// See [`Typed::found_in`].
#[derive(Debug, Clone, PartialEq)]
pub struct FoundIn {
    /// Where they are, from the first to the last.
    pub places: Vec<Range<usize>>,
    /// How good that is, on the same scale as what the hub finds.
    pub good: f32,
}

/// The words of a text as they are compared, and where they are in it.
fn words_and_places(text: &str) -> impl Iterator<Item = (Range<usize>, Cow<'_, str>)> {
    let is_word = |letter: char| letter.is_alphanumeric() || is_mark(letter);
    text.split(move |letter| !is_word(letter)).filter(|word| !word.is_empty()).map(move |word| {
        let at = word.as_ptr() as usize - text.as_ptr() as usize;
        let is_plain = word.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
        (at..at + word.len(), if is_plain { Cow::Borrowed(word) } else { Cow::Owned(search_key(word)) })
    })
}

/// An accent that is a letter of its own.
fn is_mark(letter: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&letter)
}

/// How much a word is the one that somebody typed, or begins with it, or has it in it.
fn how_same(typed: &str, known: &str) -> f32 {
    /// Shorter words are in many longer ones by chance.
    const SHORTEST_PART: usize = 4;
    let share = typed.len() as f32 / known.len().max(1) as f32;
    match () {
        () if typed == known => 1.,
        () if known.starts_with(typed) => 0.9 + 0.1 * share,
        () if is_same(typed, known) => 0.9,
        () if typed.len() >= SHORTEST_PART && known.contains(typed) => 0.5 + 0.4 * share,
        () => 0.,
    }
}

/// How words are compared here. Most people type "whats new" for "what's new".
fn key(text: &str) -> String {
    search_key(text).replace('\'', "")
}

fn words(text: &str) -> impl Iterator<Item = String> {
    let words = text.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty());
    words.map(|word| if NEW.contains(&word) { NEW[0] } else { word }.to_owned())
}

/// Whether somebody typed this word, or the beginning of it, or another form of it.
fn is_same(typed: &str, known: &str) -> bool {
    let is_other_form = |end: &str| known.chars().count() > 2 && ENDINGS.contains(&end);
    known.starts_with(typed) || typed.strip_prefix(known).is_some_and(is_other_form)
}

/// The same with one letter too many, missing or wrong, or two of them the wrong way around.
fn is_nearly_same(typed: &str, known: &str) -> bool {
    let (typed_letters, known_letters): (Vec<char>, Vec<char>) = (typed.chars().collect(), known.chars().collect());
    is_same(typed, known)
        || typed_letters.len() >= LONG
            && known_letters.len() >= LONG
            && typed_letters[0] == known_letters[0]
            && is_one_off(&typed_letters, &known_letters)
}

fn is_one_off(one: &[char], other: &[char]) -> bool {
    let (short, long) = if one.len() <= other.len() { (one, other) } else { (other, one) };
    let same = short.iter().zip(long).take_while(|(a, b)| a == b).count();
    let (short, long) = (&short[same..], &long[same..]);
    match long.len() - short.len() {
        0 if short.is_empty() => true,
        0 => {
            short[1..] == long[1..]
                || short.len() > 1 && short[0] == long[1] && short[1] == long[0] && short[2..] == long[2..]
        }
        1 => *short == long[1..],
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fits(typed: &str, name: &str, also: &str) -> Option<Fit> {
        Typed::new(typed).fits(name, also)
    }

    #[test]
    fn what_begins_with_the_words_comes_first() {
        let fits =
            |typed| ["New meeting", "Merge all windows", "Start a new meeting"].map(|name| fits(typed, name, ""));
        assert_eq!(fits("new meeting"), [Some(Fit::Begins), None, Some(Fit::Has)]);
        assert_eq!(fits("meeting new"), [Some(Fit::HasWords), None, Some(Fit::HasWords)]);
        assert_eq!(fits("me"), [Some(Fit::Has), Some(Fit::Begins), Some(Fit::Has)]);
        assert_eq!(fits("new meetings of today"), [None; 3]);
        assert_eq!(fits("erge"), [None; 3]);
        assert_eq!(fits(""), [None; 3]);
    }

    #[test]
    fn people_find_it_by_what_they_call_it() {
        let text_size =
            |typed| fits(typed, "Text size", "font size, bigger text, letters too small, zoom, skriftstørrelse");
        assert_eq!(text_size("font size"), Some(Fit::Called));
        assert_eq!(text_size("font"), Some(Fit::Begun));
        assert_eq!(text_size("Skriftstørrelse"), Some(Fit::Called));
        assert_eq!(text_size("how do i make the text bigger?"), Some(Fit::Means));
        assert_eq!(text_size("small letters"), Some(Fit::Means));
        assert_eq!(text_size("letters with a small font"), Some(Fit::Touches));
        assert_eq!(text_size("text"), Some(Fit::Begins));
        for other in ["text a friend", "small", "how do i", "fo", "too"] {
            assert_eq!(text_size(other), None, "{other}");
        }
    }

    #[test]
    fn a_sentence_can_be_the_name_of_something() {
        for typed in ["fill in the form", "Fill in the school form", "fill in the form for school"] {
            assert!(Typed::new(typed).names("Fill in the form for school"), "{typed}");
        }
        assert!(!Typed::new("remind me to fill in the form").names("Fill in the form for school"));
    }

    #[test]
    fn a_word_can_be_two() {
        for typed in ["todo", "to do", "to-do", "ToDo"] {
            assert_eq!(fits(typed, "To-do", ""), Some(Fit::Begins), "{typed}");
        }
        assert_eq!(fits("address", "Location of your home", "our address, we moved"), Some(Fit::Means));
    }

    #[test]
    fn an_apostrophe_can_be_left_out() {
        for typed in ["whats new", "what's new", "What’s new"] {
            assert_eq!(fits(typed, "Updates", "new version, what's new, changelog"), Some(Fit::Called), "{typed}");
        }
    }

    #[test]
    fn adding_and_making_are_the_same() {
        assert_eq!(fits("add event", "New event", ""), Some(Fit::HasWords));
        assert_eq!(fits("add photos", "Upload photos", ""), Some(Fit::HasWords));
        assert_eq!(fits("add photos", "Photos", ""), Some(Fit::Means));
        assert_eq!(fits("add", "Text size", "bigger text"), None);
    }

    #[test]
    fn a_typo_is_forgiven_in_a_long_word() {
        for typed in ["passwrod", "pasword", "passwordd", "passvord", "change passwrod"] {
            assert_eq!(fits(typed, "Password", ""), Some(Fit::Misspelled), "{typed}");
        }
        assert_eq!(fits("calender", "Calendar", ""), Some(Fit::Misspelled));
        assert_eq!(fits("lunch", "Open at startup", "launch"), None);
        assert_eq!(fits("password", "Passport", ""), None);
    }

    #[test]
    fn all_words_have_to_be_in_a_text() {
        let text = "Perfect! I'll order the cake on Tuesday, sjokoladekake på kafé";
        let found = |typed: &str| {
            let found = Typed::new(typed).found_in(text)?;
            Some(found.places.into_iter().map(|at| &text[at]).collect::<Vec<_>>())
        };
        assert_eq!(found("order the cake"), Some(vec!["order", "cake"]));
        assert_eq!(found("cake tues"), Some(vec!["cake", "Tuesday"]));
        assert_eq!(found("cakes"), Some(vec!["cake"]));
        assert_eq!(found("kake"), Some(vec!["sjokoladekake"]));
        assert_eq!(found("KAFE"), Some(vec!["kafé"]));
        for other in ["order a pizza", "ake", "c", ""] {
            assert_eq!(found(other), None, "{other}");
        }
    }

    #[test]
    fn a_name_that_says_nothing_else_is_better() {
        let good = |typed, name| Typed::new(typed).found_in_name(name).unwrap();
        assert!(good("family", "Family") > good("rose", "Rose's birthday"));
        assert!(good("rose", "Rose Hill") > good("ros", "Rose Hill"));
        assert!(good("summer house", "Summer house") > 0.99);
    }
}
