//! Pages as Markdown, the way people and other programs read and change them.
//!
//! A page is a list of lines. A footnote behind a line says where it is known from. The texts of the footnotes stand at the
//! end and are made anew every time, so whatever somebody writes there does not count.

use std::collections::BTreeSet;

/// A line of a page as somebody wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Written {
    pub text: String,
    /// There is an empty line before it.
    pub gap: bool,
    /// The footnotes behind it.
    pub notes: Vec<u32>,
}

/// Two lines are more or less the same from here on, and the second is the first after somebody has changed it.
const ALIKE: f64 = 0.4;

/// Headings hold the lines below them together, and say nothing by themselves.
pub fn heading(text: &str) -> Option<usize> {
    let level = text.bytes().take_while(|letter| *letter == b'#').count();
    ((1..=6).contains(&level) && text[level..].starts_with(' ')).then_some(level)
}

pub fn read(text: &str) -> Vec<Written> {
    let mut lines: Vec<Written> = Vec::new();
    let mut gap = false;
    let mut in_code = false;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            gap = true;
            continue;
        }
        if !in_code && is_definition(line) {
            continue;
        }
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        }
        let (text, notes) = without_notes(line);
        if !text.trim().is_empty() {
            lines.push(Written { text, gap: gap && !lines.is_empty(), notes });
            gap = false;
        }
    }
    lines
}

/// `[^1]: where it is known from`
fn is_definition(line: &str) -> bool {
    line.strip_prefix("[^").and_then(|rest| rest.split_once("]:")).is_some_and(|(name, _)| !name.contains(['[', ']']))
}

/// Takes the footnotes out of a line, wherever they stand.
pub fn without_notes(line: &str) -> (String, Vec<u32>) {
    let (mut text, mut notes) = (String::new(), Vec::new());
    let mut rest = line;
    while let Some((before, after)) = rest.split_once("[^") {
        let note = after.split_once(']').and_then(|(number, after)| Some((number.parse::<u32>().ok()?, after)));
        match note {
            Some((number, after)) => {
                let is_first = notes.is_empty() || !before.trim().is_empty();
                text.push_str(if is_first { before.trim_end_matches(' ') } else { "" });
                if !notes.contains(&number) {
                    notes.push(number);
                }
                rest = after;
            }
            None => {
                text.push_str(before);
                text.push_str("[^");
                rest = after;
            }
        }
    }
    text.push_str(rest);
    (text.trim_end().to_owned(), notes)
}

/// A line with its footnotes. The last bar of a table stays the last.
pub fn with_notes(text: &str, notes: &[u32]) -> String {
    if notes.is_empty() {
        return text.to_owned();
    }
    let marks: String = notes.iter().map(|note| format!("[^{note}]")).collect();
    match text.strip_suffix('|').filter(|_| text.trim_start().starts_with('|')) {
        Some(row) => format!("{} {marks} |", row.trim_end()),
        None => format!("{text} {marks}"),
    }
}

/// The other way round. `definitions` are the texts of the footnotes, from the first one on.
pub fn write<'a>(lines: impl IntoIterator<Item = &'a Written>, definitions: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        if line.gap && !text.is_empty() {
            text.push('\n');
        }
        text += &with_notes(&line.text, &line.notes);
        text.push('\n');
    }
    if !definitions.is_empty() {
        text.push('\n');
    }
    for (n, definition) in definitions.iter().enumerate() {
        text += &format!("[^{}]: {definition}\n", n + 1);
    }
    text
}

/// What somebody did with a page. The numbers are places in the page before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Remove(usize),
    /// Another text for the same line.
    Replace(usize, Written),
    /// New lines behind this one, or at the very beginning.
    Add(Option<usize>, Vec<Written>),
}

/// The smallest change that makes one page of the other.
pub fn difference(before: &[Written], after: &[Written]) -> Vec<Change> {
    let is_same = |a: &Written, b: &Written| a.text == b.text && as_set(&a.notes) == as_set(&b.notes) && a.gap == b.gap;
    let start = before.iter().zip(after).take_while(|(a, b)| is_same(a, b)).count();
    let (rest_before, rest_after) = (&before[start..], &after[start..]);
    let end = rest_before.iter().rev().zip(rest_after.iter().rev()).take_while(|(a, b)| is_same(a, b)).count();
    let (a, b) = (&rest_before[..rest_before.len() - end], &rest_after[..rest_after.len() - end]);

    // How many lines the rests from here on have in common.
    let mut common = vec![vec![0_u32; b.len() + 1]; a.len() + 1];
    for (n, one) in a.iter().enumerate().rev() {
        for (m, other) in b.iter().enumerate().rev() {
            common[n][m] = match is_same(one, other) {
                true => common[n + 1][m + 1] + 1,
                false => common[n + 1][m].max(common[n][m + 1]),
            };
        }
    }
    let mut changes = Vec::new();
    let (mut n, mut m) = (0, 0);
    let (mut gone, mut new) = (Vec::new(), Vec::new());
    loop {
        let both = n < a.len() && m < b.len();
        let is_kept = both && is_same(&a[n], &b[m]);
        if is_kept || (n == a.len() && m == b.len()) {
            pair(before, start + n, &mut gone, &mut new, &mut changes);
            if !is_kept {
                return changes;
            }
            (n, m) = (n + 1, m + 1);
        } else if n < a.len() && (m == b.len() || common[n + 1][m] >= common[n][m + 1]) {
            gone.push(start + n);
            n += 1;
        } else {
            new.push(b[m].clone());
            m += 1;
        }
    }
}

fn as_set(notes: &[u32]) -> BTreeSet<u32> {
    notes.iter().copied().collect()
}

/// Between two lines that stayed, some are gone and some are new. The ones that are alike are the same line.
fn pair(before: &[Written], next: usize, gone: &mut Vec<usize>, new: &mut Vec<Written>, changes: &mut Vec<Change>) {
    let mut behind = gone.first().copied().unwrap_or(next).checked_sub(1);
    let mut gone = std::mem::take(gone).into_iter().peekable();
    let mut added = Vec::new();
    for line in std::mem::take(new) {
        let rest: Vec<usize> = gone.clone().collect();
        let alike = |at: &usize| {
            before[*at].text == line.text || strsim::normalized_levenshtein(&before[*at].text, &line.text) >= ALIKE
        };
        let Some(same) = rest.into_iter().find(alike) else {
            added.push(line);
            continue;
        };
        if !added.is_empty() {
            changes.push(Change::Add(behind, std::mem::take(&mut added)));
        }
        while let Some(at) = gone.next_if(|at| *at < same) {
            changes.push(Change::Remove(at));
        }
        gone.next();
        changes.push(Change::Replace(same, line));
        behind = Some(same);
    }
    if !added.is_empty() {
        changes.push(Change::Add(behind, added));
    }
    changes.extend(gone.map(Change::Remove));
}

/// What a text links to, written as `[[name]]` or `[[name|other words]]`.
pub fn links(text: &str) -> BTreeSet<String> {
    let inside = text.split("[[").skip(1).filter_map(|rest| rest.split_once("]]").map(|(inside, _)| inside));
    let names = inside.map(|inside| inside.split('|').next().unwrap_or_default().trim());
    names.filter(|name| !name.is_empty() && name.len() <= 120 && !name.contains('\n')).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "\
## Shoes
Size 38 since the autumn. [^1][^2]
- likes [[football]] [^2]

| what | size |
|---|---|
| boots | 39 [^3] |

[^1]: “38 now”, Anna, 3 October 2026
[^2]: An invoice
[^3]: Anna
";

    #[test]
    fn a_page_comes_back_as_it_was() {
        let lines = read(PAGE);
        assert_eq!(lines.len(), 6);
        assert_eq!((lines[1].text.as_str(), &lines[1].notes[..]), ("Size 38 since the autumn.", &[1, 2][..]));
        assert_eq!((lines[5].text.as_str(), &lines[5].notes[..]), ("| boots | 39 |", &[3][..]));
        assert!(lines[3].gap && !lines[4].gap);
        let definitions = ["“38 now”, Anna, 3 October 2026", "An invoice", "Anna"].map(str::to_owned);
        assert_eq!(write(&lines, &definitions), PAGE);
    }

    /// Does what the changes say, as somebody would who has only them.
    fn apply(before: &[Written], changes: &[Change]) -> Vec<Written> {
        let mut lines: Vec<Vec<Written>> = before.iter().map(|line| vec![line.clone()]).collect();
        let mut first = Vec::new();
        let mut behind: Vec<Vec<Written>> = vec![Vec::new(); before.len()];
        for change in changes {
            match change {
                Change::Remove(at) => lines[*at].clear(),
                Change::Replace(at, line) => lines[*at] = vec![line.clone()],
                Change::Add(None, new) => first.extend(new.clone()),
                Change::Add(Some(at), new) => behind[*at].extend(new.clone()),
            }
        }
        first
            .into_iter()
            .chain(lines.into_iter().zip(behind).flat_map(|(line, behind)| [line, behind].concat()))
            .collect()
    }

    #[test]
    fn the_difference_leads_from_one_page_to_the_other() {
        let page =
            |lines: &str| lines.split(' ').filter(|l| !l.is_empty()).map(|l| read(l).remove(0)).collect::<Vec<_>>();
        for (before, after) in [
            ("", "one two"),
            ("one two", ""),
            ("one two three", "one 2 three"),
            ("breakfast lunch dinner", "breakfast brunch lunches dinner supper"),
            ("a b c d e f", "x b y y d f g"),
            ("same same same", "same other same"),
        ] {
            let (before, after) = (page(before), page(after));
            let changes = difference(&before, &after);
            assert_eq!(apply(&before, &changes), after, "{changes:?}");
        }
        let changes = difference(&read("Size 38 [^1]\nRed"), &read("Size 39\nRed"));
        assert_eq!(changes, [Change::Replace(0, Written { text: "Size 39".into(), ..Written::default() })]);
        assert_eq!(difference(&read(PAGE), &read(PAGE)), []);
    }

    #[test]
    fn links_are_found() {
        let text = "[[Emma]] plays with [[football club|the club]], see [[ ]] and [[unfinished\n and [single].";
        assert_eq!(links(text).into_iter().collect::<Vec<_>>(), ["Emma", "football club"]);
    }
}
