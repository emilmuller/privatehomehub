//! Gets the words out of documents, scans and photos, so that they can be searched and quoted.
//!
//! What is text already is taken as it is. Only what is a picture is looked at, because that takes seconds a page on
//! the small computers that homes run on.

mod office;
mod pdf;

use hub_vision::{Words, text_of};
use image::DynamicImage;
use mail_parser::MessageParser;

/// Goes up when this reads something better, so that what was read before is read again.
pub const VERSION: i32 = 1;

/// A longer book is only searched by its beginning.
const MOST_TEXT: usize = 4_000_000;
/// As many pages of a scan are looked at.
const MOST_SCANNED: usize = 200;
/// A mail in a mail in a mail is enough.
const DEEPEST: usize = 3;

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("there are no words in this kind of file")]
    Unknown,
    #[error("the file is damaged or locked with a password")]
    Damaged,
    #[error(transparent)]
    Words(#[from] hub_vision::VisionError),
}

/// A page of a document, a slide, a sheet, or an attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// What to call it if it is more than a number: the name of a sheet or an attachment.
    pub name: Option<String>,
    pub text: String,
    /// Whether the words were read from a picture, so that some may be wrong.
    pub seen: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// In order, also those without words, so that the third is page 3.
    pub pages: Vec<Page>,
    /// Some of it was left out, because it is too long.
    pub is_cut: bool,
    /// Some of it is a picture, and there was nothing to look at it with.
    pub unseen: bool,
}

/// How to open a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Mail,
    Word,
    Slides,
    OpenDocument,
    Sheets,
    Picture,
    Text,
}

impl Kind {
    /// What a file is, or nothing if there are no words to get out of it.
    pub fn of(name: &str, mime: &str) -> Option<Self> {
        let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).unwrap_or_default();
        Some(match ending.as_str() {
            "pdf" => Self::Pdf,
            "eml" => Self::Mail,
            "docx" | "docm" | "dotx" => Self::Word,
            "pptx" | "pptm" | "ppsx" => Self::Slides,
            "odt" | "odp" => Self::OpenDocument,
            "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => Self::Sheets,
            "txt" | "md" | "csv" | "tsv" | "json" | "xml" | "yaml" | "yml" | "toml" | "ini" | "log" | "ics" | "vcf" => {
                Self::Text
            }
            _ if mime == "application/pdf" => Self::Pdf,
            _ if mime == "message/rfc822" => Self::Mail,
            // Drawings are text only to a computer.
            _ if mime.starts_with("image/svg") => return None,
            _ if mime.starts_with("image/") => Self::Picture,
            _ if mime.starts_with("text/") => Self::Text,
            _ => return None,
        })
    }
}

/// Takes from milliseconds to minutes, on one or a few threads. Files come from anywhere, so call this where a crash
/// does no harm. Without `words`, only what is text already is read.
pub fn read(name: &str, mime: &str, bytes: &[u8], words: Option<&Words>) -> Result<Reading, ReadError> {
    let mut reader = Reader { words, reading: Reading::default(), text: 0, scanned: 0 };
    reader.add(name, mime, bytes, 0)?;
    Ok(reader.reading)
}

struct Reader<'a> {
    words: Option<&'a Words>,
    reading: Reading,
    text: usize,
    scanned: usize,
}

impl Reader<'_> {
    fn add(&mut self, name: &str, mime: &str, bytes: &[u8], depth: usize) -> Result<(), ReadError> {
        match Kind::of(name, mime).ok_or(ReadError::Unknown)? {
            Kind::Pdf => self.add_pdf(bytes)?,
            Kind::Mail => self.add_mail(bytes, depth)?,
            Kind::Word => self.add_text(None, &office::word(bytes).ok_or(ReadError::Damaged)?, false),
            Kind::OpenDocument => self.add_text(None, &office::open_document(bytes).ok_or(ReadError::Damaged)?, false),
            Kind::Slides => {
                for slide in office::slides(bytes).ok_or(ReadError::Damaged)? {
                    self.add_text(None, &slide, false);
                }
            }
            Kind::Sheets => {
                for (name, rows) in office::sheets(bytes, MOST_TEXT).ok_or(ReadError::Damaged)? {
                    self.add_text(Some(name), &rows, false);
                }
            }
            Kind::Picture => {
                if self.words.is_none() {
                    self.reading.unseen = true;
                    return Ok(());
                }
                let picture = hub_media::open(bytes).map_err(|_| ReadError::Damaged)?;
                self.look(None, picture)?;
            }
            Kind::Text => self.add_text(None, &plain(bytes), false),
        }
        Ok(())
    }

    fn add_text(&mut self, name: Option<String>, text: &str, seen: bool) {
        // Databases can't keep these, and they mean nothing.
        let text = text.replace('\0', "");
        let text = text.trim();
        let end = text.floor_char_boundary(MOST_TEXT.saturating_sub(self.text));
        self.reading.is_cut |= end < text.len();
        self.text += end;
        self.reading.pages.push(Page { name, text: text[..end].into(), seen });
    }

    fn look(&mut self, name: Option<String>, picture: DynamicImage) -> Result<(), ReadError> {
        let text = match self.words {
            Some(words) if self.scanned < MOST_SCANNED => {
                self.scanned += 1;
                text_of(&words.read(&picture.into_rgb8())?)
            }
            _ => {
                self.reading.is_cut = true;
                String::new()
            }
        };
        self.add_text(name, &text, true);
        Ok(())
    }

    fn add_pdf(&mut self, bytes: &[u8]) -> Result<(), ReadError> {
        let document = pdf::Document::open(bytes).ok_or(ReadError::Damaged)?;
        let mut pages = document.pages();
        while let Some(page) = pages.next_page() {
            if self.text >= MOST_TEXT {
                self.reading.is_cut = true;
                break;
            }
            match page.text() {
                Some(text) => self.add_text(None, &text, false),
                None if self.words.is_some() && self.scanned < MOST_SCANNED => match page.picture() {
                    Some(picture) => self.look(None, picture)?,
                    None => self.add_text(None, "", true),
                },
                None => {
                    self.reading.is_cut |= self.words.is_some();
                    self.reading.unseen |= self.words.is_none();
                    self.add_text(None, "", true);
                }
            }
        }
        Ok(())
    }

    fn add_mail(&mut self, bytes: &[u8], depth: usize) -> Result<(), ReadError> {
        let mail = MessageParser::default().parse(bytes).ok_or(ReadError::Damaged)?;
        let mut text = String::new();
        for (word, people) in [("From", mail.from()), ("To", mail.to())] {
            let people = people.into_iter().flat_map(|people| people.mailboxes());
            let people =
                people.map(|one| [one.name(), one.address()].into_iter().flatten().collect::<Vec<_>>().join(" "));
            let people = people.collect::<Vec<_>>().join(", ");
            if !people.is_empty() {
                text += &format!("{word}: {people}\n");
            }
        }
        if let Some(date) = mail.date() {
            text += &format!("Date: {}\n", date.to_rfc3339());
        }
        if let Some(subject) = mail.subject() {
            text += &format!("Subject: {subject}\n");
        }
        text += "\n";
        text += &mail.body_text(0).unwrap_or_default();
        self.add_text(None, &text, false);
        for part in mail.attachments() {
            let nested = part.nested().map(|nested| format!("{}.eml", nested.subject().unwrap_or("Forwarded email")));
            let name = nested.or_else(|| part.attachment_name().map(str::to_owned)).unwrap_or("Attachment".into());
            let (_, mime) = hub_media::kind("", &name);
            let bytes = part.decoded();
            // Logos and what counts whether somebody opened it.
            const SMALL: usize = 20_000;
            if depth == DEEPEST || mime.starts_with("image/") && bytes.len() < SMALL {
                continue;
            }
            let before = self.reading.pages.len();
            // One that is broken does not make the rest unreadable.
            let _ = self.add(&name, &mime, &bytes, depth + 1);
            for page in &mut self.reading.pages[before..] {
                page.name = Some(page.name.take().map_or(name.clone(), |inner| format!("{name}, {inner}")));
            }
        }
        Ok(())
    }
}

/// Text as computers save it: mostly UTF-8, sometimes UTF-16, and the old way of Windows in Western Europe.
fn plain(bytes: &[u8]) -> String {
    let wide = |of: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|pair| of([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => match str::from_utf8(bytes) {
            Ok(text) => text.trim_start_matches('\u{feff}').into(),
            Err(_) => bytes.iter().map(|&byte| char::from(byte)).collect(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, bytes: &[u8]) -> Vec<Page> {
        read(name, "", bytes, None).unwrap().pages
    }

    #[test]
    fn a_mail_brings_its_attachments() {
        let mail = "From: Skolen <post@skolen.example>\r\nDate: Mon, 4 Jan 2027 09:00:00 +0100\r\nSubject: Tur\r\n\
            Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
            Vi drar på tur.\r\n--b\r\nContent-Type: text/plain; name=\"liste.txt\"\r\n\
            Content-Disposition: attachment; filename=\"liste.txt\"\r\n\r\nMatpakke og regntøy\r\n--b--\r\n";
        let pages = text("Tur.eml", mail.as_bytes());
        assert!(pages[0].text.contains("Skolen post@skolen.example") && pages[0].text.ends_with("Vi drar på tur."));
        assert_eq!((pages[1].name.as_deref(), pages[1].text.as_str()), (Some("liste.txt"), "Matpakke og regntøy"));
    }

    #[test]
    fn old_text_keeps_its_letters() {
        assert_eq!(text("a.txt", b"Bl\xe5b\xe6r")[0].text, "Blåbær");
        assert_eq!(text("a.txt", b"\xff\xfe\xe5\0\n\0b\0")[0].text, "å\nb");
    }

    #[test]
    fn says_what_it_cannot_read() {
        assert!(matches!(read("a.zip", "application/zip", b"PK", None), Err(ReadError::Unknown)));
        assert!(matches!(read("a.pdf", "", b"%PDF-1.7 nothing", None), Err(ReadError::Damaged)));
        assert!(matches!(read("a.docx", "", b"PK", None), Err(ReadError::Damaged)));
        assert!(read("a.jpg", "image/jpeg", b"", None).unwrap().unseen);
    }
}
