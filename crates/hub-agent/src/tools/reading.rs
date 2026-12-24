//! What is written in the family's documents, scans and photos.

use hub_files::{Passage, Viewer};
use hub_protocol::{File, FileKind, Space};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, cut};
use crate::{account::WorksFor, clock};

const MOST_PASSAGES: usize = 12;
/// Characters of a document at once.
const AT_ONCE: usize = 24_000;

/// Who looks at the files: the person, or a chat, which only gets to see what belongs to everybody at home.
pub(super) async fn viewer(work: &Work) -> Result<Viewer, Failure> {
    let files = &work.account.hub.files;
    Ok(match &work.account.works_for {
        WorksFor::Person { user, person } => files.viewer(*user, *person, false).await?,
        WorksFor::Chat(chat) if chat.has_guests() => return Err(Failure("Somebody here is not at home here".into())),
        WorksFor::Chat(_) | WorksFor::Home => files.viewer_of_the_home().await?,
    })
}

/// What the AI needs to know to talk about a file and to use it.
pub(super) fn about(file: &File, zone: &jiff::tz::TimeZone) -> String {
    let kind = match file.kind {
        FileKind::Photo => "photo",
        FileKind::Video => "video",
        FileKind::Folder => "folder",
        _ => "file",
    };
    let whose = if file.space == Space::Private { "private" } else { "home" };
    if let Some(within) = &file.within {
        let kind = if file.is_picture() { "picture" } else { kind };
        let place = if within.place.is_empty() { String::new() } else { format!(", {}", within.place) };
        return format!(
            "“{}” ({kind} in the {whose} document “{}” with the id {}{place}, id {})",
            file.title(),
            within.name,
            within.document,
            file.id
        );
    }
    let day = zone.to_datetime(file.taken_at).date();
    let taken = if file.location.is_empty() { String::new() } else { format!(", taken in {}", file.location) };
    format!("“{}” ({kind} in {whose}, from {day}{taken}, id {})", file.name, file.id)
}

/// Where in a document something is.
fn place(page: u32, pages: u32, name: Option<&str>, seen: bool) -> String {
    let mut place = match pages {
        ..2 => String::new(),
        _ => format!(", page {page} of {pages}"),
    };
    if let Some(name) = name {
        place += &format!(", “{name}”");
    }
    if seen {
        place += ", read from a picture";
    }
    place
}

#[derive(Deserialize, JsonSchema)]
pub struct FindTextInput {
    /// What you look for, in a few words of the person's language, such as: the dishwasher's warranty. They see it.
    what: String,
    /// Words that may be written there, not a question. Give every word that could stand there instead, in all languages
    /// the family's papers may be in: "dishwasher oppvaskmaskin Bosch warranty garanti".
    words: String,
}

pub struct FindText;

impl Job for FindText {
    type Input = FindTextInput;
    const NAME: &'static str = "find_text";
    const ABOUT: &'static str = "Finds what is written in all documents, scans and photos you may see: contracts, \
        manuals, receipts, letters, spreadsheets, also a photo of a label or a note. Places with the most of the words come \
        first, and words within longer words count. Use it for every question whose answer may be on paper, before \
        you say that you do not know, and try other words if the first ones find nothing. Short passages come back. \
        read_document has the rest.";

    fn title(input: &Self::Input) -> String {
        format!("Looking in the files for {}", super::first_words(&input.what, 60))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let viewer = viewer(work).await?;
        let found = work.account.hub.files.find_text(&viewer, &input.words, MOST_PASSAGES).await?;
        let zone = clock::zone(&work.account.books.time_zone().await?);
        let mut text = String::new();
        for Passage { file, page, pages, name, text: passage, seen, words } in &found.passages {
            text += &format!("## {}{}\n", about(file, &zone), place(*page, *pages, name.as_deref(), *seen));
            text += &format!("Has: {}\n{passage}\n\n", words.join(", "));
        }
        if found.passages.is_empty() {
            text += "None of these words is written in any file.\n";
        }
        if found.more > 0 {
            text += &format!("[{} more files have fewer of the words.]\n", found.more);
        }
        if found.unread > 0 {
            text += &format!("[{} new files have not been read yet and may have it.]\n", found.unread);
        }
        let private = found.passages.iter().any(|passage| passage.file.space == Space::Private);
        Ok(Output { text, private })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadDocumentInput {
    /// The id of a file or photo.
    id: Uuid,
    /// Begin at this page.
    #[serde(default)]
    page: Option<u32>,
}

pub struct ReadDocument;

impl Job for ReadDocument {
    type Input = ReadDocumentInput;
    const NAME: &'static str = "read_document";
    const ABOUT: &'static str = "Reads what is written in one file or photo of the home hub, page by page. It works \
        with PDFs, scans, photos, Word, spreadsheets, slides, saved emails and text.";

    fn title(_: &Self::Input) -> String {
        "Reading a document".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let viewer = viewer(work).await?;
        let read = work.account.hub.files.text_of(&viewer, input.id).await?;
        let zone = clock::zone(&work.account.books.time_zone().await?);
        let pages = read.pages.last().map_or(0, |page| page.page);
        let first = input.page.unwrap_or(1);
        let mut text = format!("# {}, {pages} pages\n", about(&read.file, &zone));
        for page in read.pages.iter().filter(|page| page.page >= first) {
            let part =
                format!("\n## Page {}{}\n{}\n", page.page, place(1, 1, page.name.as_deref(), page.seen), page.text);
            let room = AT_ONCE.saturating_sub(text.chars().count());
            if part.chars().count() <= room {
                text += &part;
                continue;
            }
            // A single long page is cut. Otherwise the next call begins with it.
            if page.page == first {
                text += &cut(&part, room);
                text += "\n[find_text finds what is further down.]";
            }
            if page.page < pages {
                text += &format!("\n[Go on with page {}.]", if page.page == first { first + 1 } else { page.page });
            }
            break;
        }
        if read.pages.iter().all(|page| page.text.is_empty()) {
            text += "\nNothing is written in it that could be read.";
        }
        if read.unseen {
            text += "\n[Some of it is a picture, which cannot be read at the moment.]";
        }
        if read.is_cut {
            text += "\n[It is too long. The end was not read.]";
        }
        Ok(Output { text, private: read.file.space == Space::Private })
    }
}
