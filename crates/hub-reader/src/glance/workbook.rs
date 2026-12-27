//! Workbooks of Excel and others. Only the first rows of each sheet are unpacked, because a sheet can have a million.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    io::{BufRead, BufReader, Read, SeekFrom},
};

use calamine::{Reader as _, open_workbook_auto_from_rs};
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};

use super::{
    Glance, Source,
    documents::{office_facts, open_document_facts},
    table::{Count, LAST, Rows, Table},
};
use crate::office::{Archive, markup::attribute, parse, sheets::cell};

/// More sheets than that are only named.
const MOST_SHEETS: usize = 12;
/// Rows of each.
const MOST_ROWS: usize = 60;
/// Bytes of a sheet, unpacked.
const MOST_SHEET: u64 = 8 << 20;
/// Bytes of the list of words that all sheets share, unpacked.
const MOST_WORDS: u64 = 48 << 20;
/// The old kind can only be read as a whole.
const LARGEST_OLD: u64 = 32 << 20;

/// Nothing if the archive is something else.
pub fn new(source: &mut dyn Source) -> Option<Glance> {
    let mut archive = Archive::over(&mut *source)?;
    let mut glance = if archive.has("xl/workbook.xml") {
        excel(&mut archive)?
    } else if archive.has("xl/workbook.bin") {
        drop(archive);
        source.seek(SeekFrom::Start(0)).ok()?;
        return whole(source, "Excel workbook");
    } else if archive.text("mimetype").is_some_and(|mime| mime.contains("opendocument.spreadsheet")) {
        open(&mut archive)?
    } else {
        return None;
    };
    if glance.kind.is_empty() {
        glance.kind = "Workbook".into();
    }
    Some(glance)
}

/// A workbook from before 2007, or something else from then.
pub fn old(source: &mut dyn Source, len: u64) -> Option<Glance> {
    if len > LARGEST_OLD {
        return None;
    }
    source.seek(SeekFrom::Start(0)).ok()?;
    whole(source, "Excel workbook (before 2007)")
}

fn whole(source: &mut dyn Source, kind: &str) -> Option<Glance> {
    let mut bytes = Vec::new();
    source.take(LARGEST_OLD).read_to_end(&mut bytes).ok()?;
    let mut book = open_workbook_auto_from_rs(std::io::Cursor::new(bytes)).ok()?;
    let names = book.sheet_names();
    let mut tables = Vec::new();
    for name in names.iter().take(MOST_SHEETS) {
        let range = book.worksheet_range(name).unwrap_or_default();
        let count = range.height();
        let row = |row: &[calamine::Data]| row.iter().map(cell).collect::<Vec<String>>();
        let first = range.rows().take(MOST_ROWS).map(row).collect();
        let more = range.rows().skip(MOST_ROWS.max(count.saturating_sub(MOST_ROWS))).map(row).collect();
        let rows = Rows { first, more, count: Count::Exactly(count as u64) };
        tables.push(rows.into_table(Some(name.clone())));
    }
    let others = names.iter().skip(MOST_SHEETS).map(|name| format!("Sheet “{name}”")).collect();
    Some(Glance { kind: kind.into(), tables, others, ..Glance::default() })
}

/// Rows of a sheet, of which some cells only have the number of a word in the list that all sheets share.
#[derive(Default)]
struct Sheet {
    name: String,
    rows: Vec<Vec<Cell>>,
    /// The last ones, if there are more.
    last: Vec<Vec<Cell>>,
    count: Count,
}

#[derive(Clone, Default)]
enum Cell {
    #[default]
    Empty,
    Text(String),
    Shared(usize),
}

fn excel(archive: &mut Archive<'_>) -> Option<Glance> {
    let xml = archive.text("xl/workbook.xml")?;
    let places = archive.relations("xl/workbook.xml");
    let document = parse(&xml)?;
    let days = days(&archive.text("xl/styles.xml").unwrap_or_default());
    // Macs once counted days from another year.
    let is_1904 = document
        .descendants()
        .find(|node| node.tag_name().name() == "workbookPr")
        .and_then(|node| node.attribute("date1904"))
        .is_some_and(|value| matches!(value, "1" | "true"));
    let (mut sheets, mut others) = (Vec::new(), Vec::new());
    for sheet in document.descendants().filter(|node| node.tag_name().name() == "sheet") {
        let name = attribute(sheet, "name").unwrap_or_default().to_owned();
        let place = attribute(sheet, "id").and_then(|id| places.get(id));
        match place.filter(|_| sheets.len() < MOST_SHEETS) {
            Some(place) => {
                let sheet = archive.part(place).map(|(part, len)| rows(part, len, &days, is_1904)).unwrap_or_default();
                sheets.push(Sheet { name, ..sheet });
            }
            None => others.push(format!("Sheet “{name}”")),
        }
    }
    let wanted = sheets.iter().flat_map(|sheet| sheet.rows.iter().chain(&sheet.last)).flatten();
    let wanted = wanted.filter_map(|cell| if let Cell::Shared(at) = cell { Some(*at) } else { None }).collect();
    let words = archive.part("xl/sharedStrings.xml").map(|(part, _)| words(part, &wanted)).unwrap_or_default();
    let tables: Vec<Table> = sheets
        .into_iter()
        .map(|sheet| {
            let written = |cell: Cell| match cell {
                Cell::Empty => String::new(),
                Cell::Text(text) => text,
                Cell::Shared(at) => words.get(&at).cloned().unwrap_or_else(|| "…".into()),
            };
            let read =
                |rows: Vec<Vec<Cell>>| rows.into_iter().map(|row| row.into_iter().map(written).collect()).collect();
            Rows { first: read(sheet.rows), more: read(sheet.last), count: sheet.count }.into_table(Some(sheet.name))
        })
        .collect();
    Some(Glance { kind: "Excel workbook".into(), facts: office_facts(archive), tables, others, ..Glance::default() })
}

/// Which styles show a number as a day.
fn days(styles: &str) -> Vec<bool> {
    let Some(document) = parse(styles) else { return Vec::new() };
    let all = |name: &'static str| document.descendants().filter(move |node| node.tag_name().name() == name);
    let is_day = |code: &str| {
        // Words in quotes and colors in brackets have these letters too.
        let mut is_quoted = false;
        let plain: String = code
            .chars()
            .filter(|&c| {
                is_quoted ^= matches!(c, '"' | '[' | ']');
                !is_quoted
            })
            .collect();
        plain.to_lowercase().contains(['y', 'd', 'h'])
    };
    let own: HashMap<&str, bool> = all("numFmt")
        .filter_map(|format| Some((format.attribute("numFmtId")?, is_day(format.attribute("formatCode")?))))
        .collect();
    let Some(styles) = all("cellXfs").next() else { return Vec::new() };
    let formats = styles.children().filter(|node| node.is_element()).map(|style| style.attribute("numFmtId"));
    formats
        .map(|format| {
            let Some(format) = format else { return false };
            let known = format.parse().is_ok_and(|format: u32| matches!(format, 14..=22 | 27..=36 | 45..=47 | 50..=58));
            own.get(format).copied().unwrap_or(known)
        })
        .collect()
}

fn value(tag: &BytesStart<'_>, name: &str) -> Option<String> {
    let value = tag.try_get_attribute(name).ok()??;
    Some(value.normalized_value(XmlVersion::Implicit1_0).ok()?.into_owned())
}

/// The first rows of a sheet, the last ones if it isn't too long, and how many it has.
fn rows(part: impl Read, len: u64, days: &[bool], is_1904: bool) -> Sheet {
    let mut reader = Reader::from_reader(BufReader::new(part.take(MOST_SHEET)));
    let (mut rows, mut last, mut row, mut count, mut said) = (Vec::new(), VecDeque::new(), Vec::new(), 0, None);
    let (mut kind, mut style, mut text) = (String::new(), None, String::new());
    let mut is_value = false;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let Ok(event) = reader.read_event_into(&mut buffer) else { break };
        match &event {
            Event::Start(tag) | Event::Empty(tag) => match tag.local_name().as_ref() {
                "dimension" => said = value(tag, "ref").and_then(|all| last_row(&all)),
                "row" => count += 1,
                "c" => {
                    kind = value(tag, "t").unwrap_or_default();
                    style = value(tag, "s").and_then(|style| style.parse::<usize>().ok());
                    // Empty cells are left out.
                    let at = value(tag, "r").map_or(row.len(), |place| column(&place));
                    text.clear();
                    if row.len() < at && at < 16_384 {
                        row.resize(at, Cell::Empty);
                    }
                }
                "v" | "t" => is_value = matches!(event, Event::Start(_)),
                _ => {}
            },
            Event::Text(words) if is_value => text += &words.xml10_content(),
            Event::GeneralRef(letter) if is_value => add(&mut text, letter),
            Event::End(tag) => match tag.local_name().as_ref() {
                "v" | "t" => is_value = false,
                "c" => {
                    let is_day = style.is_some_and(|style| days.get(style) == Some(&true));
                    row.push(match kind.as_str() {
                        _ if text.is_empty() => Cell::Empty,
                        "s" => text.trim().parse().map_or(Cell::Empty, Cell::Shared),
                        "b" => Cell::Text(if text.trim() == "1" { "TRUE" } else { "FALSE" }.into()),
                        "" | "n" => Cell::Text(number(&text, is_day, is_1904)),
                        _ => Cell::Text(std::mem::take(&mut text)),
                    });
                }
                "row" if rows.len() < MOST_ROWS => rows.push(std::mem::take(&mut row)),
                "row" if len > MOST_SHEET && said.is_some() => break,
                "row" if row.iter().any(|cell| !matches!(cell, Cell::Empty)) => {
                    keep_last(&mut last, std::mem::take(&mut row));
                }
                "row" => row.clear(),
                "sheetData" => {
                    return Sheet { rows, last: last.into(), count: Count::Exactly(count), ..Sheet::default() };
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    let read = reader.buffer_position().max(1);
    let count = said.map_or(Count::About((count as f64 * len as f64 / read as f64) as u64), Count::Exactly);
    Sheet { rows, count, ..Sheet::default() }
}

fn keep_last<T>(last: &mut VecDeque<T>, row: T) {
    last.push_back(row);
    if last.len() > LAST {
        last.pop_front();
    }
}

/// One of the few letters that XML doesn't write as they are.
fn add(text: &mut String, letter: &quick_xml::events::BytesRef<'_>) {
    match letter.resolve_char_ref() {
        Ok(Some(letter)) => text.push(letter),
        _ => text.push(match letter.as_ref() {
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => '&',
        }),
    }
}

/// Days are numbers in there. Programs also write numbers with more digits than there are.
fn number(text: &str, is_day: bool, is_1904: bool) -> String {
    let Ok(number) = text.trim().parse::<f64>() else { return text.into() };
    match is_day {
        true => cell(&calamine::Data::DateTime(calamine::ExcelDateTime::new(
            number,
            calamine::ExcelDateTimeType::DateTime,
            is_1904,
        ))),
        false if text.len() > 15 => ((number * 1e9).round() / 1e9).to_string(),
        false => text.trim().into(),
    }
}

/// The number of the column in "BC23", from 0.
fn column(place: &str) -> usize {
    let letters = place.bytes().take_while(u8::is_ascii_alphabetic).take(4);
    letters
        .fold(0, |column, letter| column * 26 + usize::from(letter.to_ascii_uppercase() - b'A') + 1)
        .saturating_sub(1)
}

/// The last row of "A1:F900".
fn last_row(all: &str) -> Option<u64> {
    // Some programs only say "A1" and mean that they don't know.
    let (_, end) = all.split_once(':')?;
    end.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().ok()
}

/// Some words of the list that all sheets share.
fn words(part: impl Read, wanted: &BTreeSet<usize>) -> HashMap<usize, String> {
    let mut words = HashMap::new();
    let Some(&last) = wanted.last() else { return words };
    let mut reader = Reader::from_reader(BufReader::new(part.take(MOST_WORDS)));
    let (mut at, mut text, mut is_text, mut is_sound) = (0, String::new(), false, false);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(tag)) => match tag.local_name().as_ref() {
                "si" => text.clear(),
                "t" => is_text = !is_sound,
                // How something in Japanese is said.
                "rPh" => is_sound = true,
                _ => {}
            },
            Ok(Event::Empty(tag)) if tag.local_name().as_ref() == "si" => at += 1,
            Ok(Event::Text(piece)) if is_text => text += &piece.xml10_content(),
            Ok(Event::GeneralRef(letter)) if is_text => add(&mut text, &letter),
            Ok(Event::End(tag)) => match tag.local_name().as_ref() {
                "t" => is_text = false,
                "rPh" => is_sound = false,
                "si" => {
                    if wanted.contains(&at) {
                        words.insert(at, std::mem::take(&mut text));
                    }
                    if at == last {
                        return words;
                    }
                    at += 1;
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => return words,
            _ => {}
        }
    }
}

/// A workbook of LibreOffice, whose sheets stand in one part after the other.
fn open(archive: &mut Archive<'_>) -> Option<Glance> {
    let facts = open_document_facts(archive);
    let (part, _) = archive.part("content.xml")?;
    let mut reader = Reader::from_reader(BufReader::new(part.take(MOST_WORDS)));
    let (sheets, is_whole) = sheets(&mut reader);
    let count = sheets.len();
    let mut tables = Vec::new();
    let mut others = Vec::new();
    for (at, sheet) in sheets.into_iter().enumerate() {
        if at >= MOST_SHEETS {
            others.push(format!("Sheet “{}”", sheet.name));
            continue;
        }
        // Of the one in which the reading ended, nobody knows how long it is.
        let (more, count) = match is_whole || at + 1 < count {
            true => (sheet.last.into(), Count::Exactly(sheet.count)),
            false => (Vec::new(), Count::Unknown),
        };
        tables.push(Rows { first: sheet.rows, more, count }.into_table(Some(sheet.name)));
    }
    Some(Glance { kind: "Workbook (OpenDocument)".into(), facts, tables, others, ..Glance::default() })
}

#[derive(Default)]
struct OpenSheet {
    name: String,
    rows: Vec<Vec<String>>,
    last: VecDeque<Vec<String>>,
    count: u64,
}

/// The sheets, and whether that is all of them.
fn sheets(reader: &mut Reader<impl BufRead>) -> (Vec<OpenSheet>, bool) {
    let mut sheets: Vec<OpenSheet> = Vec::new();
    let (mut row, mut again, mut cells, mut said, mut text) = (Vec::new(), 1, 1, None, String::new());
    let (mut in_cell, mut empty_rows) = (false, 0);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let event = match reader.read_event_into(&mut buffer) {
            Ok(event) => event,
            Err(_) => return (sheets, false),
        };
        let is_empty = matches!(event, Event::Empty(_));
        match &event {
            Event::Start(tag) | Event::Empty(tag) => match tag.local_name().as_ref() {
                "table" => {
                    let name = value(tag, "table:name").unwrap_or_default();
                    sheets.push(OpenSheet { name, ..OpenSheet::default() });
                }
                "table-row" => {
                    row.clear();
                    again = times(tag, "table:number-rows-repeated");
                }
                "table-cell" | "covered-table-cell" => {
                    text.clear();
                    cells = times(tag, "table:number-columns-repeated").min(1_000);
                    said =
                        value(tag, "office:date-value").map(|day| day.trim_end_matches("T00:00:00").replace('T', " "));
                    in_cell = !is_empty;
                    if is_empty {
                        row.extend((0..cells).map(|_| String::new()));
                    }
                }
                _ => {}
            },
            Event::Text(piece) if in_cell => text += &piece.xml10_content(),
            Event::GeneralRef(letter) if in_cell => add(&mut text, letter),
            Event::End(tag) => match tag.local_name().as_ref() {
                "table-cell" | "covered-table-cell" => {
                    let cell = said.take().unwrap_or_else(|| text.trim().to_owned());
                    row.extend((0..cells).map(|_| cell.clone()));
                    in_cell = false;
                }
                "table-row" => {
                    let Some(sheet) = sheets.last_mut() else { continue };
                    while row.last().is_some_and(String::is_empty) {
                        row.pop();
                    }
                    // Sheets end with a million empty rows.
                    if row.is_empty() {
                        empty_rows += again;
                        continue;
                    }
                    sheet.count += std::mem::take(&mut empty_rows) + again;
                    let room = (MOST_ROWS - sheet.rows.len()) as u64;
                    sheet.rows.extend((0..again.min(room)).map(|_| row.clone()));
                    for _ in 0..again.saturating_sub(room).min(LAST as u64) {
                        keep_last(&mut sheet.last, row.clone());
                    }
                }
                "table" => empty_rows = 0,
                _ => {}
            },
            Event::Eof => return (sheets, true),
            _ => {}
        }
    }
}

fn times(tag: &BytesStart<'_>, name: &str) -> u64 {
    value(tag, name).and_then(|times| times.parse().ok()).unwrap_or(1)
}
