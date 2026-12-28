//! Copies everything that belongs to somebody out of the hub, into a folder with files that other programs can open.
//!
//! - `files` are the photos, videos and files, in the same folders as in Explorer.
//! - `texts` are the calendars, the contacts, what was said with the assistant, and what it does by itself.
//! - `data` are the tables: lists, projects, details about people, and whatever the assistant made.
//! - `posts` are the posts, with what others said about them.
//! - `attachments` say which of all these belong together.
//! - `wiki` are the pages of the wiki, in a format that other programs and AI agents read. The skills and instructions of the
//!   assistant are with it, each skill as a folder with a `SKILL.md`.
//! - `mail` is what somebody has set up for their email: labels, rules and templates.
//! - `chats` are the messages. Only the app can read those, so all of this runs there and not on the hub.
//!
//! `hub-import` reads all of it again, so somebody can take everything to another hub. For most things, files that other
//! programs can open leave something out, so a folder has them once more the way the hub knows them, see
//! [`hub_client::protocol::data`]. **A new feature** is only finished when its things are in here: what is in a table of the
//! databases of the home comes along by itself, and everything else needs a part of its own.
//!
//! What is complete from an earlier try stays. So an export that was interrupted goes on where it was.

mod attachments;
mod chats;
mod data;
mod files;
mod mail;
mod names;
mod posts;
mod texts;
mod wiki;
mod words;

use std::{path::PathBuf, sync::Arc};

use hub_client::{
    Error, Session,
    messenger::ChatView,
    protocol::data::{ASSISTANT, FILES, FOR_ANOTHER_HUB, WIKI, WIKI_FILES},
};

use names::Names;
use uuid::Uuid;

/// What to copy, and where to.
#[derive(Debug, Clone)]
pub struct Wanted {
    /// It is made if it is not there.
    pub folder: PathBuf,
    /// Also what everyone at home shares, and not only what is private to this person.
    pub shared: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Calendars,
    Data,
    Wiki,
    Assistant,
    Posts,
    Messages,
    Files,
}

/// How far a part is: the files in bytes, everything else in pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub part: Part,
    pub done: u64,
    pub all: u64,
}

/// What came out of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// How many files there are now, of all kinds.
    pub files: usize,
    /// Those that could not be copied, by the name they have in the folder. Another try may help.
    pub left_out: Vec<String>,
}

struct Export<'a> {
    session: &'a Session,
    wanted: &'a Wanted,
    tell: &'a (dyn Fn(Progress) + Send + Sync),
    outcome: Outcome,
}

/// Copies everything. `chats` are the messages that this device knows.
pub async fn export(
    session: &Session,
    chats: &[Arc<ChatView>],
    wanted: &Wanted,
    tell: impl Fn(Progress) + Send + Sync,
) -> Result<Outcome, Error> {
    let mut export = Export { session, wanted, tell: &tell, outcome: Outcome::default() };
    let mut tops = Names::default();
    tokio::fs::create_dir_all(&wanted.folder).await.map_err(disk)?;
    export.calendars(&wanted.folder.join(tops.folder("Calendars"))).await?;
    export.contacts(&wanted.folder.join(tops.folder("Contacts"))).await?;
    let (wiki, assistant) = (tops.folder("Wiki"), tops.folder(ASSISTANT));
    let notes = export.memos(&wiki).await?;
    let pages = export.wiki(&wiki, &assistant, &notes).await?;
    let messages = tops.folder("Messages");
    let (data, posts) = (tops.folder("Data"), tops.folder("Posts"));
    let exact = wanted.folder.join(tops.folder(FOR_ANOTHER_HUB));
    export.messages(chats, &messages, &exact).await?;
    export.assistant(&wanted.folder.join(&assistant), &exact.join(ASSISTANT)).await?;
    export.tasks(&wanted.folder.join(assistant), &exact).await?;
    export.mail(&wanted.folder.join(tops.folder("Mail")), &exact).await?;
    for (page, files) in pages.iter().filter(|(_, files)| !files.is_empty()) {
        export.write(exact.join(WIKI_FILES).join(format!("{}.json", page.card.id)), json(files)?).await?;
    }
    if !pages.is_empty() {
        export.write(exact.join(WIKI), json(&pages.iter().map(|(page, _)| page).collect::<Vec<_>>())?).await?;
    }
    let layout = export.layout().await?;
    let files = export.files(&wanted.folder, &layout).await?;
    let mut known = export.about_files(files, &wanted.folder.join(&data)).await?;
    export.posts(&wanted.folder, &posts, &exact, &mut known).await?;
    export.write(exact.join(FILES), json(&known)?).await?;
    export.attachments(&wanted.folder.join(&data), &exact, &known).await?;
    export.data(&wanted.folder.join(&data), &exact, &layout).await?;
    Ok(export.outcome)
}

/// Copies what is private to `person`, who has chosen whoever is signed in for emergencies. That is everything except for
/// what they said to somebody: messages, chats with the assistant, and what it noted down from them.
pub async fn export_in_an_emergency(
    session: &Session,
    person: Uuid,
    folder: PathBuf,
    tell: impl Fn(Progress) + Send + Sync,
) -> Result<Outcome, Error> {
    let session = session.in_an_emergency(person);
    let wanted = Wanted { folder, shared: false };
    let mut export = Export { session: &session, wanted: &wanted, tell: &tell, outcome: Outcome::default() };
    let mut tops = Names::default();
    tokio::fs::create_dir_all(&wanted.folder).await.map_err(disk)?;
    export.calendars(&wanted.folder.join(tops.folder("Calendars"))).await?;
    export.contacts(&wanted.folder.join(tops.folder("Contacts"))).await?;
    export.wiki(&tops.folder("Wiki"), &tops.folder(ASSISTANT), &[]).await?;
    let layout = export.layout().await?;
    export.files(&wanted.folder, &layout).await?;
    Ok(export.outcome)
}

/// The way another hub reads it.
fn json(what: &impl serde::Serialize) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(what).map_err(|_| Error::Protocol)
}

impl Export<'_> {
    fn tell(&self, part: Part, done: usize, all: usize) {
        (self.tell)(Progress { part, done: done as u64, all: all as u64 });
    }

    /// A text of its own. The folders around it are made if they are not there.
    async fn write(&mut self, to: PathBuf, content: impl AsRef<[u8]>) -> Result<(), Error> {
        if let Some(folder) = to.parent() {
            tokio::fs::create_dir_all(folder).await.map_err(disk)?;
        }
        tokio::fs::write(to, content).await.map_err(disk)?;
        self.outcome.files += 1;
        Ok(())
    }

    /// Something went wrong with a single file. The others may still work, unless the disk or the hub is gone.
    fn leave_out(&mut self, name: String, error: Error) -> Result<(), Error> {
        if error.is_signed_out() || !matches!(error, Error::Refused(_) | Error::Protocol) {
            return Err(error);
        }
        tracing::warn!("A file was left out of the export: {error}");
        self.outcome.left_out.push(name);
        Ok(())
    }
}

fn disk(error: std::io::Error) -> Error {
    Error::Disk(error.into())
}
