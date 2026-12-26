//! Gets the words out of documents, scans and photos, so that they can be searched and quoted.
//!
//! What is text already is taken as it is. Only what is a picture is looked at, because that takes seconds a page on
//! the small computers that homes run on.

mod book;
mod drawing;
mod enclosed;
mod flow;
mod glance;
mod look;
mod mail;
mod office;
mod pdf;
mod web;

pub use enclosed::{Contents, Enclosed, VERSION as TAKEN_WITH, can_enclose, enclosed, place};
pub use glance::{Column, Count, Glance, Source, Table, glance};
pub use look::Look;

use hub_vision::{Words, text_of};
use image::DynamicImage;

/// Goes up when this reads something better, so that what was read before is read again.
pub const VERSION: i32 = 2;

/// A longer book is only searched by its beginning.
const MOST_TEXT: usize = 4_000_000;
/// As many pages of a scan are looked at.
const MOST_SCANNED: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("there are no words in this kind of file")]
    Unknown,
    #[error("the file is damaged or locked with a password")]
    Damaged,
    #[error(transparent)]
    Words(#[from] hub_vision::VisionError),
}

/// A page of a document, a slide, a sheet, or a chapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// What to call it if it is more than a number: the name of a sheet, or the first heading in the contents of a book.
    pub name: Option<String>,
    /// Headings begin with `#` like in Markdown, where the document says which lines are headings.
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
    Book,
    Web,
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
            "docx" | "docm" | "dotx" | "doc" | "dot" | "rtf" => Self::Word,
            "pptx" | "pptm" | "ppsx" | "ppt" | "pps" | "pot" => Self::Slides,
            "odt" | "odp" => Self::OpenDocument,
            "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => Self::Sheets,
            "epub" => Self::Book,
            "html" | "htm" | "xhtml" => Self::Web,
            "txt" | "md" | "csv" | "tsv" | "json" | "xml" | "yaml" | "yml" | "toml" | "ini" | "log" | "ics" | "vcf" => {
                Self::Text
            }
            _ if mime == "application/pdf" => Self::Pdf,
            _ if mime == "message/rfc822" => Self::Mail,
            _ if mime == "application/epub+zip" => Self::Book,
            _ if mime == "text/html" => Self::Web,
            _ if ["application/msword", "application/rtf", "text/rtf"].contains(&mime) => Self::Word,
            _ if mime == "application/vnd.ms-powerpoint" => Self::Slides,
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
    reader.add(name, mime, bytes)?;
    Ok(reader.reading)
}

struct Reader<'a> {
    words: Option<&'a Words>,
    reading: Reading,
    text: usize,
    scanned: usize,
}

impl Reader<'_> {
    fn add(&mut self, name: &str, mime: &str, bytes: &[u8]) -> Result<(), ReadError> {
        match Kind::of(name, mime).ok_or(ReadError::Unknown)? {
            Kind::Pdf => self.add_pdf(bytes)?,
            Kind::Mail => self.add_text(None, &mail::text(bytes).ok_or(ReadError::Damaged)?, false),
            Kind::Word => self.add_text(None, &office::word::text(bytes).ok_or(ReadError::Damaged)?, false),
            Kind::OpenDocument => {
                for page in office::open::texts(bytes).ok_or(ReadError::Damaged)? {
                    self.add_text(None, &page, false);
                }
            }
            Kind::Slides => {
                for slide in office::slides::texts(bytes).ok_or(ReadError::Damaged)? {
                    self.add_text(None, &slide, false);
                }
            }
            Kind::Sheets => {
                for (name, rows) in office::sheets::texts(bytes, MOST_TEXT).ok_or(ReadError::Damaged)? {
                    self.add_text(Some(name), &rows, false);
                }
            }
            Kind::Book => {
                for (_, chapter) in book::Book::open(bytes).ok_or(ReadError::Damaged)?.chapters() {
                    self.add_text(chapter.title().map(str::to_owned), &chapter.text(), false);
                }
            }
            Kind::Web => {
                let page = plain(bytes);
                let text = web::flow(&page).map(|flow| flow.text());
                self.add_text(None, &text.unwrap_or(page), false);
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
        // Tabs at the start keep a table in its columns.
        let text = text.trim_end().trim_start_matches(['\n', '\r', ' ']);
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
        let headings = document.headings();
        let mut pages = document.pages();
        while let Some(page) = pages.next_page() {
            if self.text >= MOST_TEXT {
                self.reading.is_cut = true;
                break;
            }
            let name = page.heading(&headings);
            match page.text() {
                Some(text) => self.add_text(name, &text, false),
                None if self.words.is_some() && self.scanned < MOST_SCANNED => match page.picture() {
                    Some(picture) => self.look(name, picture)?,
                    None => self.add_text(name, "", true),
                },
                None => {
                    self.reading.is_cut |= self.words.is_some();
                    self.reading.unseen |= self.words.is_none();
                    self.add_text(name, "", true);
                }
            }
        }
        Ok(())
    }
}

/// Text as computers save it: mostly UTF-8, sometimes UTF-16, and the old way of Windows in Western Europe.
pub(crate) fn plain(bytes: &[u8]) -> String {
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

    /// Name, pages, about and words of everything in a document.
    fn inside(name: &str, bytes: &[u8]) -> Vec<(String, Vec<u32>, String)> {
        let contents = enclosed(name, "", bytes, Ok::<_, ReadError>).unwrap();
        contents.all.into_iter().map(|one| (one.name, one.pages, one.about)).collect()
    }

    /// A photo of nothing in particular.
    fn photo() -> Vec<u8> {
        let picture =
            image::RgbImage::from_fn(200, 100, |x, y| image::Rgb([(x * 7 % 256) as u8, (y * 13 % 256) as u8, 90]));
        let mut jpeg = Vec::new();
        DynamicImage::from(picture).write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        jpeg
    }

    #[test]
    fn a_mail_and_its_attachments() {
        let mail = "From: Skolen <post@skolen.example>\r\nDate: Mon, 4 Jan 2027 09:00:00 +0100\r\nSubject: Tur\r\n\
            Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
            Vi drar på tur.\r\n--b\r\nContent-Type: text/plain; name=\"liste.txt\"\r\n\
            Content-Disposition: attachment; filename=\"liste.txt\"\r\n\r\nMatpakke og regntøy\r\n--b--\r\n";
        let pages = text("Tur.eml", mail.as_bytes());
        assert!(pages[0].text.contains("Skolen post@skolen.example") && pages[0].text.ends_with("Vi drar på tur."));
        assert_eq!(pages.len(), 1);
        assert_eq!(inside("Tur.eml", mail.as_bytes()), [("liste.txt".into(), vec![1], String::new())]);
    }

    #[test]
    fn rich_text_and_old_endings() {
        let rich = b"{\\rtf1\\ansi\\ansicpg1252 {\\b Leiekontrakt}\\par Husleien er 9\\~000 kr p\\'e5 forskudd.\\par}";
        assert_eq!(text("Kontrakt.rtf", rich)[0].text, "Leiekontrakt\nHusleien er 9\u{a0}000 kr på forskudd.");
        // Programs give old endings to newer things.
        assert_eq!(text("Kontrakt.doc", rich), text("Kontrakt.rtf", rich));
        let document = b"<w:d xmlns:w='w'><w:p><w:t>Hei</w:t></w:p></w:d>";
        let document = office::tests::archive(&[("word/document.xml", document)]);
        assert_eq!(text("Hei.doc", &document)[0].text, "Hei");
        let broken = [&[0xd0, 0xcf, 0x11, 0xe0][..], b"nothing"].concat();
        assert!(matches!(read("Hei.doc", "", &broken, None), Err(ReadError::Damaged)));
        assert!(matches!(read("Hei.ppt", "", &broken, None), Err(ReadError::Damaged)));
    }

    #[test]
    fn a_picture_in_a_document_keeps_its_caption() {
        let blip = "<a:inline><a:docPr descr='Et rødt hus'/><a:blip r:embed='p1'/></a:inline>";
        let paragraph = |inner: &str| format!("<w:p>{inner}</w:p>");
        let words = |text: &str| paragraph(&format!("<w:t>{text}</w:t>"));
        let document = format!(
            "<w:d xmlns:w='w' xmlns:a='a' xmlns:r='r'>{}{}{}{}</w:d>",
            words("Huset ble bygget i 1952."),
            paragraph(blip),
            words("Figur 1: Sett fra hagen"),
            paragraph(blip),
        );
        let places = b"<R><Relationship Id='p1' Target='media/image1.jpg'/></R>";
        let parts = [
            ("word/document.xml", document.as_bytes()),
            ("word/_rels/document.xml.rels", places),
            ("word/media/image1.jpg", &photo()),
        ];
        let document = office::tests::archive(&parts);
        let about = "Figur 1: Sett fra hagen Et rødt hus".to_owned();
        assert_eq!(inside("Takst.docx", &document), [("Picture 1.jpg".into(), vec![], about)]);
    }

    #[test]
    fn a_book_has_chapters() {
        let container = b"<c><rootfile full-path='O/book.opf'/></c>";
        let package = b"<package><manifest><item id='a' href='Text/one.xhtml'/><item id='b' href='Text/two.xhtml'/>\
            </manifest><spine><itemref idref='a'/><itemref idref='b'/></spine></package>";
        let one =
            b"<html><head><title>x</title></head><body><h1>The   sea</h1><p>It was&nbsp;<i>blue</i>.</p></body></html>";
        let two = b"<html><body><h2>Land</h2><figure><img src='../Images/a.jpg'/><figcaption>A field</figcaption>\
            </figure><img src='../Images/a.jpg'/></body></html>";
        let book = office::tests::archive(&[
            ("META-INF/container.xml", container),
            ("O/book.opf", package),
            ("O/Text/one.xhtml", one),
            ("O/Text/two.xhtml", two),
            ("O/Images/a.jpg", &photo()),
        ]);
        let pages = text("Sea.epub", &book);
        assert_eq!(
            (pages[0].name.as_deref(), pages[0].text.as_str()),
            (Some("The sea"), "# The sea\nIt was\u{a0}blue.")
        );
        assert_eq!(pages[1].text, "## Land\nA field");
        assert_eq!(inside("Sea.epub", &book), [("Picture 1.jpg".into(), vec![2], "A field".into())]);
    }

    #[test]
    fn says_where_something_is() {
        assert_eq!(place("Manual.pdf", "", &[3], Some("Pipes")), "Page 3");
        assert_eq!(place("Talk.pptx", "", &[2, 5], None), "Slides 2 and 5");
        assert_eq!(place("Talk.odp", "", &[1, 2, 3], None), "Slide 1 and 2 more");
        assert_eq!(place("Costs.xlsx", "", &[2], Some("Photos")), "Photos");
        assert_eq!(place("Takst.docx", "", &[], Some("Kjøkken")), "Kjøkken");
        assert_eq!(place("Sea.epub", "", &[2], None), "Chapter 2");
        assert_eq!(place("Takst.docx", "", &[], None), "");
    }

    #[test]
    fn a_web_page_that_was_saved_whole() {
        use base64::prelude::*;
        let picture = BASE64_STANDARD.encode(photo());
        let page = format!("<p>Pannekaker<br>3 egg</p><img alt='Stekt' src='data:image/jpeg;base64,{picture}'>");
        assert_eq!(text("a.html", page.as_bytes())[0].text, "Pannekaker\n3 egg");
        assert_eq!(inside("a.html", page.as_bytes()), [("Picture 1.jpg".into(), vec![], "Stekt".into())]);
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
