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
/// This much of a line is enough to know it, wherever it is.
const ENOUGH: usize = 12;
/// So many letters are enough where the number of the line is right as well.
const ENOUGH_THERE: usize = 3;
/// How many lines to show when something does not fit, before and after.
const AROUND: usize = 6;
/// The same for what was changed. The AI knows what it wrote, and only needs to see where that is now.
const BESIDE: usize = 2;
/// Changes with more lines than this are shown without their middle.
const SHORT: usize = 10;
/// The most lines to show of all changes.
const MOST_SHOWN: usize = 100;

#[derive(Debug, PartialEq, Eq)]
pub struct Edited {
    pub text: String,
    /// For the AI: what is where now, and what could not be changed.
    pub summary: String,
}

/// Why a change was not made.
struct Problem {
    what: String,
    /// The lines that show it, in the text from before.
    lines: Range<usize>,
}

/// `seen` is what the AI may have counted in, the newest first. Every change is made that certainly fits.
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
            return Err(format!("Nothing was changed. Two changes both replace line {line}. Make one of them"));
        }
    }
    if found.is_empty() {
        return Err(format!("Nothing was changed.\n{}", explain(&problems, &lines, |line| line)));
    }

    let ending = |at: usize| match lines.get(at).or(lines.first()) {
        Some(line) if line.ends_with("\r\n") => "\r\n",
        _ => "\n",
    };
    let mut out = String::new();
    // Where the new lines are, and how far everything after them has moved.
    let mut new_places = Vec::new();
    let (mut at, mut shift) = (0, 0_isize);
    for (range, change) in &found {
        out.extend(lines[at..range.start].iter().copied());
        let new = without_numbers(&change.text);
        let count = new.lines().count();
        for line in new.lines() {
            // A file that did not end with a new line has one before what is added.
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(ending(0));
            }
            out.push_str(line);
            out.push_str(ending(range.start));
        }
        at = range.end;
        let first = range.start.saturating_add_signed(shift);
        shift += count as isize - range.len() as isize;
        new_places.push((first..first + count, shift));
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
    if out == body {
        return Err("The file already says exactly that, so nothing was changed".into());
    }

    let new_lines: Vec<&str> = out.split_inclusive('\n').collect();
    let mut summary = match problems.len() {
        0 => "Changed.".to_owned(),
        left => format!("Changed {} of {} places, see the end for the others.", found.len(), found.len() + left),
    };
    if shift != 0 && at < lines.len() {
        let way = if shift > 0 { "down" } else { "up" };
        let _ = write!(summary, " What comes after them moved {way} by {}.", shift.unsigned_abs());
    }
    let _ = write!(summary, "\n{}", changed(&new_lines, new_places.iter().map(|(place, _)| place)));
    if !problems.is_empty() {
        let now = |line: usize| {
            let before = found.iter().zip(&new_places).rev().find(|((range, _), _)| range.start <= line);
            before.map_or(line, |((range, _), (place, shift))| match range.contains(&line) {
                true => place.start,
                false => line.saturating_add_signed(*shift),
            })
        };
        let _ = write!(summary, "\n\n{}", explain(&problems, &new_lines, now));
    }
    Ok(Edited { text: format!("{mark}{out}"), summary })
}

/// The new lines with a little around them.
fn changed<'a>(lines: &[&str], places: impl Iterator<Item = &'a Range<usize>>) -> String {
    let mut parts: Vec<Range<usize>> = Vec::new();
    let mut add = |part: Range<usize>| match parts.last_mut() {
        Some(last) if last.end >= part.start => last.end = last.end.max(part.end),
        _ => parts.push(part),
    };
    for place in places {
        let around = place.start.saturating_sub(BESIDE)..(place.end + BESIDE).min(lines.len());
        if place.len() > SHORT {
            add(around.start..place.start + BESIDE);
            add(place.end - BESIDE..around.end);
        } else {
            add(around);
        }
    }
    let mut left = MOST_SHOWN;
    let shown = parts.into_iter().map_while(|part| {
        left = left.checked_sub(part.len())?;
        Some(show(lines, part))
    });
    shown.collect::<Vec<_>>().join("\n…\n")
}

/// Shows for every problem how it is there, once the lines are where `now` says.
fn explain(problems: &[Problem], lines: &[&str], now: impl Fn(usize) -> usize) -> String {
    let explained = problems.iter().map(|Problem { what, lines: old }| {
        let end = now(old.end).min(lines.len());
        match show(lines, now(old.start).min(end)..end) {
            shown if shown.is_empty() => what.clone(),
            shown => format!("{what} Now it reads:\n{shown}"),
        }
    });
    explained.collect::<Vec<_>>().join("\n\n")
}

/// Where the lines are that the AI means.
fn find(lines: &[&str], body: &str, seen: &[Arc<str>], change: &NewLines) -> Result<Range<usize>, Problem> {
    let (from, to) = (change.from, change.to.max(change.from));
    if from == 0 {
        return Err(Problem { what: "Lines are counted from 1.".into(), lines: 0..0 });
    }
    let last = if change.last.trim().is_empty() && to == from { &change.first } else { &change.last };
    let there = |lines: &[&str], start: usize, says: fn(&str, &str) -> bool| {
        let end = start + (to - from);
        end < lines.len() && says(lines[start], &change.first) && says(lines[end], last)
    };
    let wrong = |what: String| {
        let start = (from - 1).min(lines.len().saturating_sub(1));
        let end = start + (to - from).min(40) + 1;
        Problem { what, lines: start.saturating_sub(AROUND)..(end + AROUND).min(lines.len()) }
    };

    // It may have counted in this text or in one from before a change.
    let mut places: Vec<usize> = Vec::new();
    if there(lines, from - 1, says_there) {
        places.push(from - 1);
    }
    for (age, old) in seen.iter().enumerate().filter(|(_, old)| ***old != *body) {
        let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
        if !there(&old_lines, from - 1, says_there) {
            continue;
        }
        match moved(old, body, from - 1..to) {
            Some(now) => places.push(now.start),
            // Somebody else was at the lines after the AI has looked at them the last time.
            None if age == 0 && from == to => {
                return Err(wrong(format!("Line {from} has changed since you read it.")));
            }
            None if age == 0 => {
                return Err(wrong(format!("Lines {from}-{to} have changed since you read them.")));
            }
            None => {}
        }
    }
    places.sort_unstable();
    places.dedup();
    if places.is_empty() {
        let everywhere = (0..lines.len()).filter(|start| there(lines, *start, says));
        places = everywhere.collect();
        if places.len() > 1 {
            let near: Vec<usize> = places.iter().copied().filter(|place| place.abs_diff(from - 1) <= NEAR).collect();
            // Every second line of a program says no more than a bracket.
            if near.len() == 1 && letters(&change.first) >= ENOUGH_THERE {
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
            Err(wrong(format!("Line {line} isn't “{}”, so this wasn't changed.", crate::files::cut(&quote, 80))))
        }
        _ => {
            let several: Vec<String> = places.iter().take(8).map(|place| (place + 1).to_string()).collect();
            let what = "What you want to change could be in several places";
            Err(wrong(format!("{what} (from line {}), so it wasn't changed.", several.join(", "))))
        }
    }
}

/// Whether this is the line that the AI has quoted, or its beginning.
fn says(line: &str, quote: &str) -> bool {
    let (line, quote) = (plain(line), plain(without_number(quote).unwrap_or(quote)));
    line == quote || (quote.chars().count() >= ENOUGH && line.starts_with(&*quote))
}

/// The same for the line with the number that the AI has given.
fn says_there(line: &str, quote: &str) -> bool {
    let quoted = without_number(quote).unwrap_or(quote);
    says(line, quote) || (letters(quoted) >= ENOUGH_THERE && plain(line).starts_with(&*plain(quoted)))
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
