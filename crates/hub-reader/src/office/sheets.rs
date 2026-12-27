//! Workbooks of Excel and other programs.

use std::io::Cursor;

use calamine::{Data, Reader as _, open_workbook_auto_from_rs};

use super::{
    Archive, Relations,
    markup::{Reader, Styles, attribute},
    open, parse,
    word::take_flow,
};
use crate::{enclosed::Take, flow::Flow};

/// The sheets of a workbook by name, with a line for every row and tabs between cells.
pub fn texts(bytes: &[u8], most: usize) -> Option<Vec<(String, String)>> {
    let mut book = open_workbook_auto_from_rs(Cursor::new(bytes.to_vec())).ok()?;
    let mut sheets = Vec::new();
    for name in book.sheet_names() {
        let mut text = String::new();
        // One with only a chart on it still counts.
        let range = book.worksheet_range(&name).unwrap_or_default();
        for row in range.rows().filter(|row| row.iter().any(|cell| *cell != Data::Empty)) {
            if text.len() > most {
                break;
            }
            let cells: Vec<String> = row.iter().map(cell).collect();
            text += cells.join("\t").trim_end();
            text.push('\n');
        }
        sheets.push((name, text));
    }
    Some(sheets)
}

pub fn cell(cell: &Data) -> String {
    match cell {
        // Days are numbers in there, which nobody would search for.
        Data::DateTime(when) if when.is_datetime() => {
            let (year, month, day, hour, minute, ..) = when.to_ymd_hms_milli();
            let time = if (hour, minute) == (0, 0) { String::new() } else { format!(" {hour:02}:{minute:02}") };
            format!("{year}-{month:02}-{day:02}{time}")
        }
        cell => cell.to_string(),
    }
}

struct Plain;

impl Styles for Plain {}

pub fn take(bytes: &[u8], taker: &mut impl Take) -> Option<()> {
    // The oldest kind is no archive, and has its pictures in a way of its own.
    let Some(mut archive) = Archive::open(bytes) else {
        return open_workbook_auto_from_rs(Cursor::new(bytes.to_vec())).ok().map(drop);
    };
    if archive.text("content.xml").is_some() {
        return open::take(bytes, taker);
    }
    // In the oldest kind of new ones, the list is not XML.
    let Some(xml) = archive.text("xl/workbook.xml") else { return Some(()) };
    let sheets = archive.relations("xl/workbook.xml");
    let document = parse(&xml)?;
    let all = document.descendants().filter(|node| node.tag_name().name() == "sheet");
    for (number, sheet) in (1..).zip(all) {
        let name = attribute(sheet, "name").map(str::to_owned);
        let Some(sheet) = attribute(sheet, "id").and_then(|id| sheets.get(id)) else { continue };
        let on_sheet = archive.relations(sheet);
        let mut parts: Vec<&String> = on_sheet.values().filter(|part| part.contains("/drawings/drawing")).collect();
        parts.sort();
        for part in parts {
            let xml = archive.text(part).unwrap_or_default();
            let relations = archive.relations(part);
            let mut reader = Reader { archive: &mut archive, relations, styles: &Plain, flow: Flow::default() };
            if let Some(document) = parse(&xml) {
                reader.read(document.root(), "", 0);
            }
            let flow = reader.flow;
            take_flow(flow, Some(number), name.clone(), &mut archive, taker);
        }
        // Files that somebody put on the sheet.
        let files = files(&on_sheet);
        take_flow(files, Some(number), name, &mut archive, taker);
    }
    Some(())
}

fn files(on_sheet: &Relations) -> Flow {
    let mut files: Vec<&String> = on_sheet.values().filter(|part| part.contains("/embeddings/")).collect();
    files.sort();
    let mut flow = Flow::default();
    for at in files {
        flow.show(crate::flow::Thing { at: at.clone(), is_file: true, ..Default::default() });
    }
    flow
}
