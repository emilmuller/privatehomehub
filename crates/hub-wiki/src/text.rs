//! Pages as Markdown, the way people and other programs read and change them.
//!
//! A page is a list of lines. A footnote behind a line says where it is known from. The texts of the footnotes stand at the
//! end and are made anew every time, so whatever somebody writes there does not count. A block of code is one line, however
//! long it is, because no part of it means anything alone.

use std::collections::BTreeSet;

use hub_protocol::{
    wiki::with_notes,
    wiki_data::{LiveBlock, Shows, closes, fence, live_values},
};
use markdown::{ParseOptions, mdast::Node};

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
/// More comparisons than this take too long. Then only lines with the same words are the same.
const MOST_COMPARISONS: usize = 40_000;

/// Headings hold the lines below them together, and say nothing by themselves.
pub fn heading(text: &str) -> Option<usize> {
    let level = text.bytes().take_while(|letter| *letter == b'#').count();
    ((1..=6).contains(&level) && text[level..].starts_with(' ')).then_some(level)
}

pub fn read(text: &str) -> Vec<Written> {
    let mut lines: Vec<Written> = Vec::new();
    let mut gap = false;
    let mut all = text.lines();
    while let Some(line) = all.next() {
        let line = line.trim_end();
        if line.is_empty() {
            gap = true;
            continue;
        }
        if is_definition(line) {
            continue;
        }
        let is_apart = gap && !lines.is_empty();
        if let Some(signs) = fence(line) {
            lines.push(Written { text: block(line, signs, &mut all), gap: is_apart, notes: Vec::new() });
            gap = false;
            continue;
        }
        let (text, notes) = without_notes(line);
        if !text.trim().is_empty() {
            lines.push(Written { text, gap: is_apart, notes });
            gap = false;
        } else if let Some(block) = lines.last_mut().filter(|before| is_code(&before.text)) {
            // There is no room for them behind the last line of code, so they stand below it.
            let new: Vec<u32> = notes.into_iter().filter(|note| !block.notes.contains(note)).collect();
            block.notes.extend(new);
        }
    }
    lines
}

/// A block of code with the line that begins it, up to the one that ends it.
fn block<'a>(first: &str, signs: (char, usize), rest: &mut impl Iterator<Item = &'a str>) -> String {
    let mut text = first.to_owned();
    let mut is_closed = false;
    while !is_closed && let Some(line) = rest.next() {
        text.push('\n');
        text += line.trim_end();
        is_closed = closes(line, signs);
    }
    if !is_closed {
        // Otherwise what comes next on the page would be code as well.
        let (sign, count) = signs;
        text = format!("{}\n{}", text.trim_end(), sign.to_string().repeat(count));
    }
    text
}

/// Whether the line is a block of code. Nothing in it is a link or the name of something.
pub fn is_code(line: &str) -> bool {
    fence(line).is_some()
}

/// The text without what it shows from the databases, which is a query and not something to read.
pub fn without_values(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut done = 0;
    for (at, _) in live_values(line) {
        text += &line[done..at.start];
        done = at.end;
    }
    text + &line[done..]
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

/// The other way round. `definitions` are the texts of the footnotes, from the first one on.
pub fn write<'a>(lines: impl IntoIterator<Item = &'a Written>, definitions: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        if line.gap && !text.is_empty() {
            text.push('\n');
        }
        text += &with_notes(&line.text, line.notes.iter().copied());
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

/// Nothing is above the first line, whatever was there before.
pub fn begin(lines: &mut [Written]) {
    if let Some(first) = lines.first_mut() {
        first.gap = false;
    }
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

/// Between two lines that stayed, some are gone and some are new. The ones that are most alike are the same line, as far
/// as that is possible without changing their order.
fn pair(before: &[Written], next: usize, gone: &mut Vec<usize>, new: &mut Vec<Written>, changes: &mut Vec<Change>) {
    let (gone, new) = (std::mem::take(gone), std::mem::take(new));
    let is_little = gone.len() * new.len() <= MOST_COMPARISONS;
    let alike = |one: usize, other: usize| {
        let (one, other) = (&before[gone[one]].text, &new[other].text);
        if one == other {
            return Some(2.0);
        }
        Some(strsim::sorensen_dice(one, other)).filter(|alike| is_little && *alike >= ALIKE)
    };
    // How alike the rests from here on are at best, and whether these two belong together then.
    let mut best = vec![vec![(0.0, false); new.len() + 1]; gone.len() + 1];
    for n in (0..gone.len()).rev() {
        for m in (0..new.len()).rev() {
            let apart = f64::max(best[n + 1][m].0, best[n][m + 1].0);
            let together = alike(n, m).map(|alike| alike + best[n + 1][m + 1].0).filter(|together| *together > apart);
            best[n][m] = (together.unwrap_or(apart), together.is_some());
        }
    }
    let mut pairs = Vec::new();
    let (mut n, mut m) = (0, 0);
    while n < gone.len() && m < new.len() {
        if best[n][m].1 {
            pairs.push((n, m));
            (n, m) = (n + 1, m + 1);
        } else if best[n + 1][m].0 >= best[n][m + 1].0 {
            n += 1;
        } else {
            m += 1;
        }
    }

    let mut behind = gone.first().copied().unwrap_or(next).checked_sub(1);
    let (all_gone, all_new) = (gone.len(), new.len());
    let (mut gone, mut new) = (gone.into_iter(), new.into_iter());
    let (mut n, mut m) = (0, 0);
    for (one, other) in pairs.into_iter().chain([(all_gone, all_new)]) {
        let added: Vec<Written> = new.by_ref().take(other - m).collect();
        if !added.is_empty() {
            changes.push(Change::Add(behind, added));
        }
        changes.extend(gone.by_ref().take(one - n).map(Change::Remove));
        if let (Some(at), Some(line)) = (gone.next(), new.next()) {
            changes.push(Change::Replace(at, line));
            behind = Some(at);
        }
        (n, m) = (one + 1, other + 1);
    }
}

/// What a text links to, written as `[[name]]` or `[[name|other words]]`.
pub fn links(text: &str) -> BTreeSet<String> {
    if is_code(text) {
        return BTreeSet::new();
    }
    let text = without_values(text);
    let inside = text.split("[[").skip(1).filter_map(|rest| rest.split_once("]]").map(|(inside, _)| inside));
    let names = inside.map(|inside| inside.split('|').next().unwrap_or_default().trim());
    names.filter(|name| !name.is_empty() && name.len() <= 120 && !name.contains('\n')).map(str::to_owned).collect()
}

/// The text as somebody reads it, with the words of a link and not how it is written.
pub fn without_links(text: &str) -> String {
    let mut read = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[[") {
        read += before;
        match after.split_once("]]").filter(|(inside, _)| !inside.contains('\n')) {
            Some((inside, behind)) => {
                read += inside.split_once('|').map_or(inside, |(_, words)| words);
                rest = behind;
            }
            None => {
                read += "[[";
                rest = after;
            }
        }
    }
    read + rest
}

/// The signs that a line begins with, such as those of a list or of a to-do.
pub fn marker(line: &str) -> &str {
    let after = |rest: &str| line.len() - rest.len();
    let words = line.trim_start();
    let number = words.trim_start_matches(|letter: char| letter.is_ascii_digit());
    let is_number = number.len() < words.len();
    let rest = match words.strip_prefix(['-', '*', '+', '>']) {
        Some(rest) => rest,
        None => number.strip_prefix(['.', ')']).filter(|_| is_number).unwrap_or(words),
    };
    if rest.len() == words.len() || !rest.starts_with(' ') {
        return &line[..after(words)];
    }
    let rest = rest.trim_start();
    let boxes = ["[ ] ", "[x] ", "[X] "];
    let rest = boxes.iter().find_map(|a_box| rest.strip_prefix(a_box)).unwrap_or(rest);
    &line[..after(rest)]
}

/// A line without any signs, for where it stands alone. A row of a table is its cells beside each other. What comes from a
/// database is left open, because few people read queries, and nobody knows any more what it was at the time.
pub fn plain(line: &str) -> String {
    if let Some(block) = LiveBlock::read(line) {
        return called(&block).to_owned();
    }
    let mut words = line.to_owned();
    for (at, _) in live_values(line).into_iter().rev() {
        words.replace_range(at, "…");
    }
    with_queries(&words)
}

fn called(block: &LiveBlock) -> &'static str {
    match block.shows {
        _ if !block.is_query() => "Live content",
        Shows::Table => "Live table",
        Shows::List => "Live list",
        Shows::Line | Shows::Bar | Shows::Donut => "Live chart",
    }
}

/// The same with the queries, for when nothing else is different.
pub fn with_queries(line: &str) -> String {
    if let Some(block) = LiveBlock::read(line) {
        return format!("{}: {}", called(&block), block.code.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    let line = without_links(line);
    if let Some(row) = line.trim().strip_prefix('|') {
        let cells = row.split('|').map(str::trim);
        return cells
            .filter(|cell| cell.contains(|sign: char| sign.is_alphanumeric() || sign == '…'))
            .collect::<Vec<_>>()
            .join(", ");
    }
    fn read(node: &Node, words: &mut String) {
        match node {
            Node::Text(text) => *words += &text.value,
            Node::InlineCode(code) => *words += &code.value,
            Node::Code(code) => *words += &code.value,
            Node::Html(html) => *words += &html.value,
            Node::InlineMath(formula) => *words += &formula.value,
            Node::Image(image) => *words += &image.alt,
            Node::Break(_) => words.push(' '),
            _ => node.children().into_iter().flatten().for_each(|inside| read(inside, words)),
        }
    }
    let mut words = String::with_capacity(line.len());
    match markdown::to_mdast(line.trim(), &ParseOptions::gfm()) {
        Ok(root) => read(&root, &mut words),
        Err(_) => words = line,
    }
    words.trim().to_owned()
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
    fn a_line_begins_with_its_signs() {
        for (line, signs) in [
            ("Keep it short", ""),
            ("- Keep it short", "- "),
            ("  * [ ] Keep it short", "  * [ ] "),
            ("12. Keep it short", "12. "),
            ("12 is enough", ""),
            ("-5 degrees is cold", ""),
            ("> Keep it short", "> "),
            ("*Always* keep it short", ""),
        ] {
            assert_eq!(marker(line), signs, "{line}");
        }
    }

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

    #[test]
    fn a_block_of_code_is_one_line() {
        let page = "\
How it is done: [^1]
```live
select day

from boiler_services
[^1]: is no footnote here
```
[^2]
Below it

~~~text
```
~~~

[^1]: A letter
[^2]: Another one
";
        let lines = read(page);
        let texts: Vec<_> = lines.iter().map(|line| (line.text.as_str(), line.gap, &line.notes[..])).collect();
        assert_eq!(
            texts,
            [
                ("How it is done:", false, &[1][..]),
                ("```live\nselect day\n\nfrom boiler_services\n[^1]: is no footnote here\n```", false, &[2][..]),
                ("Below it", false, &[][..]),
                ("~~~text\n```\n~~~", true, &[][..]),
            ]
        );
        assert_eq!(write(&lines, &["A letter", "Another one"].map(str::to_owned)), page);
        // Whoever forgets its end still gets a page that others can read.
        assert_eq!(read("```live\nselect 1\n\n")[0].text, "```live\nselect 1\n```");

        assert_eq!(links("```\n[[Emma]]\n```"), BTreeSet::new());
        let line = "Due `= '[[Leo]]'` for [[Emma]]";
        assert_eq!(
            (links(line).into_iter().collect::<Vec<_>>(), without_values(line)),
            (vec!["Emma".into()], "Due  for [[Emma]]".into())
        );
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

        // Something new in front of a line that is changed as well does not take its place.
        let changes =
            difference(&read("Emma swims on Mondays [^1]"), &read("Noah swims on Fridays\nEmma swims on Tuesdays"));
        let is_same_line = matches!(&changes[..], [Change::Add(None, new), Change::Replace(0, line)]
            if new[0].text.starts_with("Noah") && line.text.starts_with("Emma"));
        assert!(is_same_line, "{changes:?}");
    }

    #[test]
    fn a_line_can_stand_alone() {
        for (line, words) in [
            ("- Size **38** since `autumn`", "Size 38 since autumn"),
            ("- [x] See [[Paint|the colors]] or [this](https://a.example)", "See the colors or this"),
            ("1. First", "First"),
            ("## Service", "Service"),
            ("| E04 | Too little *water* | 1.5 bar |", "E04, Too little *water*, 1.5 bar"),
            ("|---|:-:|", ""),
            ("Costs 2 * 3 kr", "Costs 2 * 3 kr"),
            ("```live bar\nselect year,\n  sum(paid) from bills\n```", "Live chart"),
            ("| Water | `= sum(a || b) from bills` kr |", "Water, … kr"),
            ("| Water | `= sum(a) from bills` |", "Water, …"),
        ] {
            assert_eq!(plain(line), words);
        }
        let block = "```live bar\nselect year,\n  sum(paid) from bills\n```";
        assert_eq!(with_queries(block), "Live chart: select year, sum(paid) from bills");
        assert_eq!(with_queries("Due on `= max(day) from bills`"), "Due on = max(day) from bills");
    }

    #[test]
    fn links_are_found() {
        let text = "[[Emma]] plays with [[football club|the club]], see [[ ]] and [[unfinished\n and [single].";
        assert_eq!(links(text).into_iter().collect::<Vec<_>>(), ["Emma", "football club"]);
        let read = without_links(text);
        assert_eq!(read, "Emma plays with the club, see   and [[unfinished\n and [single].");
    }
}
