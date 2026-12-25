//! What is written in the family's documents, scans and photos, and in anything else that can be found.

use hub_files::{FilesError, TextPage, Viewer, passages};
use hub_index::{Audience as Kept, OUTSIDE, is_private};
use hub_protocol::{Audience, File, FileKind};
use jiff::tz::TimeZone;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, find, first_words, past::ReadConversation};
use crate::{account::WorksFor, clock, finds::CONVERSATIONS, groups::Names, recorder, secrecy::Secrecy};

/// Characters of a document at once.
const AT_ONCE: usize = 24_000;
/// Of one that is longer, so many show what it is.
const BEGINNING: usize = 3_000;
/// Places in a document where words are written.
const MOST_PLACES: usize = 12;

/// Who looks at the files: the person, a group, or a chat, which only gets to see what belongs to everybody at home.
pub(super) async fn viewer(work: &Work) -> Result<Viewer, Failure> {
    let files = &work.account.hub.files;
    Ok(match &work.account.works_for {
        WorksFor::Person { user, person } => files.viewer(*user, *person, false).await?,
        WorksFor::Chat(chat) if chat.has_guests() => return Err(Failure("Someone here is not at home here".into())),
        WorksFor::Chat(_) | WorksFor::Home => files.viewer_of_the_home().await?,
        WorksFor::Group(group) => files.viewer_of_a_circle(group.id()).await?,
    })
}

/// What the AI needs to know to talk about a file and to use it.
pub(super) fn about(file: &File, names: &Names, zone: &TimeZone) -> String {
    let kind = match file.kind {
        FileKind::Photo => "photo",
        FileKind::Video => "video",
        FileKind::Folder => "folder",
        _ => "file",
    };
    let whose = match &file.home {
        Some(home) => format!("what the home “{}” shares", home.name),
        None => names.of(file.space),
    };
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

#[derive(Deserialize, JsonSchema)]
pub struct ReadDocumentInput {
    /// The id of a file, a photo or anything else that search shows.
    id: Uuid,
    /// Read this page. The sheets of a spreadsheet and the slides of a presentation count as pages.
    #[serde(default)]
    page: Option<u32>,
    /// Begin at this line of the page.
    #[serde(default)]
    line: Option<usize>,
    /// How many pages, 1 if left out.
    #[serde(default)]
    pages: Option<u32>,
    /// Do not read, but show every place where one of these words is written, also within longer words. Give all words that
    /// could stand there, in the language of the document.
    #[serde(default)]
    find: Option<String>,
}

pub struct ReadDocument;

impl Job for ReadDocument {
    type Input = ReadDocumentInput;
    const NAME: &'static str = "read_document";
    const ABOUT: &'static str = "Reads what is written in one file or photo of the home hub: PDFs, scans, photos, Word, \
        spreadsheets, slides, saved emails and text. With only the id, a short one comes whole, and a long one with its \
        beginning and an outline of what is where. Then read the pages you need, or use find. It also shows everything \
        else that search finds, such as an event, a list or a memo.";

    fn title(input: &Self::Input) -> String {
        match &input.find {
            Some(words) => format!("Searching a document for “{}”", first_words(words, 60)),
            None => "Reading a document".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let has_guests = work.account.chat().is_some_and(|chat| chat.has_guests());
        // Guests see no files of the home, but what belongs to their chat.
        let read = match has_guests {
            true => None,
            false => match work.account.hub.files.text_of(&viewer(work).await?, input.id).await {
                Err(FilesError::NotFound) => None,
                read => Some(read?),
            },
        };
        let zone = clock::zone(&work.account.time_zone().await?);
        let Some(read) = read else { return thing(work, &input, &zone).await };
        recorder::about([&*read.file.name]);
        let pages = &read.pages;
        let names = work.account.groups.names().await?;
        let mut text = format!("# {}, {}\n", about(&read.file, &names, &zone), size(pages));
        text += &shown(pages, &input);
        if read.unseen {
            text += "\n[Some of it is a picture, which cannot be read at the moment.]";
        }
        if read.is_cut {
            text += "\n[It is too long. The end was not read.]";
        }
        Ok(Output::new(text, read.file.space))
    }
}

/// Anything that is no file, as the search knows it.
async fn thing(work: &Work, input: &ReadDocumentInput, zone: &TimeZone) -> Result<Output, Failure> {
    let index = &work.account.hub.index;
    let reader = find::reader(work).await?;
    let found = match index.named(&reader, input.id).await {
        // That one also says what was removed since.
        Some(key) if key.source == CONVERSATIONS => {
            return Err(Failure(format!("This is a conversation. {} shows it", ReadConversation::NAME)));
        }
        Some(key) => index.things(&reader, &[key]).await?.pop(),
        None => None,
    };
    let Some((audience, thing)) = found else {
        return Err(Failure("There is nothing with this id. Take one that search shows".into()));
    };
    let mut about = vec![thing.kind.to_string()];
    about.extend(Some(thing.within.clone()).filter(|within| !within.is_empty()));
    about.extend(thing.at.map(|at| clock::written(at, zone)));
    if thing.labels.iter().any(|label| label == OUTSIDE) {
        about.push("by someone from outside".into());
    }
    let mut pages: Vec<TextPage> = Vec::new();
    for part in &thing.parts {
        let line = match &part.name {
            Some(name) => format!("{name}: {}\n", part.text.trim()),
            None => format!("{}\n", part.text.trim()),
        };
        let page = part.page.unwrap_or(1);
        match pages.iter_mut().find(|there| there.page == page) {
            Some(there) => there.text += &line,
            None => pages.push(TextPage { page, name: None, text: line, seen: false }),
        }
    }
    pages.sort_by_key(|page| page.page);
    let text = format!(
        "# “{}” ({}, id {}), {}\n{}\n[search with this id in with finds what belongs to it.]",
        first_words(&thing.title, 120),
        about.join(", "),
        input.id,
        size(&pages),
        shown(&pages, input)
    );
    let secrecy = match audience {
        Kept::Own(id) if is_private(&thing) => match work.account.groups.get(id) {
            Some(group) => Audience::Circle(group.id).into(),
            None => Secrecy::Own,
        },
        Kept::Own(_) | Kept::Home => Secrecy::Open,
    };
    Ok(Output::new(text, secrecy))
}

fn characters(pages: &[TextPage]) -> usize {
    pages.iter().map(|page| page.text.trim().chars().count()).sum()
}

fn size(pages: &[TextPage]) -> String {
    format!("{} pages, {} characters", pages.last().map_or(0, |page| page.page), characters(pages))
}

/// The part that was asked for. Without any, all of it, or as much as says what is where.
fn shown(pages: &[TextPage], input: &ReadDocumentInput) -> String {
    let (count, characters) = (pages.last().map_or(0, |page| page.page), characters(pages));
    let asks_for_a_part = input.page.is_some() || input.line.is_some() || input.pages.is_some();
    if characters == 0 {
        "\nIt contains no readable text.\n".into()
    } else if let Some(words) = &input.find {
        places(pages, words)
    } else if asks_for_a_part {
        let first = input.page.unwrap_or(1);
        let last = first.saturating_add(input.pages.unwrap_or(1).max(1) - 1);
        part(pages, (first, input.line.unwrap_or(1)), last, AT_ONCE)
    } else if characters <= AT_ONCE {
        part(pages, (1, 1), count, usize::MAX)
    } else {
        part(pages, (1, 1), count, BEGINNING) + &outline(pages)
    }
}

/// What a page is called, and that it was read from a picture and may have mistakes.
fn note(pages: &[TextPage], nr: u32) -> String {
    let Some(page) = pages.iter().find(|page| page.page == nr) else { return String::new() };
    let name = page.name.as_ref().map(|name| format!(", “{name}”")).unwrap_or_default();
    format!("{name}{}", if page.seen { ", read from a picture" } else { "" })
}

fn part(pages: &[TextPage], from: (u32, usize), last: u32, room: usize) -> String {
    let (pieces, next) = passages::excerpt(pages, from, last, room);
    let mut text = String::new();
    for piece in &pieces {
        let from = if piece.line > 1 { format!(", from line {}", piece.line) } else { String::new() };
        text += &format!("\n## Page {}{}{from}\n{}", piece.page, note(pages, piece.page), piece.text);
    }
    if pieces.is_empty() {
        text += "\nNothing is written there.\n";
    }
    match next {
        Some((page, 1)) => text += &format!("\n[It goes on with page {page}.]\n"),
        Some((page, line)) => text += &format!("\n[It goes on with page {page}, line {line}.]\n"),
        None => {}
    }
    text
}

fn outline(pages: &[TextPage]) -> String {
    let sections = passages::outline(pages);
    if sections.iter().all(|section| section.title.is_empty()) {
        return "\nIt has no headings. Use find to get to the right page.\n".into();
    }
    let mut text = "\n# What is where\n".to_owned();
    for section in sections {
        let title = if section.title.is_empty() { "without a heading" } else { &section.title };
        let place = match section.line {
            1 => format!("page {}", section.page),
            line => format!("page {}, line {line}", section.page),
        };
        text +=
            &format!("{}- {title} ({place}, {} lines)\n", "  ".repeat(section.level.saturating_sub(1)), section.lines);
    }
    text
}

fn places(pages: &[TextPage], words: &str) -> String {
    let found = passages::find(pages, words, MOST_PLACES + 1);
    if found.is_empty() {
        return "\nNone of these words is written in it.\n".into();
    }
    let mut text = String::new();
    for place in found.iter().take(MOST_PLACES) {
        text +=
            &format!("\n## Page {}{}, from line {}\n{}\n", place.page, note(pages, place.page), place.line, place.text);
    }
    if found.len() > MOST_PLACES {
        text += "\n[There are more places with fewer of the words.]\n";
    }
    text
}
