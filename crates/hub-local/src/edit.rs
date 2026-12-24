//! Changing lines of a text the way the AI asks for it.
//!
//! The AI says which lines go away and what the first and the last of them say. Its numbers are often a little off,
//! because it has changed the file since it counted, or somebody else has. What the lines say shows where they really
//! are, and when that is not certain, nothing is changed and the AI gets to see how it is now. In tests by others this
//! goes wrong far less often than repeating the old text, and costs less, because the old text is not written again.

use std::{fmt::Write, ops::Range, sync::Arc};

use hub_client::protocol::ai::computer::NewLines;

use crate::diff::moved;

/// Numbers that are off by this much are still taken for a mistake in counting.
const NEAR: usize = 5;
/// This much of a line is enough to know it.
const ENOUGH: usize = 12;
/// How many lines to show when something does not fit, before and after.
const AROUND: usize = 6;

#[derive(Debug, PartialEq, Eq)]
pub struct Edited {
    pub text: String,
    /// For the AI: what is where now.
    pub summary: String,
}

/// `seen` is what the AI may have counted in, the newest first. Nothing is changed unless everything fits.
pub fn apply(text: &str, seen: &[Arc<str>], changes: &[NewLines]) -> Result<Edited, String> {
    let (mark, body) = match text.strip_prefix('\u{feff}') {
        Some(body) => ("\u{feff}", body),
        None => ("", text),
    };
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    if changes.is_empty() {
        return Err("There is no change in it".into());
    }
    let mut problems = Vec::new();
    let mut found: Vec<(Range<usize>, &NewLines)> = Vec::new();
    for change in changes {
        match find(&lines, body, seen, change) {
            Ok(range) => found.push((range, change)),
            Err(problem) => problems.push(problem),
        }
    }
    found.sort_by_key(|(range, _)| range.start);
    for pair in found.windows(2) {
        if pair[0].0.end > pair[1].0.start {
            let line = pair[1].0.start + 1;
            problems.push(format!("Two changes both replace line {line}. Make one of them"));
        }
    }
    if !problems.is_empty() {
        return Err(format!("Nothing was changed.\n{}", problems.join("\n")));
    }

    let ending = |at: usize| match lines.get(at).or(lines.first()) {
        Some(line) if line.ends_with("\r\n") => "\r\n",
        _ => "\n",
    };
    let mut out = String::from(mark);
    let mut summary = String::from("Changed.");
    let (mut at, mut shift) = (0, 0_isize);
    for (range, change) in &found {
        out.extend(lines[at..range.start].iter().copied());
        let new = without_numbers(&change.text);
        let count = new.lines().count();
        for line in new.lines() {
            // A file that did not end with a new line has one before what is added.
            if !out.is_empty() && !out.ends_with('\n') && out != mark {
                out.push_str(ending(0));
            }
            out.push_str(line);
            out.push_str(ending(range.start));
        }
        at = range.end;
        let first = range.start.saturating_add_signed(shift) + 1;
        let _ = match count {
            0 => write!(summary, " {} are gone.", numbers(range.start + 1, range.end)),
            _ => write!(
                summary,
                " {} are now {}.",
                numbers(range.start + 1, range.end),
                numbers(first, first + count - 1)
            ),
        };
        shift += count as isize - range.len() as isize;
    }
    out.extend(lines[at..].iter().copied());
    // The file ends the way it did.
    if at == lines.len()
        && !body.is_empty()
        && !body.ends_with('\n')
        && !found.last().is_some_and(|(_, last)| last.text.ends_with('\n'))
    {
        let end = out.strip_suffix("\r\n").or_else(|| out.strip_suffix('\n')).map(str::len);
        out.truncate(end.unwrap_or(out.len()));
    }
    if out == text {
        return Err("It already says exactly that, so nothing was changed".into());
    }
    if shift != 0 && at < lines.len() {
        let way = if shift > 0 { "down" } else { "up" };
        let _ = write!(summary, " What comes after them moved {way} by {}.", shift.unsigned_abs());
    }
    Ok(Edited { text: out, summary })
}

fn numbers(first: usize, last: usize) -> String {
    if first >= last { format!("Line {first}") } else { format!("Lines {first}-{last}") }
}

/// Where the lines are that the AI means.
fn find(lines: &[&str], body: &str, seen: &[Arc<str>], change: &NewLines) -> Result<Range<usize>, String> {
    let (from, to) = (change.from, change.to.max(change.from));
    let last = if change.last.trim().is_empty() && to == from { &change.first } else { &change.last };
    let there = |lines: &[&str], start: usize| {
        let end = start + (to - from);
        end < lines.len() && says(lines[start], &change.first) && says(lines[end], last)
    };
    let wrong = |what: &str| {
        let start = from.saturating_sub(1).min(lines.len().saturating_sub(1));
        let end = (start + (to - from).min(40) + 1).min(lines.len());
        let shown = show(lines, start.saturating_sub(AROUND)..(end + AROUND).min(lines.len()));
        format!("{} {what} This is how it is there now:\n{shown}", numbers(from, to))
    };
    if from == 0 {
        return Err("Lines are counted from 1".into());
    }

    // It may have counted in this text or in one from before a change.
    let mut places: Vec<usize> = Vec::new();
    if there(lines, from - 1) {
        places.push(from - 1);
    }
    for (age, old) in seen.iter().enumerate().filter(|(_, old)| ***old != *body) {
        let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
        if !there(&old_lines, from - 1) {
            continue;
        }
        match moved(old, body, from - 1..to) {
            Some(now) => places.push(now.start),
            // Somebody else was at the lines after the AI has looked at them the last time.
            None if age == 0 => return Err(wrong("have changed since you read them.")),
            None => {}
        }
    }
    places.sort_unstable();
    places.dedup();
    if places.is_empty() {
        let everywhere = (0..lines.len()).filter(|start| there(lines, *start));
        places = everywhere.collect();
        if places.len() > 1 {
            let near: Vec<usize> = places.iter().copied().filter(|place| place.abs_diff(from - 1) <= NEAR).collect();
            // Every second line of a program says no more than a bracket.
            let says_something = change.first.chars().filter(|sign| sign.is_alphanumeric()).count() > 2;
            if near.len() == 1 && says_something {
                places = near;
            }
        }
    }
    match places[..] {
        [place] => Ok(place..place + (to - from) + 1),
        [] => Err(wrong("do not begin and end like that.")),
        _ => {
            let places: Vec<String> = places.iter().take(8).map(|place| (place + 1).to_string()).collect();
            Err(wrong(&format!("could be several places (from line {}).", places.join(", "))))
        }
    }
}

/// Whether this is the line that the AI has quoted.
fn says(line: &str, quote: &str) -> bool {
    let (line, quote) = (plain(line), plain(without_number(quote).unwrap_or(quote)));
    line == quote || (quote.chars().count() >= ENOUGH && line.starts_with(&*quote))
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
