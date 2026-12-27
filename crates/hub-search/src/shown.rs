//! What people see of a hit: the lines around the words, and where the words are.

use std::ops::Range;

use crate::{
    Folded, common,
    words::{Group, groups},
};

/// About two lines on a screen.
pub const SHORT: usize = 260;
/// Most of a piece.
pub const LONG: usize = 700;

/// How well a word of a question is there, from 0 to 1, and in which word of the text.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Match {
    pub fit: f32,
    pub at: usize,
    pub len: usize,
}

/// Shorter words are in many longer ones by chance.
const SHORTEST_PART: usize = 4;

/// A text whose words can be compared.
pub struct Text {
    folded: Folded,
}

/// A word that is only similar has to share this much, or else half of the language is similar.
const SIMILAR: f32 = 0.6;

impl Text {
    pub fn new(text: &str) -> Self {
        Self { folded: Folded::new(text) }
    }

    fn words(&self) -> impl Iterator<Item = (usize, &str)> {
        let mut at = 0;
        self.folded.text.split(' ').map(move |word| {
            let here = at;
            at += word.len() + 1;
            (here, word)
        })
    }

    pub fn count(&self) -> usize {
        self.words().filter(|(_, word)| !word.is_empty()).count()
    }

    /// How well each of these words is in the text. Whole words count most, then the ones that begin with it, contain it,
    /// or are nearly the same.
    pub fn fits(&self, wanted: &[Wanted]) -> Vec<Match> {
        let mut best = vec![Match::default(); wanted.len()];
        let mut other = Other::default();
        for (at, word) in self.words().filter(|(_, word)| !word.is_empty()) {
            other.is_now(word);
            for (best, wanted) in best.iter_mut().zip(wanted) {
                let fit = wanted.fits(&mut other);
                if fit > best.fit {
                    *best = Match { fit, at, len: word.len() };
                }
            }
        }
        best
    }

    fn original(&self, from: usize, len: usize) -> Range<usize> {
        self.folded.original(from)..self.folded.original(from + len.max(1) - 1)
    }
}

/// A word of the question.
pub struct Wanted {
    pub word: String,
    letters: usize,
    is_common: bool,
    groups: Vec<Group>,
    /// It may go on, because somebody is still typing it.
    pub is_open: bool,
    /// Nobody has ever written it, so it may be a mistake.
    pub is_unknown: bool,
}

impl Wanted {
    pub fn new(word: String, is_open: bool, is_unknown: bool) -> Self {
        Self {
            letters: word.chars().count(),
            is_common: common::is_common(&word),
            groups: groups(&word).collect(),
            word,
            is_open,
            is_unknown,
        }
    }

    /// How well this word of a text is what somebody looks for, from 0 to 1.
    pub fn fits_to(&self, word: &str) -> f32 {
        let mut other = Other::default();
        other.is_now(word);
        self.fits(&mut other)
    }

    fn fits(&self, other: &mut Other) -> f32 {
        let (wanted, word) = (self.word.as_str(), other.word);
        if word == wanted {
            return 1.0;
        }
        // Words such as “each” are in many others, and none of them has anything to do with it.
        if !self.is_open && (self.is_common || other.is_common) {
            return 0.0;
        }
        let (mine, theirs) = (self.letters as f32, other.letters as f32);
        if word.starts_with(wanted) {
            // While typing, nobody knows how the word ends.
            return if self.is_open { 0.9 + 0.1 * mine / theirs } else { 0.55 + 0.4 * mine / theirs };
        }
        if wanted.len() < 3 || word.len() < 3 {
            return 0.0;
        }
        // One is a part of the other, as in words that are written as one. With a single letter before it, as in “train” and
        // “rain”, it is another word.
        if let Some(before) = find(word, wanted) {
            return if before == 1 { 0.0 } else { 0.5 + 0.4 * mine / theirs };
        }
        if let Some(before) = find(wanted, word).filter(|_| word.len() >= SHORTEST_PART) {
            return if before == 1 { 0.0 } else { 0.3 + 0.5 * theirs / mine };
        }
        // A number that is nearly right is wrong, also in a name such as “scan0121”.
        let is_number = |word: &str| word.starts_with(|c: char| c.is_ascii_digit());
        let digits = |word| str::bytes(word).filter(u8::is_ascii_digit);
        if is_number(wanted) || is_number(word) || !digits(wanted).eq(digits(word)) {
            return 0.0;
        }
        // One slip, and nearly everybody gets the first letter right. Two would make a grandfather of a grandmother.
        let near = wanted.len().abs_diff(word.len()) <= 2 && wanted.as_bytes()[0] == word.as_bytes()[0];
        if self.is_unknown && near && self.letters >= 5 && strsim::osa_distance(wanted, word) == 1 {
            return 0.8;
        }
        let theirs = other.groups();
        let shared = self.groups.iter().filter(|group| theirs.contains(group)).count() as f32;
        // How much of the shorter word there is in the other, so that a word finds the longer one it is a part of, and the
        // other way around.
        let share = shared / self.groups.len().min(theirs.len()) as f32;
        let alike = 2.0 * shared / (self.groups.len() + theirs.len()) as f32;
        if share < SIMILAR { 0.0 } else { 0.8 * (0.5 * share + 0.5 * alike) }
    }
}

/// A word of a text, with what is the same for each word that it is compared with.
#[derive(Default)]
struct Other<'a> {
    word: &'a str,
    letters: usize,
    is_common: bool,
    /// Empty until somebody needs them, because most words are told apart without them.
    groups: Vec<Group>,
}

impl<'a> Other<'a> {
    /// The next one, in the memory of the last.
    fn is_now(&mut self, word: &'a str) {
        self.word = word;
        self.letters = word.chars().count();
        self.is_common = common::is_common(word);
        self.groups.clear();
    }

    fn groups(&mut self) -> &[Group] {
        if self.groups.is_empty() {
            self.groups.extend(groups(self.word));
        }
        &self.groups
    }
}

/// Where a word begins in another. Both are short, and so many are compared that it does not pay to prepare anything.
fn find(long: &str, short: &str) -> Option<usize> {
    let (long, short) = (long.as_bytes(), short.as_bytes());
    let first = *short.first()?;
    let last = long.len().checked_sub(short.len())?;
    (0..=last).find(|&at| long[at] == first && &long[at..at + short.len()] == short)
}

/// The lines in which most of the words are, about so many bytes of them, and where the words are in them.
pub fn around(text: &str, wanted: &[Wanted], worth: &[f32], length: usize) -> (String, Vec<Range<usize>>) {
    let read = Text::new(text);
    // Every place where one of the words is, with what it is worth.
    let mut places: Vec<(Range<usize>, usize)> = Vec::new();
    let mut other = Other::default();
    for (at, word) in read.words().filter(|(_, word)| !word.is_empty()) {
        other.is_now(word);
        let fits = wanted.iter().enumerate().map(|(n, wanted)| (n, wanted.fits(&mut other)));
        if let Some((n, _)) = fits.filter(|(_, fit)| *fit > 0.0).max_by(|a, b| a.1.total_cmp(&b.1)) {
            let place = read.original(at, word.len());
            let last = text[place.end..].chars().next().map_or(0, char::len_utf8);
            places.push((place.start..place.end + last, n));
        }
    }
    // What the words from here on are worth, and how far it is to the last of them that was not there before.
    let here = |from: usize| {
        let mut seen = vec![false; wanted.len()];
        let mut found = (0.0, 0);
        for (place, n) in places.iter().filter(|(place, _)| (from..from + length / 2).contains(&place.start)) {
            if !std::mem::replace(&mut seen[*n], true) {
                found = (found.0 + worth[*n], place.start - from);
            }
        }
        found
    };
    // Of several that are as good, the first.
    let best = places.iter().map(|(place, _)| (here(place.start), place.start)).rev();
    let best = best.max_by(|((a, far), _), ((b, further), _)| a.total_cmp(b).then(further.cmp(far)));
    let best = best.map(|(_, start)| start);
    let start = best.unwrap_or_default();

    let mut from = text.floor_char_boundary(start.saturating_sub(length / 4));
    if from > 0 {
        // The beginning of the sentence, the line or at least a word.
        let before = &text[from..start];
        let gap = before.find('\n').map(|at| at + 1).or_else(|| before.find(". ").map(|at| at + 2));
        from += gap.or_else(|| before.find(' ').map(|at| at + 1)).unwrap_or_default();
    }
    let mut to = text.floor_char_boundary((from + length).min(text.len()));
    if to < text.len() {
        to = text[from..to].rfind([' ', '\n']).map_or(to, |at| from + at);
    }
    let (mut shown, mut marks) = (String::new(), Vec::new());
    if from > 0 {
        shown.push_str("… ");
    }
    let begin = shown.len();
    // Words such as “the” are everywhere and tell nothing, unless somebody looks for nothing else.
    let tells = |n: usize| wanted[n].is_open || !wanted[n].is_common || wanted.iter().all(|wanted| wanted.is_common);
    let here = places.iter().filter(|(place, n)| place.start >= from && place.end <= to && tells(*n));
    let mut marked = here.map(|(place, _)| place).peekable();
    // One space or one line break between two words, whatever it looks like in the original.
    let mut began = None;
    for (at, letter) in text[from..to].char_indices().map(|(at, letter)| (from + at, letter)) {
        if began.is_some_and(|(end, _)| at >= end)
            && let Some((_, start)) = began.take()
        {
            marks.push(start..shown.len());
        }
        if began.is_none()
            && let Some(place) = marked.next_if(|place| place.start <= at)
        {
            began = Some((place.end, shown.len()));
        }
        if !letter.is_whitespace() {
            shown.push(letter);
        } else if shown.len() > begin && !shown.ends_with('\n') {
            if shown.ends_with(' ') {
                shown.pop();
            }
            shown.push(if letter == '\n' { '\n' } else { ' ' });
        }
    }
    if let Some((_, start)) = began {
        marks.push(start..shown.len());
    }
    let len = shown.trim_end().len();
    shown.truncate(len);
    if to < text.trim_end().len() {
        shown.push_str(" …");
    }
    (shown, marks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(words: &[&str]) -> Vec<Wanted> {
        words.iter().map(|word| Wanted::new((*word).into(), false, false)).collect()
    }

    #[test]
    fn forms_and_parts_of_words_fit() {
        let fit = |word: &str, text: &str| {
            let mut other = Other::default();
            other.is_now(text);
            Wanted::new(word.into(), false, true).fits(&mut other)
        };
        assert_eq!(fit("tannlege", "tannlege"), 1.0);
        for (word, other) in [
            ("tannlege", "tannlegen"),
            ("tannlegen", "tannlege"),
            ("tannlegetime", "tannlege"),
            ("garanti", "garantien"),
            ("maskin", "oppvaskmaskin"),
            ("oppvaskmaskin", "oppvaskmaskinen"),
            ("appointment", "appointments"),
            ("kaninmat", "kanin"),
            ("forledremote", "foreldremote"),
            ("vaksinajson", "vaksinasjon"),
        ] {
            assert!((0.5..1.0).contains(&fit(word, other)), "{word} {other}: {}", fit(word, other));
        }
        for (word, other) in [
            ("tannlege", "dyrlege"),
            ("2024", "2025"),
            ("scan0121", "scan0120"),
            ("hest", "fest"),
            ("skole", "skog"),
            ("bestemor", "bestefar"),
            ("beach", "each"),
            ("the", "they"),
            ("train", "rain"),
            ("rain", "train"),
        ] {
            assert_eq!(fit(word, other), 0.0, "{word} {other}");
        }
    }

    #[test]
    fn shows_where_most_words_are() {
        let filler = "Noe helt annet om garanti.\n".repeat(60);
        let text = format!("{filler}Oppvaskmaskinen har fem års garanti.\n{filler}");
        let (shown, marks) = around(&text, &wanted(&["oppvaskmaskin", "garanti"]), &[2.0, 1.0], SHORT);
        assert!(shown.starts_with("… Noe") || shown.starts_with("… Oppvask"), "{shown}");
        assert!(shown.ends_with('…'), "{shown}");
        let marked: Vec<&str> = marks.iter().map(|mark| &shown[mark.clone()]).collect();
        assert!(marked.contains(&"Oppvaskmaskinen") && marked.contains(&"garanti"), "{shown} {marked:?}");
    }

    #[test]
    fn a_short_text_stays_whole() {
        let (shown, marks) = around("Kjøp\n  kjøleskap", &wanted(&["kjoleskap"]), &[1.0], SHORT);
        assert_eq!(shown, "Kjøp\nkjøleskap");
        assert_eq!(&shown[marks[0].clone()], "kjøleskap");
        assert_eq!(around("Kort", &wanted(&["lang"]), &[1.0], SHORT), ("Kort".into(), vec![]));
        assert_eq!(around("", &wanted(&["lang"]), &[1.0], SHORT), (String::new(), vec![]));
    }
}
