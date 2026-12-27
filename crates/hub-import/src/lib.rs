//! Brings somebody's old life along: what other services hand out when people leave them, put where it belongs here.
//!
//! 1. [`look`] opens the files somebody chose and says what is in them. Nothing leaves the computer yet.
//! 2. [`Import`] brings it to the hub. It can be stopped at any time and goes on where it was, and doing all of it
//!    again only adds what is new.
//!
//! This runs on the person's own device and not on the hub, for two reasons: old chats have to be sealed before the hub
//! sees them, and an export of a whole life does not have to be stored twice.
//!
//! **Another service** is another [`Reader`] in [`READERS`]. It takes the files it knows from the [`Bundle`] and says
//! what they are, as [`Things`]. How things get to the hub, how they are recognised and what happens after an
//! interruption is the same for all of them.

mod bundle;
mod calendars;
mod guide;
mod hub;
mod journal;
mod photos;
mod run;
mod whatsapp;
mod words;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use hub_client::protocol::{Bytes, History, data::MessagesCopy};
use jiff::{Timestamp, civil::Date, civil::DateTime, tz::TimeZone};
use uuid::Uuid;

pub use bundle::{Bundle, Entry, Id, Unreadable};
pub use guide::{GUIDES, Guide};
pub use hub::{Data, Folder, OtherFile, Several};
pub use journal::{Unfinished, give_up, unfinished};
pub use run::{Choices, Count, Import, Outcome, Progress, State};

/// In this order. What one of them takes, the next ones do not see, so the most particular one comes first.
const READERS: [&dyn Reader; 4] = [&hub::Hub, &whatsapp::WhatsApp, &calendars::Calendars, &photos::Photos];

trait Reader: Sync {
    fn read(&self, bundle: &Bundle, hints: &Hints, taken: &mut Taken, things: &mut Things);
}

/// What helps to understand an export that does not say everything.
#[derive(Debug, Clone)]
pub struct Hints {
    /// What the person is called.
    pub names: Vec<String>,
    pub today: Date,
    /// Whether people where this device is write the month before the day.
    pub month_first: bool,
}

/// Files that a reader knows what to do with.
#[derive(Default)]
struct Taken(HashSet<Id>);

impl Taken {
    fn has(&self, id: Id) -> bool {
        self.0.contains(&id)
    }

    fn take(&mut self, id: Id) {
        self.0.insert(id);
    }
}

/// Everything that was found, before anything is done with it.
#[derive(Default)]
pub struct Things {
    pub photos: Vec<Photo>,
    pub calendars: Vec<CalendarFile>,
    pub chats: Vec<Chat>,
    /// From here on, only what another hub exported.
    pub data: Vec<Data>,
    pub files: Vec<OtherFile>,
    /// With those around them first.
    pub folders: Vec<Folder>,
    pub wiki: Vec<Several>,
    /// What another hub says about its files with messages. They are among the chats.
    messages: HashMap<Id, MessagesCopy>,
    /// What belongs to pages of the wiki, by the id of the page.
    pub wiki_files: HashMap<Uuid, Id>,
    /// Chats with the assistant, one in each file.
    pub assistant: Vec<Id>,
    /// Scheduled tasks of the assistant.
    pub tasks: Vec<Several>,
    /// Labels, rules and templates for email.
    pub mail: Vec<Several>,
    /// Those that the person wrote.
    pub posts: Vec<Several>,
    /// What was attached to something. They only say so, and what they are about is among the others.
    pub attachments: Vec<Several>,
    /// Photos that were in the trash there. They stay behind.
    pub in_trash: usize,
    pub unreadable: Vec<Unreadable>,
    /// The names of files that no reader knows what to do with.
    pub left_out: Vec<String>,
}

impl Things {
    fn trouble(&mut self, entry: &Entry, why: &str) {
        self.unreadable.push(Unreadable { name: entry.name().into(), why: why.into() });
    }

    pub fn is_empty(&self) -> bool {
        self.photos.is_empty()
            && self.calendars.is_empty()
            && self.chats.is_empty()
            && self.data.is_empty()
            && self.files.is_empty()
            && self.wiki.is_empty()
            && self.assistant.is_empty()
            && self.tasks.is_empty()
            && self.mail.is_empty()
            && self.posts.is_empty()
    }

    /// The names of all albums, each once.
    pub fn albums(&self) -> Vec<&str> {
        let mut names: Vec<&str> =
            self.photos.iter().flat_map(|photo| &photo.history.albums).map(String::as_str).collect();
        names.sort_unstable();
        names.dedup();
        names
    }
}

/// A photo or a video.
#[derive(Debug, Clone, PartialEq)]
pub struct Photo {
    pub name: String,
    pub file: Id,
    /// The original, if this is an edited version, and the clip of a live photo.
    pub parts: Vec<Id>,
    pub history: History,
    /// What another hub knows it by, if it comes from one.
    pub theirs: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarFile {
    pub name: String,
    pub events: usize,
    pub file: Id,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    pub service: String,
    pub title: String,
    pub is_group: bool,
    pub people: Vec<String>,
    /// Which of them is the person who exported it. If nobody can tell, somebody has to ask.
    pub me: Option<usize>,
    pub lines: Vec<Line>,
}

/// A message in an old chat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    /// As the clock of the phone showed it.
    pub at: DateTime,
    /// `None` for what the app itself said.
    pub from: Option<usize>,
    pub text: String,
    pub file: Option<Id>,
    /// Something was here that the export does not have.
    pub is_left_out: bool,
    /// Written by the app and not by a person.
    is_notice: bool,
}

impl Chat {
    /// Fingerprints that are the same in every export of this chat, from every phone. Phones know people by other names
    /// and some leave out the seconds, so neither is part of it.
    fn marks(&self) -> Vec<Bytes> {
        let mut seen = std::collections::HashMap::new();
        let marks = self.lines.iter().map(|line| {
            let minute = line.at.strftime("%Y-%m-%d %H:%M").to_string();
            let what = if line.file.is_some() || line.is_left_out { "\0file" } else { line.text.as_str() };
            // People do say `ok` twice in a minute.
            let number = seen.entry((minute.clone(), what.to_owned())).or_insert(0_u32);
            *number += 1;
            let mark = blake3::hash(format!("{minute}\0{number}\0{what}").as_bytes());
            Bytes(mark.as_bytes()[..16].to_vec())
        });
        marks.collect()
    }
}

/// Notes that programs write for each other. Nobody misses them.
fn is_note(entry: &Entry) -> bool {
    let ending = entry.ending();
    // Services put pages and tables about an export into it. Next to somebody's own files they are something of theirs.
    let is_about_export = entry.on_disk().is_none() && ["html", "csv"].contains(&ending.as_str());
    is_about_export || ["json", "xmp", "aae"].contains(&ending.as_str())
}

/// When the clock of a phone here showed this.
fn moment(at: DateTime, zone: &TimeZone) -> Timestamp {
    zone.to_timestamp(at).unwrap_or_default()
}

/// What is in the files that somebody chose.
pub struct Found {
    pub paths: Vec<PathBuf>,
    pub bundle: Bundle,
    pub things: Things,
    /// Numbers of zip files of the same export that are not among them.
    pub missing_parts: Vec<u32>,
}

/// Looks at the files somebody chose: zip files as they were downloaded, folders, or single files. Reads a lot, so not
/// for the thread that draws.
pub fn look(paths: Vec<PathBuf>, hints: &Hints) -> Found {
    let bundle = Bundle::open(&paths);
    let mut things = Things { unreadable: bundle.unreadable.clone(), ..Things::default() };
    let mut taken = Taken::default();
    for reader in READERS {
        reader.read(&bundle, hints, &mut taken, &mut things);
    }
    let left_out = bundle.entries.iter().enumerate().filter(|(id, entry)| !taken.has(*id) && !is_note(entry));
    things.left_out = left_out.map(|(_, entry)| entry.name().to_owned()).collect();
    // Whoever is in all of several groups is the one who exported them.
    find_me(&mut things.chats);
    let missing_parts = bundle.missing_parts();
    Found { paths, bundle, things, missing_parts }
}

/// The same phone calls its owner the same in every chat.
fn find_me(chats: &mut [Chat]) {
    let mut names: Vec<String> = chats.iter().filter_map(|chat| Some(chat.people[chat.me?].clone())).collect();
    names.sort_unstable();
    names.dedup();
    for chat in chats.iter_mut().filter(|chat| chat.me.is_none()) {
        chat.me = chat.people.iter().position(|who| names.contains(who));
    }
}
