//! Names of pages in the words of other pages. They lead there too, without anybody having to write a link.

use std::{collections::HashMap, ops::Range};

use hub_search::Folded;
use unicode_normalization::char::is_combining_mark;

use crate::{page::PageRow, text::heading};

/// Shorter names are too often something else.
const SHORTEST: usize = 3;
/// For writing in which a letter is a syllable or a word.
const SHORTEST_UNSPACED: usize = 2;

/// What pages are called, and what each name leads to.
pub(crate) struct Names<T>(HashMap<String, Vec<Name<T>>>);

struct Name<T> {
    /// From the second word on, each with what is before it.
    rest: Vec<(String, String)>,
    /// One word has to begin with a capital letter as the name does, because “will” is not Will.
    is_capital: bool,
    to: T,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mention<T> {
    /// Where it is in the line, in bytes.
    pub at: Range<usize>,
    pub to: T,
}

struct Word {
    at: Range<usize>,
    folded: String,
}

impl<T: Copy> Names<T> {
    /// If two pages have the same name, the first one is meant.
    pub fn new<'a>(pages: impl IntoIterator<Item = (&'a PageRow, T)>) -> Self {
        let mut names: HashMap<String, Vec<Name<T>>> = HashMap::new();
        let mut former = Vec::new();
        // Many texts have a word such as “mail” in them, and do not mean what the AI should do about it.
        for (page, to) in pages.into_iter().filter(|(page, _)| !page.cover.is_instructions()) {
            add(&mut names, &page.cover.name, page.cover.name.starts_with(char::is_uppercase), to);
            former.extend(page.former.iter().map(|name| (name, to)));
        }
        // What is called so now comes before what was called so once.
        for (name, to) in former {
            add(&mut names, name, true, to);
        }
        for names in names.values_mut() {
            names.sort_by_key(|name| std::cmp::Reverse(name.rest.len()));
        }
        Self(names)
    }

    /// The names in each of these lines, which are one page in their order. Not in headings, links and code.
    pub fn in_lines<'a>(&self, lines: impl IntoIterator<Item = &'a str>) -> Vec<Vec<Mention<T>>> {
        let mut is_code = false;
        let in_line = |line: &str| {
            let is_fence = line.trim_start().starts_with("```");
            let is_prose = !is_code && !is_fence && heading(line).is_none();
            is_code ^= is_fence;
            if is_prose { self.in_line(line) } else { Vec::new() }
        };
        lines.into_iter().map(in_line).collect()
    }

    fn in_line(&self, line: &str) -> Vec<Mention<T>> {
        let mut found = Vec::new();
        for part in prose(line) {
            let words = words(line, part);
            let mut rest = &words[..];
            while let Some(first) = rest.first() {
                let mut names = self.0.get(&first.folded).into_iter().flatten();
                let Some(name) = names.find(|name| name.is_at(line, rest)) else {
                    rest = &rest[1..];
                    continue;
                };
                let at = first.at.start..rest[name.rest.len()].at.end;
                rest = &rest[name.rest.len() + 1..];
                if !is_part_of_a_word(line, &at) {
                    found.push(Mention { at, to: name.to });
                }
            }
        }
        found
    }
}

impl<T> Name<T> {
    fn is_at(&self, line: &str, words: &[Word]) -> bool {
        if self.rest.is_empty() {
            return !self.is_capital || !line[words[0].at.clone()].starts_with(char::is_lowercase);
        }
        words.len() > self.rest.len()
            && self.rest.iter().zip(words.windows(2)).all(|((before, word), pair)| {
                let between = line[pair[0].at.end..pair[1].at.start].trim();
                pair[1].folded == *word && (between.is_empty() || between == before)
            })
    }
}

/// As in “Emma-Lou” and `Emma.jpg`.
fn is_part_of_a_word(line: &str, at: &Range<usize>) -> bool {
    let is_joined = |next: Option<char>, after: Option<char>| {
        next.is_some_and(|next| "-._".contains(next)) && after.is_some_and(char::is_alphanumeric)
    };
    let (mut before, mut behind) = (line[..at.start].chars().rev(), line[at.end..].chars());
    is_joined(before.next(), before.next()) || is_joined(behind.next(), behind.next())
}

fn add<T>(names: &mut HashMap<String, Vec<Name<T>>>, name: &str, is_capital: bool, to: T) {
    let words = words(name, 0..name.len());
    let Some(first) = words.first() else { return };
    let letters: usize = words.iter().map(|word| word.folded.chars().count()).sum();
    let shortest = if name.contains(is_unspaced) { SHORTEST_UNSPACED } else { SHORTEST };
    let is_number = words.iter().all(|word| word.folded.bytes().all(|letter| letter.is_ascii_digit()));
    if letters < shortest || is_number {
        return;
    }
    let rest =
        words.windows(2).map(|pair| (name[pair[0].at.end..pair[1].at.start].trim().to_owned(), pair[1].folded.clone()));
    let rest: Vec<(String, String)> = rest.collect();
    let same = names.entry(first.folded.clone()).or_default();
    if !same.iter().any(|name| name.rest == rest) {
        same.push(Name { rest, is_capital, to });
    }
}

fn words(text: &str, within: Range<usize>) -> Vec<Word> {
    let mut places: Vec<Range<usize>> = Vec::new();
    let mut is_inside = false;
    for (at, letter) in text[within.clone()].char_indices() {
        let at = within.start + at;
        let end = at + letter.len_utf8();
        let is_alone = is_unspaced(letter);
        match places.last_mut() {
            Some(word) if is_combining_mark(letter) && word.end == at => word.end = end,
            Some(word) if is_inside && !is_alone && letter.is_alphanumeric() => word.end = end,
            _ if letter.is_alphanumeric() => {
                places.push(at..end);
                is_inside = !is_alone;
            }
            _ => is_inside = false,
        }
    }
    places.into_iter().map(|at| Word { folded: Folded::new(&text[at.clone()]).text, at }).collect()
}

/// Whether this writing has no spaces between words, as in Chinese, Japanese and Thai. Then every letter is a word here.
fn is_unspaced(letter: char) -> bool {
    matches!(letter,
        '\u{0e00}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{3040}'..='\u{30ff}'
        | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}

/// The parts of a line without links, code and addresses.
fn prose(line: &str) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let (mut from, mut at) = (0, 0);
    while let Some(letter) = line[at..].chars().next() {
        let is_start = line[..at].chars().next_back().is_none_or(|before| !before.is_alphanumeric());
        match other(&line[at..], is_start) {
            Some(length) => {
                parts.push(from..at);
                at += length;
                from = at;
            }
            None => at += letter.len_utf8(),
        }
    }
    parts.push(from..line.len());
    parts.retain(|part| !part.is_empty());
    parts
}

/// How long what begins here is, if it is no prose.
fn other(rest: &str, is_start_of_word: bool) -> Option<usize> {
    let up_to = |end: &str, from: usize| Some(from + rest.get(from..)?.find(end)? + end.len());
    if rest.starts_with("[[") {
        return up_to("]]", 2);
    }
    if rest.starts_with('`') {
        return up_to("`", 1);
    }
    if rest.starts_with('[') {
        let target = up_to("](", 1)?;
        return (!rest[1..target].contains('[')).then(|| up_to(")", target)).flatten();
    }
    let word = rest.split(char::is_whitespace).next().filter(|_| is_start_of_word)?;
    (word.contains("://") || word.contains('@') || word.starts_with("www.")).then_some(word.len())
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::page::Cover;

    fn page(name: &str, former: &[&str]) -> PageRow {
        PageRow {
            id: Uuid::nil(),
            cover: Cover::new("", name),
            known_as: name.to_lowercase(),
            former: former.iter().map(|name| (*name).into()).collect(),
            version: 1,
            added_by: None,
        }
    }

    #[test]
    fn names_of_pages_are_found_in_the_words() {
        let pages = [
            page("Emma", &[]),
            page("The cabin", &["summer house"]),
            page("Will", &[]),
            page("Emma Berg", &[]),
            page("Dr. Hill", &[]),
            page("Tax: 2026", &[]),
            page("2026", &[]),
            page("Os", &[]),
            page("Bjørnøya", &[]),
            page("エマ", &[]),
        ];
        let names = Names::new(pages.iter().map(|page| (page, page.cover.name.as_str())));
        let found = |line: &str| -> Vec<(String, &str)> {
            let mentions = names.in_lines([line]).remove(0);
            mentions.into_iter().map(|mention| (line[mention.at].to_owned(), mention.to)).collect()
        };
        for (line, wanted) in [
            ("Emma's bike is at the cabin", &[("Emma", "Emma"), ("the cabin", "The cabin")][..]),
            ("**Emma**, Emma-Lou, Emma.jpg and Emmanuel.", &[("Emma", "Emma")]),
            ("Emma Berg will come. Will comes too", &[("Emma Berg", "Emma Berg"), ("Will", "Will")]),
            ("Ask Dr Hill or dr. Hill", &[("Dr Hill", "Dr. Hill"), ("dr. Hill", "Dr. Hill")]),
            ("See the, cabin and Tax: 2026 in 2026", &[("Tax: 2026", "Tax: 2026")]),
            ("The Summer House is not a summer-house of ours", &[("Summer House", "The cabin")]),
            ("| BJØRNØYA | os |", &[("BJØRNØYA", "Bjørnøya")]),
            ("明日エマは学校", &[("エマ", "エマ")]),
            ("[[Emma]], [[Will|Emma]], `Emma`, [Emma](https://emma.example/Emma)", &[]),
            ("https://a.example/Emma emma@Emma.example www.Emma.example", &[]),
            ("## Emma", &[]),
        ] {
            let wanted: Vec<(String, &str)> = wanted.iter().map(|(words, page)| ((*words).into(), *page)).collect();
            assert_eq!(found(line), wanted, "{line}");
        }
        let lines = names.in_lines(["```", "Emma", "```", "Emma"]);
        assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [0, 0, 0, 1]);
    }
}
