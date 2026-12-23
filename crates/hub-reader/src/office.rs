//! Documents of office programs: archives with XML in them.

use std::io::{Cursor, Read};

use calamine::{Data, Reader, open_workbook_auto_from_rs};
use roxmltree::Document;
use zip::ZipArchive;

/// A document that is larger than this when unpacked is a trap.
const MOST_UNPACKED: u64 = 50 << 20;

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn part(archive: &mut Archive, name: &str) -> Option<String> {
    let mut xml = String::new();
    archive.by_name(name).ok()?.take(MOST_UNPACKED).read_to_string(&mut xml).ok()?;
    Some(xml)
}

/// The text of a part, a paragraph on each line.
fn lines(xml: &str) -> Option<String> {
    let document = Document::parse(xml).ok()?;
    let mut text = String::new();
    for node in document.descendants() {
        match node.tag_name().name() {
            "p" | "h" if !text.is_empty() && !text.ends_with(['\n', '\t']) => text.push('\n'),
            "tr" if !text.ends_with('\n') => text.push('\n'),
            "tc" if !text.ends_with('\n') => text.push('\t'),
            "tab" => text.push('\t'),
            "br" | "line-break" => text.push('\n'),
            // Microsoft puts all text in these.
            "t" => text.push_str(node.text().unwrap_or_default()),
            _ => {}
        }
    }
    Some(text)
}

pub fn word(bytes: &[u8]) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut text = lines(&part(&mut archive, "word/document.xml")?)?;
    // Letterheads often have the only mention of who a document is from.
    let mut others: Vec<String> = archive.file_names().flatten().map(|name| name.into_owned()).collect();
    others.retain(|name| {
        let name = name.strip_prefix("word/").unwrap_or_default();
        name.ends_with(".xml") && ["header", "footer", "footnotes"].iter().any(|start| name.starts_with(start))
    });
    others.sort();
    for name in others {
        let more = part(&mut archive, &name).and_then(|xml| lines(&xml)).unwrap_or_default();
        if !more.trim().is_empty() && !text.contains(more.trim()) {
            text.push('\n');
            text += more.trim();
        }
    }
    Some(text)
}

/// The text of every slide with what its speaker noted.
pub fn slides(bytes: &[u8]) -> Option<Vec<String>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut texts = Vec::new();
    for number in 1.. {
        let Some(slide) = part(&mut archive, &format!("ppt/slides/slide{number}.xml")) else { break };
        let mut text = lines(&slide)?;
        if let Some(notes) = part(&mut archive, &format!("ppt/notesSlides/notesSlide{number}.xml")) {
            text.push('\n');
            text += &lines(&notes)?;
        }
        texts.push(text);
    }
    (!texts.is_empty()).then_some(texts)
}

/// The text of what LibreOffice and others write.
pub fn open_document(bytes: &[u8]) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let xml = part(&mut archive, "content.xml")?;
    let document = Document::parse(&xml).ok()?;
    let mut text = String::new();
    for paragraph in document.descendants().filter(|node| matches!(node.tag_name().name(), "p" | "h")) {
        for node in paragraph.descendants() {
            match node.tag_name().name() {
                "s" => text.push(' '),
                "tab" => text.push('\t'),
                "line-break" => text.push('\n'),
                _ if node.is_text() => text.push_str(node.text().unwrap_or_default()),
                _ => {}
            }
        }
        text.push('\n');
    }
    Some(text)
}

/// The sheets of a workbook by name, with a line for every row and tabs between cells.
pub fn sheets(bytes: &[u8], most: usize) -> Option<Vec<(String, String)>> {
    let mut book = open_workbook_auto_from_rs(Cursor::new(bytes.to_vec())).ok()?;
    let mut sheets = Vec::new();
    for name in book.sheet_names() {
        let Ok(range) = book.worksheet_range(&name) else { continue };
        let mut text = String::new();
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

fn cell(cell: &Data) -> String {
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

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;

    fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            writer.start_file(*name, SimpleFileOptions::default()).unwrap();
            writer.write_all(xml.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn rows_of_a_table_stay_together() {
        let table = "<w:tbl><w:tr><w:tc><w:p><w:t>Kjele</w:t></w:p></w:tc><w:tc><w:p><w:t>2019</w:t></w:p></w:tc></w:tr>\
            <w:tr><w:tc><w:p><w:t>Tak</w:t></w:p></w:tc><w:tc><w:p><w:t>2004</w:t></w:p></w:tc></w:tr></w:tbl>";
        let document = format!("<w:d xmlns:w='w'><w:p><w:t>Hus</w:t></w:p>{table}</w:d>");
        let head = "<w:d xmlns:w='w'><w:p><w:t>Takst AS</w:t></w:p></w:d>";
        let text = word(&archive(&[("word/document.xml", &document), ("word/header1.xml", head)])).unwrap();
        assert_eq!(text, "Hus\nKjele\t2019\nTak\t2004\nTakst AS");
    }

    #[test]
    fn slides_and_open_documents() {
        let slide = |text| format!("<p:s xmlns:p='p'><p:p><p:t>{text}</p:t></p:p></p:s>");
        let deck = archive(&[("ppt/slides/slide1.xml", &slide("En")), ("ppt/slides/slide2.xml", &slide("To"))]);
        assert_eq!(slides(&deck).unwrap(), ["En", "To"]);
        let text = "<o xmlns:t='t'><t:h>Hei</t:h><t:p>Vi<t:s/><t:span>ses</t:span></t:p></o>";
        assert_eq!(open_document(&archive(&[("content.xml", text)])).unwrap(), "Hei\nVi ses\n");
    }
}
