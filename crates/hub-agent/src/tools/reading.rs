//! What is in files, whether they are the family's or were sent by someone, and in anything else that can be found: as text
//! that the AI reads in parts, or as pictures.

use hub_files::{Closely, FilesError, Glance, TextPage, Viewer, passages};
use hub_index::{Audience as Kept, OUTSIDE, is_private};
use hub_protocol::{Audience, File, FileKind};
use hub_words::shortened;
use jiff::tz::TimeZone;
use uuid::Uuid;

use super::{
    Failure, Work, find, library,
    loose::{FileId, Found},
    open::{As, Asked, Opened},
};
use crate::{account::WorksFor, clock, documents, finds::CONVERSATIONS, groups::Names, secrecy::Secrecy};

/// Of a document that is longer than what fits, so many characters show what it is.
const BEGINNING: usize = 3_000;
/// Places in a document where words are written.
const MOST_PLACES: usize = 12;
/// Of more things than that, each picture is small.
const LARGE: usize = 2;
/// Pages at once, as pictures.
const MOST_PICTURES: u32 = 6;

/// Who looks at the files: the person, a group, or a chat, which gets to see what belongs to everybody at home and to the
/// group whose chat it is.
pub(super) async fn viewer(work: &Work) -> Result<Viewer, Failure> {
    match &work.account.works_for {
        WorksFor::Chat(chat) if chat.has_guests() => Err(Failure("Someone here is not at home here".into())),
        _ => Ok(documents::viewer(&work.account).await?),
    }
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

/// Which pages somebody wants to see.
fn wanted(asked: &Asked<'_>) -> Vec<u32> {
    if !asked.is_for_a_part() {
        return Vec::new();
    }
    let first = asked.page.unwrap_or(1).max(1);
    let count = asked.pages.unwrap_or(if asked.page.is_some() { 1 } else { MOST_PICTURES });
    (first..first.saturating_add(count.clamp(1, MOST_PICTURES))).collect()
}

fn closely<'a>(asked: &Asked<'_>, pages: &'a [u32]) -> Closely<'a> {
    match (asked.count > LARGE, pages) {
        (true, _) => Closely::No,
        (_, []) => Closely::Yes,
        (_, pages) => Closely::Pages(pages),
    }
}

/// Whether to look at it instead of reading it.
fn is_to_look_at(work: &Work, asked: &Asked<'_>, is_picture: bool) -> bool {
    let reads = asked.find.is_some() || asked.is_for_a_part();
    !work.is_tidying() && (asked.r#as == As::Pictures || is_picture && !reads)
}

fn cannot_be_shown() -> Failure {
    Failure("Nobody can say what this looks like. Open it without as".into())
}

/// A file of the hub, or what is in a folder.
pub(super) async fn file(work: &Work, id: Uuid, asked: &Asked<'_>, zone: &TimeZone) -> Result<Option<Opened>, Failure> {
    let files = &work.account.hub.files;
    let viewer = viewer(work).await?;
    let file = match files.file(&viewer, id).await {
        Err(FilesError::NotFound) => return Ok(None),
        file => file?,
    };
    if file.kind == FileKind::Folder {
        return library::folder(work, &viewer, &file, asked, zone).await.map(Some);
    }
    let is_seen = file.is_picture() || file.is_video();
    let about = about(&file, &work.account.groups.names().await?, zone);
    let title = match file.is_video() {
        true => "Viewing a video",
        false if is_seen => "Viewing a photo",
        false => "Reading a document",
    };
    let opened = |text: String| Opened::new(text, file.space).titled(title, file.title());
    let pages = wanted(asked);
    if is_to_look_at(work, asked, is_seen) {
        let seen = files.look_at(&viewer, id, closely(asked, &pages)).await?;
        if seen.pictures.is_empty() && !is_seen {
            return Err(cannot_be_shown());
        }
        let count = seen.pages.map(|count| format!(", {count} pages")).unwrap_or_default();
        let nothing = if seen.pictures.is_empty() { ": it can't be opened" } else { "" };
        let said = match file.is_video() && asked.count <= LARGE {
            true => said(files.text_of(&viewer, id).await.map(|read| read.pages), asked),
            false => String::new(),
        };
        return Ok(Some(opened(format!("{about}{count}{nothing}{said}")).with_pictures(seen.pictures)));
    }
    let read = files.text_of(&viewer, id).await?;
    let is_heard = hub_files::is_sound(&file.mime);
    let glance = match !is_seen && !is_heard && is_better_at_a_glance(&read.pages, asked) {
        true => Some(files.glance(&viewer, id).await?),
        false => None,
    };
    let is_picture = !is_heard && (read.unseen || characters(&read.pages) == 0);
    let can_read = hub_files::can_read(&file.name, &file.mime, file.size);
    let read = Read { pages: &read.pages, bytes: file.size, can_read, is_cut: read.is_cut, unseen: read.unseen };
    let mut opened = opened(read.show(&about, glance, asked) + if is_heard { HEARD } else { "" });
    // Nobody would get anything out of a scan otherwise.
    if is_picture && asked.find.is_none() && !work.is_tidying() {
        opened.pictures = files.look_at(&viewer, id, closely(asked, &pages)).await?.pictures;
    }
    Ok(Some(opened))
}

/// Whether what something is about helps more than its beginning: nothing is written in it, or more than what fits.
fn is_better_at_a_glance(pages: &[TextPage], asked: &Asked<'_>) -> bool {
    let is_for_all = asked.find.is_none() && !asked.is_for_a_part();
    is_for_all && !(1..=asked.room()).contains(&characters(pages))
}

/// Stands below what was transcribed.
const HEARD: &str =
    "\n[This was transcribed automatically, so some words can be wrong. A number before a paragraph is its time.]";

/// What people say in a video, for below its pictures.
fn said(heard: Result<Vec<TextPage>, FilesError>, asked: &Asked<'_>) -> String {
    match heard {
        Ok(pages) if characters(&pages) == 0 => "\n[Nobody speaks in it.]".into(),
        Ok(pages) => format!("\n\nWhat people say in it:\n{}{HEARD}", shown(&pages, asked, BEGINNING)),
        Err(FilesError::BadRequest(why)) => format!("\n[What people say in it isn't known: {why}.]"),
        Err(error) => {
            tracing::warn!("A video could not be transcribed: {error}");
            "\n[What people say in it could not be transcribed.]".into()
        }
    }
}

/// How to get at what the hub itself does not read, and at everything in it together.
const WITH_A_SCRIPT: &str =
    "copy it to your folder with bring_files and work it out with run_python, both in the group python]";

/// What the hub has read of a file.
struct Read<'a> {
    pages: &'a [TextPage],
    /// How large the file is.
    bytes: u64,
    /// Whether the hub has a reader for it. Otherwise the text is only what it is about.
    can_read: bool,
    is_cut: bool,
    /// Some of it is a picture that nothing can look at right now.
    unseen: bool,
}

impl Read<'_> {
    /// What was asked for, what the file is, and what is missing.
    fn show(&self, about: &str, glance: Option<Glance>, asked: &Asked<'_>) -> String {
        let pages = self.pages;
        let size = match self.can_read && !self.is_cut {
            true => size(pages),
            false => hub_words::size(self.bytes.cast_signed()),
        };
        // The columns of a long table and some of its rows say more than its first pages.
        let table = glance.as_ref().filter(|glance| characters(pages) > 0 && !glance.tables.is_empty());
        let text = match (table, &glance) {
            (Some(table), _) => {
                let table = table.show(asked.room());
                format!("\n{table}\n[These are only some of the rows. Use find, or page and line, to read others.]\n")
            }
            (None, Some(glance)) if characters(pages) == 0 => {
                format!("{}\n{}", shown(pages, asked, BEGINNING), glance.show(asked.room()))
            }
            _ => shown(pages, asked, BEGINNING),
        };
        format!("# {about}, {size}\n{text}{}", self.missing(table.is_some()))
    }

    /// What was not read, and what to do about it.
    fn missing(&self, is_table: bool) -> String {
        if !self.can_read {
            return format!("\n[The hub does not read all of this file. For the rest, {WITH_A_SCRIPT}");
        }
        let mut text = String::new();
        if self.unseen {
            text += "\n[Some of it is a picture, which cannot be read as text at the moment. Open it as pictures to see it.]";
        }
        if self.is_cut {
            let read = self.pages.iter().rfind(|page| !page.text.trim().is_empty()).map_or(1, |page| page.page);
            let end =
                if is_one(self.pages) { "The end was not read".into() } else { format!("Only read up to page {read}") };
            text += &format!("\n[It is too long. {end}. For the rest, {WITH_A_SCRIPT}");
        } else if is_table {
            text += &format!("\n[To count, add up or compare all rows, {WITH_A_SCRIPT}");
        }
        text
    }
}

/// What somebody sent in a chat, or with an email.
pub(super) async fn came_along(work: &Work, id: FileId, found: &Found, asked: &Asked<'_>) -> Result<Opened, Failure> {
    let files = &work.account.hub.files;
    let about = found.about(id);
    let title = if found.is_seen() { "Viewing a photo or video" } else { "Reading a file" };
    let opened = |text: String| Opened::new(text, found.secrecy.clone()).titled(title, &*found.name);
    let pages = wanted(asked);
    if is_to_look_at(work, asked, found.is_seen()) {
        // For a small one, and of what is too large, the picture that was sent along has to do.
        let is_small = asked.count > LARGE || found.is_too_large();
        let preview = if is_small { found.preview(work).await? } else { None };
        let loose = match preview {
            Some(preview) => preview,
            None => found.open(work).await?,
        };
        let (pictures, count) = files.look_at_loose(&loose, closely(asked, &pages)).await;
        if pictures.is_empty() {
            return Err(cannot_be_shown());
        }
        let count = count.map(|count| format!(", {count} pages")).unwrap_or_default();
        let said = match hub_files::is_sound(&loose.mime) {
            true => said(files.text_of_loose(&loose).await.map(|read| read.pages), asked),
            false => String::new(),
        };
        return Ok(opened(format!("{about}{count}{said}")).with_pictures(pictures));
    }
    let loose = found.open(work).await?;
    let read = files.text_of_loose(&loose).await?;
    let is_heard = hub_files::is_sound(&loose.mime);
    let glance = match !found.is_seen() && !is_heard && is_better_at_a_glance(&read.pages, asked) {
        true => Some(files.glance_at_loose(&loose).await?),
        false => None,
    };
    let is_picture = !is_heard && (read.unseen || characters(&read.pages) == 0);
    let can_read = hub_files::can_read(&loose.name, &loose.mime, found.size);
    let read = Read { pages: &read.pages, bytes: found.size, can_read, is_cut: read.is_cut, unseen: read.unseen };
    let mut opened = opened(read.show(&about, glance, asked) + if is_heard { HEARD } else { "" });
    if is_picture && asked.find.is_none() {
        opened.pictures = files.look_at_loose(&loose, closely(asked, &pages)).await.0;
    }
    Ok(opened)
}

/// Anything that is no file, as the search knows it.
pub(super) async fn thing(
    work: &Work,
    id: Uuid,
    asked: &Asked<'_>,
    zone: &TimeZone,
) -> Result<Option<Opened>, Failure> {
    let index = &work.account.hub.index;
    let reader = find::reader(work).await?;
    let mut found = match index.named(&reader, id).await {
        // Whoever may read it gets it from there, which also says what was removed since.
        Some(key) if key.source == CONVERSATIONS => Vec::new(),
        Some(key) => index.things(&reader, &[key]).await?,
        None => Vec::new(),
    };
    // A person or a car can have details that only some know. What everyone at home knows comes first.
    found.sort_by_key(|(shelf, _)| *shelf != Kept::Home);
    let Some((_, thing)) = found.first() else { return Ok(None) };
    let title = shortened(&thing.title, 120);
    let mut about = vec![thing.kind.to_string()];
    about.extend(Some(thing.within.clone()).filter(|within| !within.is_empty()));
    about.extend(thing.at.map(|at| clock::written(at, zone)));
    if found.iter().any(|(_, thing)| thing.labels.iter().any(|label| label == OUTSIDE)) {
        about.push("by someone from outside".into());
    }
    let groups = work.account.groups.names().await?;
    let mut secrecy = Secrecy::Open;
    let mut pages: Vec<TextPage> = Vec::new();
    for (shelf, thing) in &found {
        let seen_by = match shelf {
            Kept::Own(id) if is_private(thing) => Some(match work.account.groups.get(*id) {
                Some(group) => Audience::Circle(group.id),
                None => Audience::Private,
            }),
            Kept::Own(_) | Kept::Home => None,
        };
        let mut parts = thing.parts.iter().filter(|part| !part.text.trim().is_empty()).peekable();
        if parts.peek().is_none() {
            continue;
        }
        if let Some(audience) = seen_by {
            secrecy = secrecy.and(audience.into());
        }
        if found.len() > 1 {
            let who = groups.who(seen_by.unwrap_or(Audience::Home));
            onto(&mut pages, 1, &format!("[Visible to {who}]\n"));
        }
        for part in parts {
            let line = match &part.name {
                Some(name) => format!("{name}: {}\n", part.text.trim()),
                None => format!("{}\n", part.text.trim()),
            };
            onto(&mut pages, part.page.unwrap_or(1), &line);
        }
    }
    pages.sort_by_key(|page| page.page);
    let text = format!(
        "# “{title}” ({}, id {id}), {}\n{}\n[search with this id in with finds what belongs to it.]",
        about.join(", "),
        size(&pages),
        shown(&pages, asked, BEGINNING)
    );
    Ok(Some(Opened::new(text, secrecy).titled("Opening an item", title)))
}

fn onto(pages: &mut Vec<TextPage>, page: u32, line: &str) {
    match pages.iter_mut().find(|there| there.page == page) {
        Some(there) => there.text += line,
        None => pages.push(TextPage { page, name: None, text: line.to_owned(), seen: false }),
    }
}

/// Whether one of these words is written in it.
pub(super) fn says(text: &str, words: &str) -> bool {
    passages::find(&one_page(text.to_owned()), words, 1).1 > 0
}

/// Something without pages.
pub(super) fn one_page(text: String) -> [TextPage; 1] {
    [TextPage { page: 1, name: None, text, seen: false }]
}

fn characters(pages: &[TextPage]) -> usize {
    pages.iter().map(|page| page.text.trim().chars().count()).sum()
}

fn size(pages: &[TextPage]) -> String {
    let characters = format!("{} characters", characters(pages));
    match pages.last().map_or(0, |page| page.page) {
        0 | 1 => characters,
        count => format!("{count} pages, {characters}"),
    }
}

/// The part that was asked for. Without any, all of it, or as many characters of the beginning and what is where.
pub(super) fn shown(pages: &[TextPage], asked: &Asked<'_>, beginning: usize) -> String {
    let (count, characters) = (pages.last().map_or(0, |page| page.page), characters(pages));
    if characters == 0 {
        "\nIt contains no readable text.\n".into()
    } else if let Some(words) = asked.find {
        places(pages, words)
    } else if asked.is_for_a_part() {
        let first = asked.page.unwrap_or(1);
        let last = first.saturating_add(asked.pages.unwrap_or(1).max(1) - 1);
        part(pages, (first, asked.line.unwrap_or(1)), last, asked.room())
    } else if characters <= asked.room() {
        part(pages, (1, 1), count, usize::MAX)
    } else {
        let beginning = beginning.min(asked.room());
        part(pages, (1, 1), count, beginning) + &outline(pages, asked.room() - beginning)
    }
}

/// Whether everything is on one page, so that nobody has to hear of pages.
fn is_one(pages: &[TextPage]) -> bool {
    matches!(pages, [page] if page.page == 1 && page.name.is_none() && !page.seen)
}

/// Where a place in it is.
fn place(pages: &[TextPage], page: u32, line: usize) -> String {
    match line {
        _ if is_one(pages) => format!("line {line}"),
        1 => format!("page {page}"),
        line => format!("page {page}, line {line}"),
    }
}

/// What stands above some of it.
fn heading(pages: &[TextPage], page: u32, line: usize) -> String {
    match (is_one(pages), line) {
        (true, 1) => "\n".into(),
        (true, line) => format!("\n## From line {line}\n"),
        (false, 1) => format!("\n## Page {page}{}\n", note(pages, page)),
        (false, line) => format!("\n## Page {page}{}, from line {line}\n", note(pages, page)),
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
        text += &heading(pages, piece.page, piece.line);
        text += &piece.text;
    }
    if pieces.is_empty() {
        text += &format!("\n{}\n", nothing(pages, from));
    }
    if let Some((page, line)) = next {
        text += &format!("\n[It goes on with {}.]\n", place(pages, page, line));
    }
    text
}

/// Why there is nothing in a part, so that nobody takes the whole for empty.
fn nothing(pages: &[TextPage], (page, line): (u32, usize)) -> String {
    let last = pages.last().map_or(1, |page| page.page);
    let lines = pages.iter().find(|there| there.page == page).map_or(0, |there| passages::length(&there.text));
    match (page > last, last) {
        (true, 1) => format!("There is no page {page}, because all of it is one page. Open it without a page."),
        (true, _) => format!("There is no page {page}. The last one is page {last}."),
        (false, _) if line > lines.max(1) => {
            format!("There is no {}. The last one is line {lines}.", place(pages, page, line))
        }
        _ => "Nothing is written there.".into(),
    }
}

fn outline(pages: &[TextPage], room: usize) -> String {
    let sections = passages::outline(pages, room);
    if sections.iter().all(|section| section.title.is_empty()) {
        return "\nIt has no headings. Use find to get to the right part.\n".into();
    }
    let mut text = "\n# What is where\n".to_owned();
    for section in sections {
        let title = if section.title.is_empty() { "without a heading" } else { &section.title };
        let place = place(pages, section.page, section.line);
        text +=
            &format!("{}- {title} ({place}, {} lines)\n", "  ".repeat(section.level.saturating_sub(1)), section.lines);
    }
    text
}

fn places(pages: &[TextPage], words: &str) -> String {
    let (found, count) = passages::find(pages, words, MOST_PLACES);
    if found.is_empty() {
        return "\nNone of these words is written in it.\n".into();
    }
    let mut text = String::new();
    for place in &found {
        text += &format!("{}{}\n", heading(pages, place.page, place.line), place.text);
    }
    if count > found.len() {
        let more = count - found.len();
        text +=
            &format!("\n[There are {more} more places. Add words that only the right ones have, or open a page.]\n");
    }
    text
}
