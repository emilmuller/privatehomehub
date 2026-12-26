//! Documents: what they say about themselves, and how they begin.

use std::io::SeekFrom;

use super::{BEGINNING, Glance, Source, shortened};
use crate::{
    Kind,
    office::{self, Archive, parse},
    read,
};

/// Some kinds can only be read as a whole.
const LARGEST_WHOLE: u64 = 48 << 20;

/// Documents that are archives. Nothing if it is something else.
pub fn new(name: &str, mime: &str, source: &mut dyn Source) -> Option<Glance> {
    let mut archive = Archive::over(&mut *source)?;
    let (kind, facts, pages) = if archive.has("word/document.xml") {
        ("Word document", office_facts(&mut archive), vec![office::word::text_of(&mut archive)?])
    } else if archive.has("ppt/presentation.xml") {
        ("PowerPoint presentation", office_facts(&mut archive), office::slides::texts_of(&mut archive)?)
    } else {
        let mime = archive.text("mimetype").unwrap_or_default();
        if mime.contains("epub") {
            drop(archive);
            let len = source.seek(SeekFrom::End(0)).ok()?;
            return whole(name, "application/epub+zip", source, len);
        }
        let kind = match mime.trim().strip_prefix("application/vnd.oasis.opendocument.")? {
            "text" => "Document (OpenDocument)",
            "presentation" => "Presentation (OpenDocument)",
            _ => return None,
        };
        (kind, open_document_facts(&mut archive), office::open::texts_of(&mut archive)?)
    };
    let _ = mime;
    Some(Glance { kind: kind.into(), facts, text: beginning(pages), ..Glance::default() })
}

/// Documents that have to be read from beginning to end, such as PDFs.
pub fn whole(name: &str, mime: &str, source: &mut dyn Source, len: u64) -> Option<Glance> {
    let kind = Kind::of(name, mime)?;
    let named = match kind {
        Kind::Pdf => "PDF document",
        Kind::Mail => "Saved email",
        Kind::Book => "E-book",
        Kind::Web => "Web page",
        _ => return None,
    };
    let mut glance = Glance { kind: named.into(), ..Glance::default() };
    if len > LARGEST_WHOLE {
        return Some(glance);
    }
    source.seek(SeekFrom::Start(0)).ok()?;
    let mut bytes = Vec::new();
    source.read_to_end(&mut bytes).ok()?;
    if kind == Kind::Pdf {
        let document = crate::pdf::Document::open(&bytes)?;
        glance.facts = document.facts();
        let mut pages = document.pages();
        let mut texts = Vec::new();
        // The first page is often only a title.
        while texts.iter().map(String::len).sum::<usize>() < BEGINNING
            && texts.len() < 4
            && let Some(page) = pages.next_page()
        {
            texts.push(page.text().unwrap_or_default());
        }
        glance.text = beginning(texts);
        return Some(glance);
    }
    let reading = read(name, mime, &bytes, None).ok()?;
    if kind == Kind::Book {
        glance.facts.push(("Chapters", reading.pages.len().to_string()));
    }
    glance.text = beginning(reading.pages.into_iter().map(|page| page.text));
    Some(glance)
}

fn beginning(pages: impl IntoIterator<Item = String>) -> String {
    let mut text = String::new();
    for page in pages.into_iter().filter(|page| !page.trim().is_empty()) {
        if !text.is_empty() {
            text += "\n\n";
        }
        text += page.trim();
        if text.len() > BEGINNING * 4 {
            break;
        }
    }
    shortened(&text, BEGINNING)
}

/// What somebody wrote into the properties of a Microsoft document.
pub fn office_facts(archive: &mut Archive<'_>) -> Vec<(&'static str, String)> {
    facts(archive, "docProps/core.xml")
}

pub fn open_document_facts(archive: &mut Archive<'_>) -> Vec<(&'static str, String)> {
    facts(archive, "meta.xml")
}

fn facts(archive: &mut Archive<'_>, part: &str) -> Vec<(&'static str, String)> {
    let xml = archive.text(part).unwrap_or_default();
    let Some(document) = parse(&xml) else { return Vec::new() };
    let said = |name: &str| {
        let found = document.descendants().find(|node| node.tag_name().name() == name)?;
        found.text().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
    };
    let day = |name: &str| Some(said(name)?.get(..10)?.to_owned());
    let all = [
        ("Title", said("title")),
        ("Subject", said("subject")),
        ("Description", said("description")),
        ("Keywords", said("keywords").or_else(|| said("keyword"))),
        ("Written by", said("creator").or_else(|| said("initial-creator"))),
        ("Created", day("created").or_else(|| day("creation-date"))),
        ("Last saved", day("modified").or_else(|| day("date"))),
    ];
    all.into_iter().filter_map(|(name, value)| Some((name, value?))).collect()
}
