//! Changing lines of a text the way the AI asks for it.
//!
//! The AI says which lines go away and what the first and the last of them say. Its numbers are often a little off,
//! because it has changed the file since it counted, or somebody else has. What the lines say shows where they really
//! are, and when that is not certain, nothing is changed and the AI gets to see how it is now. In tests by others this
//! goes wrong far less often than repeating the old text, and costs less, because the old text is not written again.

use std::{fmt::Write, ops::Range};

use hub_client::protocol::ai::computer::Edit;

use crate::{desk::Seen, diff::Hunk};

/// Numbers that are off by this much are still taken for a mistake in counting.
const NEAR: usize = 5;
/// This much of a line is enough to know it, wherever it is.
const ENOUGH: usize = 12;
/// So many letters tell a line from its neighbours. A bracket does not.
const ENOUGH_NEAR: usize = 3;
/// How many lines to show when something does not fit, before and after.
const AROUND: usize = 6;
/// The same for what was changed. The AI knows what it wrote, and only needs to see where that is now.
const BESIDE: usize = 2;
/// Changes with more lines than this are shown without their middle.
const SHORT: usize = 10;

#[derive(Debug, PartialEq, Eq)]
pub struct Edited {
    pub text: String,
    /// What is where now, for the AI.
    pub summary: String,
    pub change: Hunk,
}

/// Makes the change if it is certain where it belongs.
pub fn apply(text: &str, seen: &Seen, change: &Edit) -> Result<Edited, String> {
    let (mark, body) = match text.strip_prefix('\u{feff}') {
        Some(body) => ("\u{feff}", body),
        None => ("", text),
    };
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let range = find(&lines, body, seen, change)?;

    let ending = match lines.get(range.start).or(lines.first()) {
        Some(line) if line.ends_with("\r\n") => "\r\n",
        _ => "\n",
    };
    let text = without_numbers(&change.text);
    let mut new: Vec<&str> = text.lines().collect();
    // Some end every line with a break, and others mean an empty line with the last one. Those had one there before, or
    // would change nothing otherwise.
    let is_same = |(old, new): &(&&str, &str)| old.trim_end_matches(['\r', '\n']) == *new;
    let is_all_same =
        new.len() == range.len() && lines[range.clone()].iter().zip(new.iter().copied()).all(|pair| is_same(&pair));
    let had_empty = lines[range.end - 1].trim().is_empty() && new.last().is_some_and(|last| !last.trim().is_empty());
    if text.ends_with('\n') && (is_all_same || had_empty) {
        new.push("");
    }
    let mut out = lines[..range.start].concat();
    out.extend(new.iter().flat_map(|line| [*line, ending]));
    out.extend(lines[range.end..].iter().copied());
    // The file ends the way it did.
    if range.end == lines.len() && !body.ends_with('\n') && !text.ends_with('\n') {
        let end = out.strip_suffix("\r\n").or_else(|| out.strip_suffix('\n')).map(str::len);
        out.truncate(end.unwrap_or(out.len()));
    }
    if out == body {
        return Err("The file already says exactly that, so nothing was changed".into());
    }

    // Often the new lines begin or end with the old ones, and whoever means those does not mean the new ones.
    let count = new.len();
    let start = lines[range.clone()].iter().zip(new.iter().copied()).take_while(is_same).count();
    let (old_rest, new_rest) = (&lines[range.start + start..range.end], &new[start..]);
    let end = old_rest.iter().rev().zip(new_rest.iter().rev().copied()).take_while(is_same).count();
    let change = Hunk { gone: range.start + start..range.end - end, new: count - start - end };

    let new = range.start..range.start + count;
    let mut summary = "Changed.".to_owned();
    if new.len() != range.len() && range.end < lines.len() {
        let way = if new.len() > range.len() { "down" } else { "up" };
        let _ = write!(summary, " What comes after it moved {way} by {}.", new.len().abs_diff(range.len()));
    }
    let _ = write!(summary, "\n{}", changed(&out.split_inclusive('\n').collect::<Vec<_>>(), new));
    Ok(Edited { text: format!("{mark}{out}"), summary, change })
}

/// The new lines with a little around them.
fn changed(lines: &[&str], new: Range<usize>) -> String {
    let around = new.start.saturating_sub(BESIDE)..(new.end + BESIDE).min(lines.len());
    if new.len() <= SHORT {
        return show(lines, around);
    }
    let (start, end) = (around.start..new.start + BESIDE, new.end - BESIDE..around.end);
    format!("{}\n…\n{}", show(lines, start), show(lines, end))
}

/// Where the lines are that the AI means.
fn find(lines: &[&str], body: &str, seen: &Seen, change: &Edit) -> Result<Range<usize>, String> {
    let (from, to) = (change.from, change.to.max(change.from));
    if from == 0 {
        return Err("Lines are counted from 1, so nothing was changed".into());
    }
    let last = if change.last.trim().is_empty() && to == from { &change.first } else { &change.last };
    let there = |lines: &[&str], start: usize, says: fn(&str, &str) -> bool| {
        let end = start + (to - from);
        end < lines.len() && says(lines[start], &change.first) && says(lines[end], last)
    };
    let wrong = |what: &str| {
        let start = (from - 1).min(lines.len().saturating_sub(1));
        let end = start + (to - from).min(40) + 1;
        let now = show(lines, start.saturating_sub(AROUND)..(end + AROUND).min(lines.len()));
        format!("{what}, so nothing was changed. Now it reads:\n{now}")
    };

    let is_there_now = there(lines, from - 1, says_there);
    let mut places: Vec<usize> = Vec::new();
    if is_there_now && !seen.is_changed {
        places.push(from - 1);
    }
    for (age, (version, old)) in seen.texts().enumerate().filter(|(_, (_, old))| *old != body) {
        let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
        if !there(&old_lines, from - 1, says_there) {
            continue;
        }
        match seen.moved(version, body, from - 1..to) {
            Some(now) => places.push(now.start),
            // Somebody else was at the lines, or the AI itself with the call before this one.
            None if age == 0 && from == to => {
                return Err(wrong(&format!("Line {from} has changed since you read it")));
            }
            None if age == 0 => {
                return Err(wrong(&format!("Lines {from}-{to} have changed since you read them")));
            }
            None => {}
        }
    }
    if places.is_empty() && is_there_now {
        places.push(from - 1);
    }
    places.sort_unstable();
    places.dedup();
    if places.is_empty() {
        let everywhere = (0..lines.len()).filter(|start| there(lines, *start, says));
        places = everywhere.collect();
        if places.len() > 1 {
            let near: Vec<usize> = places.iter().copied().filter(|place| place.abs_diff(from - 1) <= NEAR).collect();
            // Every second line of a program says no more than a bracket.
            if near.len() == 1 && letters(&change.first) >= ENOUGH_NEAR {
                places = near;
            }
        }
    }
    match places[..] {
        [place] => Ok(place..place + (to - from) + 1),
        [] => {
            let is_there = |line: usize, quote: &str| lines.get(line - 1).is_some_and(|line| says_there(line, quote));
            let (line, quote) = if is_there(from, &change.first) { (to, last) } else { (from, &change.first) };
            let quote = plain(without_number(quote).unwrap_or(quote));
            Err(wrong(&format!("Line {line} isn't “{}”", crate::files::cut(&quote, 80))))
        }
        _ => {
            let several: Vec<String> = places.iter().take(8).map(|place| (place + 1).to_string()).collect();
            Err(wrong(&format!(
                "What you want to change could be in several places (from line {})",
                several.join(", ")
            )))
        }
    }
}

/// Whether this is the line that the AI has quoted, or its beginning.
fn says(line: &str, quote: &str) -> bool {
    let (line, quote) = (plain(line), plain(without_number(quote).unwrap_or(quote)));
    line == quote || (quote.chars().count() >= ENOUGH && line.starts_with(&*quote))
}

/// The same for the line with the number that the AI has given, where even `p {` is enough.
fn says_there(line: &str, quote: &str) -> bool {
    let quoted = plain(without_number(quote).unwrap_or(quote));
    says(line, quote) || (letters(&quoted) > 0 && quoted.chars().count() > 1 && plain(line).starts_with(&*quoted))
}

fn letters(text: &str) -> usize {
    text.chars().filter(|sign| sign.is_alphanumeric()).count()
}

/// Models straighten quotation marks and forget spaces nobody sees.
fn plain(line: &str) -> String {
    let line = line.trim().trim_start_matches('\u{feff}');
    let line = line.strip_suffix('…').unwrap_or(line);
    let plain = line.chars().map(|sign| match sign {
        '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => ' ',
        sign => sign,
    });
    plain.collect()
}

/// `12⇥text`, the way files are shown to the AI.
fn without_number(line: &str) -> Option<&str> {
    let (number, rest) = line.split_once('\t')?;
    let number = number.trim();
    (!number.is_empty() && number.chars().all(|digit| digit.is_ascii_digit())).then_some(rest)
}

/// Sometimes the numbers are copied along with the lines.
fn without_numbers(text: &str) -> String {
    let numbers: Option<Vec<usize>> =
        text.lines().map(|line| line.split_once('\t').and_then(|(number, _)| number.trim().parse().ok())).collect();
    match numbers {
        Some(numbers) if numbers.len() > 1 && numbers.windows(2).all(|pair| pair[1] == pair[0] + 1) => {
            let lines = text.split_inclusive('\n').map(|line| line.split_once('\t').map_or(line, |(_, rest)| rest));
            lines.collect()
        }
        _ => text.into(),
    }
}

/// Lines with their numbers.
pub fn show(lines: &[&str], range: Range<usize>) -> String {
    let mut out = String::new();
    for (at, line) in lines[range.clone()].iter().enumerate() {
        let _ = writeln!(out, "{}\t{}", range.start + at + 1, crate::files::short(line.trim_end_matches(['\r', '\n'])));
    }
    out.truncate(out.trim_end_matches('\n').len());
    out
}
