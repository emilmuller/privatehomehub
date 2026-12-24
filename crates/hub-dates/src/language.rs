//! Lets people write events in their own language.
//!
//! The reader knows English. The words for time of another language are therefore put into English before it reads, and
//! [`Rewritten`] remembers where each of them came from, so everything people see is still what they wrote.
//!
//! A language is a text file in `languages`, with these sections:
//! - `[signs]` are patterns that show that a text is in this language.
//! - `[words]` only exist in this language, so they are signs too.
//! - `[common]` are words that mean something else in English.
//! - `[endings]` are for languages that write words together. They also match whole words.
//! - `[birthday]` are the words for it, after a name.
//! - `[phrases]` are patterns that are tried from top to bottom, after the words. A `{class}` finds any of its words,
//!   and `{weekday}`, `{month}`, `{feast}` and `{when}` find what already is in English. In what replaces a phrase, `$1`
//!   is what the first group found, as it was written, and `#1` is what it means. `#1-` is one hour less, and `#1th` is
//!   the first, second or third.
//! - Any other section is a class of words, with what each of them means.

use std::{collections::HashMap, sync::LazyLock};

use regex::{Regex, RegexBuilder};

use crate::{
    catalogue,
    rewrite::{MONTH, Piece, Rewritten, Template, WEEKDAY},
};

static LANGUAGES: LazyLock<Vec<Language>> =
    LazyLock::new(|| vec![Language::parse(include_str!("languages/norwegian.txt"))]);

struct Language {
    signs: Regex,
    words: HashMap<String, String>,
    common: HashMap<String, String>,
    endings: Vec<(String, String)>,
    birthday: Regex,
    classes: Classes,
    phrases: Vec<(Regex, Template)>,
}

type Classes = HashMap<String, HashMap<String, String>>;

/// Puts a text into English if it is in one of the other languages. The names are those of people, which are never words.
pub(crate) fn translate(text: &mut Rewritten, names: &[String]) {
    for language in LANGUAGES.iter() {
        language.translate(text, names);
    }
}

impl Language {
    fn parse(source: &str) -> Self {
        let mut sections: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut section = "";
        for line in source.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
            match line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
                Some(name) => section = name,
                None => sections.entry(section).or_default().push(line),
            }
        }
        let mut take = |name| sections.remove(name).unwrap_or_default();
        let meanings = |lines: &[&str]| -> HashMap<String, String> {
            let lines = lines.iter().filter_map(|line| line.rsplit_once(" = "));
            lines
                .flat_map(|(words, means)| words.split(',').map(move |word| (word.trim().to_lowercase(), means.into())))
                .collect()
        };
        let (signs, words, common) = (take("signs"), meanings(&take("words")), meanings(&take("common")));
        let mut endings: Vec<_> = meanings(&take("endings")).into_iter().collect();
        endings.sort_unstable();
        let (birthday, phrases) = (take("birthday").join("|"), take("phrases"));
        let classes: Classes = sections.iter().map(|(name, lines)| ((*name).to_owned(), meanings(lines))).collect();

        let mut patterns = Patterns { macros: english(), groups: 0 };
        for (name, words) in &classes {
            let digits = (name == "number").then_some(r"\d{1,3}");
            patterns.macros.push((name.clone(), any_of(words.keys().map(String::as_str), digits), true));
        }
        let own = any_of(words.keys().map(String::as_str), None);
        let signs =
            signs.iter().map(|sign| patterns.expand(sign)).chain([own, birthday.clone()]).collect::<Vec<_>>().join("|");
        let phrases = phrases.iter().map(|line| {
            let (from, to) = line.rsplit_once(" = ").expect("a phrase says what it means");
            (patterns.compile(from), Template::new(to))
        });
        Self {
            phrases: phrases.collect(),
            signs: whole_words(&signs),
            birthday: whole_words(&format!(r"([\p{{L}}-]+)(?: sin| sitt|['\u{{2019}}]s?)? (?:{birthday})")),
            words,
            common,
            endings,
            classes,
        }
    }

    fn translate(&self, text: &mut Rewritten, names: &[String]) {
        if !self.signs.is_match(text.text()) {
            return;
        }
        static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}+").expect("a valid pattern"));
        text.replace_all(&WORD, |found| {
            let word = found[0].to_lowercase();
            let is_name = found[0].starts_with(char::is_uppercase) && names.contains(&word);
            let known = self.words.get(&word).or_else(|| self.common.get(&word)).or_else(|| self.ending(&word));
            let known = known.filter(|_| !is_name)?;
            Some(vec![Piece::new(known.as_str(), found.get(0)?.range())])
        });
        text.replace_all(&self.birthday, |found| {
            let (whole, name) = (found.get(0)?.range(), found.get(1)?);
            let written = name.as_str().to_lowercase();
            if !name.as_str().starts_with(char::is_uppercase) && !names.iter().any(|name| written.starts_with(name)) {
                return None;
            }
            // Emmas is Emma's, but Jonas can be a name.
            let shorter = written.strip_suffix('s').filter(|_| !names.contains(&written));
            let end = name.start() + shorter.map_or(name.len(), |_| name.len() - 1);
            Some(vec![Piece::Kept(name.start()..end), Piece::new("'s birthday", end..whole.end)])
        });
        for (pattern, template) in &self.phrases {
            text.replace_all(pattern, |found| {
                Some(template.fill(found, |group, written| {
                    let class = pattern.capture_names().nth(group).flatten().and_then(|name| name.rsplit_once('_'));
                    self.meaning(class.map(|(class, _)| class), written)
                }))
            });
        }
    }

    /// A word written together with others: `julemiddag` is a dinner. `Ettermiddag` is a word of its own.
    fn ending(&self, word: &str) -> Option<&String> {
        let own = self.classes.values().any(|class| class.contains_key(word));
        let (_, means) = self.endings.iter().filter(|_| !own).find(|(ending, _)| word.ends_with(ending))?;
        Some(means)
    }

    /// The meaning of a word in its class, or in any if the phrase does not say which.
    fn meaning(&self, class: Option<&str>, written: &str) -> String {
        let word = written.to_lowercase();
        let found = match class {
            Some(class) => self.classes.get(class).and_then(|class| class.get(&word)),
            None => self.classes.values().find_map(|class| class.get(&word)),
        };
        found.cloned().unwrap_or(word)
    }
}

/// What the names in curly brackets stand for, and whether they are groups.
struct Patterns {
    macros: Vec<(String, String, bool)>,
    groups: usize,
}

impl Patterns {
    fn expand(&mut self, pattern: &str) -> String {
        let mut pattern = pattern.to_owned();
        for (name, stands_for, is_group) in &self.macros {
            let written = format!("{{{name}}}");
            while let Some(at) = pattern.find(&written) {
                self.groups += 1;
                let with = if *is_group {
                    // Two groups cannot have the same name.
                    format!("(?P<{name}_{}>{stands_for})", self.groups)
                } else {
                    format!("(?:{stands_for})")
                };
                pattern.replace_range(at..at + written.len(), &with);
            }
        }
        pattern
    }

    fn compile(&mut self, pattern: &str) -> Regex {
        whole_words(&self.expand(pattern))
    }
}

/// What can be asked for in every language, because it is in English by then.
fn english() -> Vec<(String, String, bool)> {
    let feasts = any_of(catalogue::all().iter().flat_map(|day| day.names).copied(), None);
    let when = [
        r"(?:the |on |at |in |all |every )*(?:\d\S*|{weekday}s?|{month}|{feast}|[\p{L}-]+['\u{2019}]s birthday",
        r"|(?:this|next) \p{L}+|today|tomorrow|tonight|a week|first|second|third|fourth|last|half|quarter",
        r"|twenty-five|twenty|ten|five|noon|midnight|full moon|new moon|the)",
    ];
    let list = [("when", when.concat()), ("weekday", WEEKDAY.into()), ("month", MONTH.into()), ("feast", feasts)];
    list.map(|(name, pattern)| (name.to_owned(), pattern, false)).into()
}

/// The longest first, so that no word hides another that begins with it.
fn any_of<'a>(words: impl Iterator<Item = &'a str>, digits: Option<&str>) -> String {
    let mut words: Vec<String> = words.map(regex::escape).collect();
    words.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    words.extend(digits.map(Into::into));
    words.join("|")
}

fn whole_words(pattern: &str) -> Regex {
    let pattern = format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}");
    // Every phrase knows many words.
    RegexBuilder::new(&pattern).case_insensitive(true).size_limit(1 << 26).build().expect("a valid pattern")
}
