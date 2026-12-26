//! Text with a line for each thing: lists of banks and measurements (CSV), records (JSON lines), and any other text.

use super::{
    BEGINNING, Glance, START, Source, piece, shortened,
    table::{Count, ENOUGH, Rows, usual},
};
use crate::plain;

/// Of what stands further on, as much is read at each place.
const FURTHER_ON: u64 = 32 << 10;

pub fn open(ending: &str, start: &str, source: &mut dyn Source, len: u64) -> Option<Glance> {
    let is_whole = len <= START;
    // The last line may be cut.
    let start = if is_whole { start } else { &start[..start.rfind('\n').map_or(start.len(), |end| end + 1)] };
    if ending != "json"
        && start.trim_start().starts_with('{')
        && let Some(glance) = records(start, source, len)
    {
        return Some(glance);
    }
    if let Some(mark) = mark(start, matches!(ending, "csv" | "tsv")) {
        let further_on = further_on(source, len, start);
        let count = count(start, &further_on, len, |text| rows(text, mark, usize::MAX).len());
        let more = further_on.iter().flat_map(|text| rows(text, mark, ENOUGH)).collect();
        let table = Rows { first: rows(start, mark, ENOUGH), more, count }.into_table(None);
        let kind = if mark == '\t' { "Table with tabs between the columns" } else { "Table as text (CSV)" };
        return Some(Glance { kind: kind.into(), tables: vec![table], ..Glance::default() });
    }
    let kind = match ending {
        "json" | "geojson" => "JSON",
        "xml" | "gpx" | "kml" | "svg" => "XML",
        _ => "Text",
    };
    let lines = match count(start, &[], len, |text| text.lines().count()) {
        Count::Exactly(lines) => Some(lines.to_string()),
        Count::About(lines) => Some(format!("about {lines}")),
        Count::Unknown => None,
    };
    let facts = lines.map(|lines| ("Lines", lines)).into_iter().collect();
    Some(Glance { kind: kind.into(), facts, text: shortened(start.trim(), BEGINNING), ..Glance::default() })
}

/// All of them if all of it was read. Otherwise from how long those are that were read, as they often get longer.
fn count(start: &str, further_on: &[String], len: u64, count: impl Fn(&str) -> usize) -> Count {
    if len <= START {
        return Count::Exactly(count(start) as u64);
    }
    let places = [start].into_iter().chain(further_on.iter().map(String::as_str));
    let lengths = places.map(|text| (text.len(), count(text))).filter(|(_, count)| *count > 0);
    let lengths: Vec<f64> = lengths.map(|(len, count)| len as f64 / count as f64).collect();
    match lengths.len() {
        0 => Count::Unknown,
        places => Count::About((len as f64 * places as f64 / lengths.iter().sum::<f64>()) as u64),
    }
}

/// From the middle and from the end, without the lines that are cut.
fn further_on(source: &mut dyn Source, len: u64, start: &str) -> Vec<String> {
    // Only what is written in one byte or a few can be cut anywhere.
    if len <= START || start.is_empty() {
        return Vec::new();
    }
    let ends = len.saturating_sub(FURTHER_ON).max(START);
    let mut places = vec![(len / 2).max(START), ends];
    places.dedup();
    let read = |from: u64| {
        let bytes = piece(source, from, FURTHER_ON).ok()?;
        // Letters of two bytes would be read one off.
        let text = if bytes.contains(&0) { return None } else { plain(&bytes) };
        let begin = text.find('\n')? + 1;
        let end = if from == ends { text.len() } else { text.rfind('\n')? };
        text.get(begin..end).map(str::to_owned)
    };
    places.into_iter().filter_map(read).collect()
}

/// What stands between the columns, if it is a table.
fn mark(text: &str, is_said: bool) -> Option<char> {
    let mut best = None;
    for mark in ['\t', ';', ',', '|'] {
        let rows = rows(text, mark, 100);
        let widths: Vec<usize> = rows.iter().map(Vec::len).collect();
        let width = usual(widths.iter().copied());
        let same = widths.iter().filter(|&&other| other == width).count();
        // Sentences have commas too, but not the same number in every line.
        let is_even = same * 10 >= widths.len() * if is_said { 5 } else { 9 };
        if width > 1 && is_even && (is_said || rows.len() > 2) && best.is_none_or(|(most, _)| same * width > most) {
            best = Some((same * width, mark));
        }
    }
    best.map(|(_, mark)| mark).or(is_said.then_some(','))
}

/// Cuts a text into rows and cells. What is in quotes can have anything in it.
fn rows(text: &str, mark: char, most: usize) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let (mut row, mut cell) = (Vec::new(), String::new());
    let mut is_quoted = false;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if is_quoted && letters.peek() == Some(&'"') => {
                letters.next();
                cell.push('"');
            }
            '"' if is_quoted => is_quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                is_quoted = true;
            }
            letter if letter == mark && !is_quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !is_quoted => {}
            '\n' if !is_quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
                if rows.len() >= most {
                    return rows;
                }
            }
            letter => cell.push(letter),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    // Empty lines are no rows.
    rows.retain(|row| row.len() > 1 || !row[0].trim().is_empty());
    rows
}

/// A record in each line, as programs write them.
fn records(start: &str, source: &mut dyn Source, len: u64) -> Option<Glance> {
    type Record = serde_json::Map<String, serde_json::Value>;
    let read = |text: &str| -> Option<Vec<Record>> {
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .take(ENOUGH)
            .map(|line| serde_json::from_str(line).ok())
            .collect()
    };
    let first = read(start).filter(|records| records.len() > 1)?;
    let further_on = further_on(source, len, start);
    let more: Vec<Record> = further_on.iter().filter_map(|text| read(text)).flatten().collect();
    let mut names: Vec<String> = Vec::new();
    for name in first.iter().chain(&more).flat_map(Record::keys) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let row = |record: &Record| -> Vec<String> {
        let cell = |name| match record.get(name) {
            Some(serde_json::Value::String(text)) => text.clone(),
            Some(serde_json::Value::Null) | None => String::new(),
            Some(value) => value.to_string(),
        };
        names.iter().map(cell).collect()
    };
    let filled = |text: &str| text.lines().filter(|line| !line.trim().is_empty()).count();
    let count = match count(start, &further_on, len, filled) {
        // The names are in no line of their own.
        Count::Exactly(count) => Count::Exactly(count + 1),
        count => count,
    };
    let rows = [names.clone()].into_iter().chain(first.iter().map(row)).collect();
    let table = Rows { first: rows, more: more.iter().map(row).collect(), count }.into_table(None);
    Some(Glance { kind: "Records (JSON lines)".into(), tables: vec![table], ..Glance::default() })
}
