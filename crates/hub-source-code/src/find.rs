//! Finds where in the source code something is, by words that somebody would use for it.
//!
//! What people see in the app stands there in quotes, and what something is for in the comments. Both say more about a
//! question than the names in the code around them, so they count more. The best places are those where many of the words
//! are close together, the rare ones above all.

use std::{collections::BTreeMap, ops::Range};

use aho_corasick::{AhoCorasick, MatchKind};

use crate::{Code, File, is_below};

/// Files that come with their places. All others are only named.
const MOST_FILES: usize = 12;
/// Of the best files, more is shown than of the others.
const BEST: usize = 4;
const MOST_PLACES: usize = 3;
/// Of the only file that somebody looks in.
const PLACES_OF_ONE: usize = 12;
/// Lines of a place that are shown.
const MOST_LINES: usize = 4;
/// Of what the best line of a place says about the question, another one has to say so much to be shown.
const ENOUGH: f32 = 0.4;
/// Bytes of a line that are shown.
const LONGEST_LINE: usize = 260;
/// Lines without any of the words that a place can go on over, and how long it gets at most.
const GAP: usize = 6;
const LONGEST_PLACE: usize = 24;
/// Of all that is in a file, so much counts besides its best place.
const REST: f32 = 0.1;

/// How much it says that a word stands there.
const IN_A_NAME: f32 = 1.;
const IN_A_COMMENT: f32 = 2.;
const IN_QUOTES: f32 = 2.;
const ON_A_SCREEN: f32 = 3.;
/// In the name of the file or of a folder that it is in.
const IN_THE_PATH: f32 = 2.;

/// They say nothing about what somebody is looking for.
const SMALL_WORDS: &[&str] = &[
    "a", "an", "and", "any", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "get", "has", "have",
    "how", "i", "if", "in", "is", "it", "its", "me", "my", "not", "of", "on", "or", "our", "so", "that", "the",
    "their", "them", "there", "they", "this", "to", "was", "we", "what", "when", "where", "which", "who", "why",
    "will", "with", "you", "your",
];

/// Where these words are.
#[derive(Debug)]
pub struct Finds<'a> {
    /// The best first.
    pub found: Vec<Found<'a>>,
    /// Other files that have some of the words, the best first.
    pub others: Vec<&'a str>,
}

#[derive(Debug)]
pub struct Found<'a> {
    pub file: &'a File,
    /// In the order of the file.
    pub places: Vec<Place>,
}

/// Lines that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Those with one of the words, counted from 1. A long one is cut to what is around the word.
    pub lines: Vec<(usize, String)>,
}

/// A line that has some of the words.
struct Line {
    nr: usize,
    /// Where it begins and ends in the text.
    from: usize,
    to: usize,
    /// Where the first word is in it.
    at: usize,
    /// How much each word counts there.
    words: Vec<(usize, f32)>,
}

impl Code {
    /// Where these words are, in any file below this folder. Words in quotes only count when they stand together.
    pub fn find(&self, words: &str, below: &str) -> Finds<'_> {
        let words = parse(words);
        let patterns: Vec<(usize, &str)> = words
            .iter()
            .enumerate()
            .flat_map(|(nr, forms)| forms.iter().map(move |form| (nr, form.as_str())))
            .collect();
        let search = AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .ascii_case_insensitive(true)
            .build(patterns.iter().map(|(_, form)| form));
        let nothing = Finds { found: Vec::new(), others: Vec::new() };
        let Ok(search) = search else { return nothing };
        let word = |pattern: usize| patterns[pattern].0;

        let mut hits: Vec<(&File, Vec<Line>, Vec<usize>)> = Vec::new();
        for file in self.files.iter().filter(|file| is_below(&file.path, below) || file.path == below) {
            let lines = lines(file, &search, word);
            let mut in_path: Vec<usize> = matches(&file.path, &search).map(|(pattern, _)| word(pattern)).collect();
            in_path.sort_unstable();
            in_path.dedup();
            if !lines.is_empty() || !in_path.is_empty() {
                hits.push((file, lines, in_path));
            }
        }
        // What is nearly everywhere says little.
        let mut files_with = vec![0_usize; words.len()];
        for (_, lines, in_path) in &hits {
            let mut has = vec![false; words.len()];
            let all = lines.iter().flat_map(|line| &line.words).map(|(word, _)| *word);
            all.chain(in_path.iter().copied()).for_each(|word| has[word] = true);
            files_with.iter_mut().zip(has).for_each(|(count, has)| *count += usize::from(has));
        }
        let all = self.files.len() as f32;
        let rare: Vec<f32> = files_with.iter().map(|count| (1. + all / (*count as f32 + 1.)).ln()).collect();
        let worth =
            |lines: &[Line]| best(lines, words.len()).iter().zip(&rare).map(|(weight, rare)| weight * rare).sum();

        let mut ranked: Vec<(f32, &File, Vec<Line>)> = hits
            .into_iter()
            .map(|(file, lines, in_path)| {
                let places = places(&lines).into_iter().map(|place| worth(&lines[place]));
                let in_path: f32 = in_path.iter().map(|word| rare[*word] * IN_THE_PATH).sum();
                let score = places.fold(0., f32::max) + REST * worth(&lines) + in_path;
                (score, file, lines)
            })
            .collect();
        ranked.sort_by(|(one, a, _), (other, b, _)| other.total_cmp(one).then_with(|| a.path.cmp(&b.path)));
        let is_one = self.file(below).is_some();
        let others = ranked.split_off(ranked.len().min(MOST_FILES));
        let found = ranked.into_iter().enumerate().map(|(nr, (_, file, lines))| {
            let mut places = places(&lines);
            let value = |place: &Range<usize>| worth(&lines[place.clone()]);
            places.sort_by(|one, other| value(other).total_cmp(&value(one)));
            places.truncate(match nr {
                _ if is_one => PLACES_OF_ONE,
                0..BEST => MOST_PLACES,
                _ => 1,
            });
            places.sort_by_key(|place| place.start);
            Found { file, places: places.into_iter().map(|place| shown(file, &lines[place], &worth)).collect() }
        });
        Finds { found: found.collect(), others: others.into_iter().map(|(_, file, _)| file.path.as_str()).collect() }
    }
}

/// How much each of so many words counts at most in these lines.
fn best(lines: &[Line], words: usize) -> Vec<f32> {
    let mut best = vec![0.; words];
    for (word, weight) in lines.iter().flat_map(|line| &line.words) {
        best[*word] = f32::max(best[*word], *weight);
    }
    best
}

/// Which of the lines belong together.
fn places(lines: &[Line]) -> Vec<Range<usize>> {
    let mut places: Vec<Range<usize>> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        match places.last_mut() {
            Some(place)
                if line.nr - lines[place.end - 1].nr <= GAP + 1 && line.nr - lines[place.start].nr < LONGEST_PLACE =>
            {
                place.end = at + 1;
            }
            _ => places.push(at..at + 1),
        }
    }
    places
}

fn shown(file: &File, lines: &[Line], worth: &impl Fn(&[Line]) -> f32) -> Place {
    let value = |line: &Line| worth(std::slice::from_ref(line));
    let mut best: Vec<(f32, &Line)> = lines.iter().map(|line| (value(line), line)).collect();
    best.sort_by(|(one, _), (other, _)| other.total_cmp(one));
    let enough = best.first().map_or(0., |(best, _)| best * ENOUGH);
    best.retain(|(worth, _)| *worth >= enough);
    best.truncate(MOST_LINES);
    best.sort_by_key(|(_, line)| line.nr);
    Place { lines: best.into_iter().map(|(_, line)| (line.nr, cut(&file.text[line.from..line.to], line.at))).collect() }
}

/// The part of a line that is around this place.
fn cut(line: &str, at: usize) -> String {
    let front = line.len() - line.trim_start().len();
    let line_end = line.trim_end();
    if line_end.len() - front <= LONGEST_LINE {
        return line_end[front..].to_owned();
    }
    let begin = line.floor_char_boundary(at.saturating_sub(LONGEST_LINE / 3).max(front));
    let end = line.floor_char_boundary((begin + LONGEST_LINE).min(line_end.len()));
    let before = if begin > front { "…" } else { "" };
    let after = if end < line_end.len() { "…" } else { "" };
    format!("{before}{}{after}", line[begin..end].trim())
}

/// Every place where one of the patterns begins like a word does.
fn matches<'a>(text: &'a str, search: &'a AhoCorasick) -> impl Iterator<Item = (usize, usize)> + 'a {
    let bytes = text.as_bytes();
    search.find_iter(text).filter_map(move |found| {
        let (start, end) = (found.start(), found.end());
        // `takeTurns` and `Take_turns` are two words.
        let begins = start == 0
            || !bytes[start - 1].is_ascii_alphanumeric()
            || !bytes[start - 1].is_ascii_uppercase() && bytes[start].is_ascii_uppercase();
        let is_word = begins && (end - start > SHORT || ends(&bytes[end..]));
        is_word.then_some((found.pattern().as_usize(), start))
    })
}

/// Of so few letters, a word is often the beginning of another one, such as `add` and `address`, or `every`
/// and `everything`.
const SHORT: usize = 5;

/// Whether nothing goes on after a short word but its ending.
fn ends(rest: &[u8]) -> bool {
    let more = &rest[..rest.iter().take_while(|byte| byte.is_ascii_lowercase()).count()];
    matches!(more, b"" | b"s" | b"es" | b"d" | b"ed" | b"r" | b"er" | b"ing" | b"n")
}

/// The lines of a file that have some of the words.
fn lines(file: &File, search: &AhoCorasick, word: impl Fn(usize) -> usize) -> Vec<Line> {
    let text = file.text.as_str();
    let is_written = file.path.ends_with(".md");
    let has_more_quotes = file.path.ends_with("js") || file.path.ends_with(".html");
    let in_quotes = if is_a_screen(&file.path) { ON_A_SCREEN } else { IN_QUOTES };
    let mut lines: Vec<Line> = Vec::new();
    let (mut nr, mut counted) = (1, 0);
    for (pattern, at) in matches(text, search) {
        if lines.last().is_none_or(|line| at >= line.to) {
            nr += text.as_bytes()[counted..at].iter().filter(|byte| **byte == b'\n').count();
            counted = at;
            let from = text[..at].rfind('\n').map_or(0, |end| end + 1);
            let to = text[at..].find('\n').map_or(text.len(), |end| at + end);
            lines.push(Line { nr, from, to, at: at - from, words: Vec::new() });
        }
        let Some(line) = lines.last_mut() else { continue };
        let before = &text[line.from..at];
        let quotes = before.bytes().filter(|byte| match byte {
            b'"' => true,
            b'\'' | b'`' => has_more_quotes,
            _ => false,
        });
        let weight = match () {
            () if is_written || is_comment(before.trim_start()) => IN_A_COMMENT,
            () if quotes.count() % 2 == 1 => in_quotes,
            () => IN_A_NAME,
        };
        let word = word(pattern);
        match line.words.iter_mut().find(|(known, _)| *known == word) {
            Some((_, known)) => *known = known.max(weight),
            None => line.words.push((word, weight)),
        }
    }
    lines
}

fn is_comment(before: &str) -> bool {
    ["//", "/*", "* ", "--", "# "].iter().any(|mark| before.starts_with(mark)) || before.contains(" // ")
}

/// Whether people see what stands there in quotes.
fn is_a_screen(path: &str) -> bool {
    path.contains("-ui/") || path.contains("desktop/") || path.ends_with(".js")
}

/// Every word, in all forms that it could have.
fn parse(words: &str) -> Vec<Vec<String>> {
    let mut parsed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let is_quote = |c: char| matches!(c, '"' | '“' | '”' | '„' | '`');
    let mut small = Vec::new();
    // Every second part is in quotes, also if the last one never ends.
    for (nr, part) in words.split(is_quote).enumerate() {
        if nr % 2 == 1 {
            let together: Vec<&str> =
                part.split(|c: char| !c.is_alphanumeric()).filter(|one| !one.is_empty()).collect();
            if together.len() > 1 {
                parsed.insert(together.join(" "), written_together(&together));
                continue;
            }
        }
        for word in part.split(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '_' | '\'' | '’')) {
            let word = word.split(['\'', '’']).next().unwrap_or_default().trim_matches(['-', '_']);
            let together: Vec<&str> = word.split(['-', '_']).filter(|one| !one.is_empty()).collect();
            let key = together.join(" ").to_lowercase();
            match &together[..] {
                [] => {}
                [one] if one.chars().count() < 2 || SMALL_WORDS.contains(&key.as_str()) => small.push(key),
                [one] => _ = parsed.insert(key, forms(&one.to_lowercase())),
                _ => _ = parsed.insert(key, written_together(&together)),
            }
        }
    }
    if parsed.is_empty() {
        // Somebody may really look for one of these.
        parsed = small.into_iter().map(|word| (word.clone(), vec![word])).collect();
    }
    parsed.into_values().collect()
}

/// `take turns` is also `take_turns`, `take-turns` and `TakeTurns` in a name.
fn written_together(words: &[&str]) -> Vec<String> {
    [" ", "-", "_", ""].iter().map(|between| words.join(between).to_lowercase()).collect()
}

/// A word with what it is without its ending. Whatever begins like one of them is found.
fn forms(word: &str) -> Vec<String> {
    let mut forms = vec![word.to_owned()];
    let mut add = |form: String| {
        if form.len() > 2 && !forms.contains(&form) {
            forms.push(form);
        }
    };
    let long = |ending: &str| word.strip_suffix(ending).filter(|rest| rest.len() > 2);
    if let Some(rest) = long("ing").or_else(|| long("ed")) {
        // From `sharing` to `share`, and from `stopping` to `stop`.
        add(format!("{rest}e"));
        let mut letters = rest.chars().rev();
        let is_double = letters.next() == letters.next();
        add(rest.to_owned());
        if is_double {
            add(rest[..rest.len() - 1].to_owned());
        }
    } else if let Some(rest) = long("ies") {
        add(format!("{rest}y"));
    } else if let Some(rest) = ["xes", "shes", "ches", "sses"]
        .iter()
        .find_map(|ending| word.strip_suffix(ending).map(|_| &word[..word.len() - 2]))
    {
        add(rest.to_owned());
    } else if let Some(rest) = long("s").filter(|rest| !rest.ends_with('s')) {
        add(rest.to_owned());
    } else if let Some(rest) = long("e") {
        add(format!("{rest}ing"));
        add(format!("{rest}ion"));
    } else if let Some(rest) = long("y") {
        add(format!("{rest}ies"));
    }
    forms
}
