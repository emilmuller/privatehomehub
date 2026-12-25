//! Turns what somebody handed in into something a model can look at.
//!
//! Every page becomes a picture, also those of a PDF: that works with everything somebody can print, and with every model
//! that can see. Only what was text to begin with stays text.

use std::io::{Cursor, Read};

use base64::{Engine, prelude::BASE64_STANDARD};
use hayro::{
    PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings, hayro_syntax::Pdf,
    vello_cpu::color::palette::css::WHITE,
};
use hub_ai::Content;
use hub_protocol::papers::Page;
use image::{DynamicImage, GenericImageView, ImageFormat, ImageReader, RgbaImage, codecs::jpeg::JpegEncoder};
use jiff::civil::Date;
use mail_parser::MessageParser;

/// Enough to read the small print on a page of A4, and about as much as models look at.
const LONGEST_SIDE: u32 = 1800;
/// Nobody wants to pay for having a book read because it was dropped in the wrong place.
pub const MOST_PAGES: usize = 10;
/// About as much text as fits on that many pages.
const MOST_TEXT: usize = 40_000;
/// A mail in a mail in a mail is enough.
const DEEPEST: usize = 3;
/// A document that is larger than this when unpacked is a trap.
const MOST_UNPACKED: u64 = 50 << 20;

#[derive(Debug, thiserror::Error)]
pub enum LetterError {
    #[error("The hub can't read {0}. Photos, PDFs, Word documents, saved emails and text files are supported")]
    Unknown(String),
    #[error("{0} is damaged or password-protected")]
    Damaged(String),
    #[error("There is no text in it")]
    Empty,
}

/// One file as somebody handed it in.
pub struct Sheet {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl Sheet {
    fn ending(&self) -> String {
        self.name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).unwrap_or_default()
    }

    pub fn is_email(&self) -> bool {
        self.mime == "message/rfc822" || self.ending() == "eml"
    }
}

/// What a model gets to see of a letter.
#[derive(Default)]
pub struct Letter {
    pub content: Vec<Content>,
    pages: usize,
    text: usize,
    /// Some of it was left out, because it is too long.
    pub is_cut: bool,
}

impl Letter {
    /// Takes a while. Files come from anywhere, so call this where a crash does no harm.
    pub fn open(sheets: Vec<Sheet>) -> Result<Self, LetterError> {
        let mut letter = Self::default();
        for sheet in sheets {
            letter.add(&sheet, 0)?;
        }
        if letter.content.is_empty() { Err(LetterError::Empty) } else { Ok(letter) }
    }

    /// Whether all of it was text, so that there is nothing to copy from a picture.
    pub fn is_text(&self) -> bool {
        self.pages == 0
    }

    /// The text in it that did not have to be read from a picture.
    pub fn text(&self) -> String {
        let texts = self.content.iter().filter_map(|content| match content {
            Content::Text { text } => Some(text.as_str()),
            Content::Image { .. } => None,
        });
        texts.collect::<Vec<_>>().join("\n\n")
    }

    /// The same for people.
    pub fn pages(self) -> Vec<Page> {
        let page = |content| match content {
            Content::Text { text } => Page::Text { text },
            Content::Image { data, .. } => {
                let picture = BASE64_STANDARD.decode(data).unwrap_or_default();
                let size = ImageReader::with_format(Cursor::new(&picture), ImageFormat::Jpeg).into_dimensions();
                let shape = size.map_or(1., |(width, height)| width as f32 / height.max(1) as f32);
                Page::Picture { picture: picture.into(), shape }
            }
        };
        self.content.into_iter().map(page).collect()
    }

    fn add(&mut self, sheet: &Sheet, depth: usize) -> Result<(), LetterError> {
        let damaged = || LetterError::Damaged(sheet.name.clone());
        let ending = sheet.ending();
        let is = |mime: &str, endings: &[&str]| sheet.mime == mime || endings.contains(&ending.as_str());
        if sheet.bytes.starts_with(b"%PDF") || is("application/pdf", &["pdf"]) {
            self.add_pdf(&sheet.bytes).ok_or_else(damaged)
        } else if sheet.is_email() {
            self.add_mail(&sheet.bytes, depth).ok_or_else(damaged)
        } else if ending == "docx" {
            let text = word(&sheet.bytes).ok_or_else(damaged)?;
            self.add_text(&text);
            Ok(())
        } else if sheet.mime.starts_with("image/") {
            let picture = hub_media::open(&sheet.bytes).map_err(|_| damaged())?;
            self.add_picture(picture).ok_or_else(damaged)
        } else if sheet.mime.starts_with("text/") || is("text/plain", &["txt", "md"]) {
            self.add_text(&String::from_utf8_lossy(&sheet.bytes));
            Ok(())
        } else {
            Err(LetterError::Unknown(sheet.name.clone()))
        }
    }

    fn add_text(&mut self, text: &str) {
        let text = text.trim();
        let room = MOST_TEXT.saturating_sub(self.text);
        let end = text.floor_char_boundary(room);
        self.is_cut |= end < text.len();
        self.text += end;
        if end > 0 {
            self.content.push(Content::Text { text: text[..end].into() });
        }
    }

    fn add_picture(&mut self, picture: DynamicImage) -> Option<()> {
        if self.pages == MOST_PAGES {
            self.is_cut = true;
            return Some(());
        }
        let (width, height) = picture.dimensions();
        let picture = if width.max(height) > LONGEST_SIDE {
            picture.resize(LONGEST_SIDE, LONGEST_SIDE, image::imageops::FilterType::CatmullRom)
        } else {
            picture
        };
        let mut jpeg = Vec::new();
        picture.to_rgb8().write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, 88)).ok()?;
        self.pages += 1;
        self.content.push(Content::Image { media_type: "image/jpeg".into(), data: BASE64_STANDARD.encode(jpeg) });
        Some(())
    }

    fn add_pdf(&mut self, bytes: &[u8]) -> Option<()> {
        let pdf = Pdf::new(bytes.to_vec()).ok()?;
        let cache = RenderCache::new();
        let (reading, drawing) = (InterpreterSettings::default(), RenderSettings::default());
        for page in pdf.pages().iter() {
            if self.pages == MOST_PAGES {
                self.is_cut = true;
                break;
            }
            let (width, height) = page.render_dimensions();
            let scale = LONGEST_SIDE as f32 / width.max(height).max(1.);
            let size = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
            let drawn = hayro::render(page, &cache, &reading, &drawing, &size);
            let (width, height) = (u32::from(drawn.width()), u32::from(drawn.height()));
            // The paper is white, so no part of it is transparent.
            let picture = RgbaImage::from_raw(width, height, drawn.data_as_u8_slice().to_vec())?;
            self.add_picture(picture.into())?;
        }
        Some(())
    }

    fn add_mail(&mut self, bytes: &[u8], depth: usize) -> Option<()> {
        let mail = MessageParser::default().parse(bytes)?;
        let mut text = String::new();
        if let Some(from) = mail.from().and_then(|from| from.first()) {
            let name = [from.name(), from.address()].into_iter().flatten().collect::<Vec<_>>().join(", ");
            text += &format!("From: {name}\n");
        }
        if let Some(date) = mail.date() {
            text += &sent(&date);
        }
        if let Some(subject) = mail.subject() {
            text += &format!("Subject: {subject}\n");
        }
        text += "\n";
        text += &mail.body_text(0).unwrap_or_default();
        self.add_text(&text);
        for part in mail.attachments() {
            if let Some(nested) = part.nested() {
                if depth < DEEPEST {
                    let name = nested.subject().unwrap_or("The forwarded email");
                    let sheet = Sheet {
                        name: format!("{name}.eml"),
                        mime: "message/rfc822".into(),
                        bytes: part.decoded().into_owned(),
                    };
                    // One that is broken does not make the rest unreadable.
                    let _ = self.add(&sheet, depth + 1);
                }
                continue;
            }
            let name = part.attachment_name().unwrap_or("Attachment").to_owned();
            let (_, mime) = hub_media::kind("", &name);
            let bytes = part.decoded().into_owned();
            // Logos and what counts whether somebody opened it.
            const SMALL: usize = 20_000;
            if mime.starts_with("image/") && bytes.len() < SMALL {
                continue;
            }
            let _ = self.add(&Sheet { name, mime, bytes }, depth + 1);
        }
        Some(())
    }
}

/// The text of a Word document, a paragraph on each line.
fn word(bytes: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut xml = String::new();
    archive.by_name("word/document.xml").ok()?.take(MOST_UNPACKED).read_to_string(&mut xml).ok()?;
    let document = roxmltree::Document::parse(&xml).ok()?;
    let mut text = String::new();
    for node in document.descendants() {
        match node.tag_name().name() {
            "p" if !text.ends_with('\n') => text.push('\n'),
            "tab" | "tc" => text.push('\t'),
            "br" => text.push('\n'),
            "t" => text.push_str(node.text().unwrap_or_default()),
            _ => {}
        }
    }
    Some(text)
}

/// When an email was written, on the clock of whoever wrote it.
fn sent(date: &mail_parser::DateTime) -> String {
    let day = Date::new(date.year as i16, date.month as i8, date.day as i8);
    let day = day.map(|day| day.at(date.hour as i8, date.minute as i8, 0, 0));
    day.map(|day| format!("Date: {}\n", day.strftime("%A %-d %B %Y, %H:%M"))).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(name: &str, mime: &str, bytes: &[u8]) -> Sheet {
        Sheet { name: name.into(), mime: mime.into(), bytes: bytes.into() }
    }

    #[test]
    fn a_mail_brings_its_attachments() {
        let mail = "From: Skolen <post@skolen.example>\r\nDate: Mon, 4 Jan 2027 09:00:00 +0100\r\nSubject: Tur\r\n\
            Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
            Vi drar på tur.\r\n--b\r\nContent-Type: text/plain; name=\"liste.txt\"\r\n\
            Content-Disposition: attachment; filename=\"liste.txt\"\r\n\r\nMatpakke og regntøy\r\n--b--\r\n";
        let letter = Letter::open(vec![sheet("Tur.eml", "", mail.as_bytes())]).unwrap();
        assert!(letter.is_text());
        let text = letter.text();
        for part in ["Skolen, post@skolen.example", "Monday 4 January 2027, 09:00", "Subject: Tur", "på tur", "regntøy"]
        {
            assert!(text.contains(part), "{part} is missing in {text}");
        }
    }

    #[test]
    fn long_ones_are_cut_between_letters() {
        let letter = Letter::open(vec![sheet("a.txt", "text/plain", "æ".repeat(MOST_TEXT).as_bytes())]).unwrap();
        assert!(letter.is_cut && letter.text().len() <= MOST_TEXT);
    }

    #[test]
    fn says_what_it_cannot_read() {
        let open = |name: &str, mime: &str, bytes: &[u8]| Letter::open(vec![sheet(name, mime, bytes)]).err().unwrap();
        assert!(matches!(open("a.zip", "application/zip", b"PK"), LetterError::Unknown(_)));
        assert!(matches!(open("a.pdf", "application/pdf", b"%PDF-1.7 nothing"), LetterError::Damaged(_)));
        assert!(matches!(open("a.txt", "text/plain", b"  \n"), LetterError::Empty));
    }
}
