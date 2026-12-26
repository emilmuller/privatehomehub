//! What Office saved before 2007, and rich text. The first is turned into what Office saves today, so that nothing else has
//! to know of it. Programs also give the old endings to newer files, so what counts is how the content begins.

use std::{
    borrow::Cow,
    io::Cursor,
};

use office_oxide::{Document, DocumentFormat, create::create_from_ir_to_writer};
use rtf_parser_tt::RtfDocument;

/// How a file begins that holds several others, in the way of Office before 2007.
const OLD: &[u8] = &[0xd0, 0xcf, 0x11, 0xe0];

/// Something of Word the way it is saved today. Nothing if it is damaged or locked.
pub fn word(bytes: &[u8]) -> Option<Cow<'_, [u8]>> {
    modern(bytes, DocumentFormat::Doc, DocumentFormat::Docx)
}

/// The same for PowerPoint.
pub fn slides(bytes: &[u8]) -> Option<Cow<'_, [u8]>> {
    modern(bytes, DocumentFormat::Ppt, DocumentFormat::Pptx)
}

fn modern(bytes: &[u8], before: DocumentFormat, now: DocumentFormat) -> Option<Cow<'_, [u8]>> {
    if !bytes.starts_with(OLD) {
        return Some(bytes.into());
    }
    let document = Document::from_reader(Cursor::new(bytes.to_vec()), before).ok()?;
    let mut modern = Cursor::new(Vec::new());
    create_from_ir_to_writer(&document.to_ir(), now, &mut modern).ok()?;
    Some(modern.into_inner().into())
}

pub fn is_rich_text(bytes: &[u8]) -> bool {
    bytes.starts_with(b"{\\rtf")
}

/// The words of rich text.
pub fn rich_text(bytes: &[u8]) -> Option<String> {
    Some(RtfDocument::from_bytes(bytes).ok()?.get_text())
}
