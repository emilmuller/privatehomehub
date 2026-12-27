//! What another hub exported. Most of it is in files that people read, too, but a folder of its own has all of it the way
//! the hub knows it, see [`hub_client::protocol::data`]. So this reads only that, and the files.

use std::collections::{BTreeMap, HashMap, HashSet};

use hub_client::protocol::{
    Audience, Post,
    ai::Schedule,
    attachments::WithAttachments,
    data::{
        ASSISTANT, ATTACHED, DATA, DataCopy, FILES, FOR_ANOTHER_HUB, FilesCopy, MAIL, MESSAGES, MailCopy, MessagesCopy,
        POSTS, TASKS, WIKI, WIKI_FILES,
    },
    wiki::WikiPage,
};
use serde::{Deserialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{Bundle, Hints, Id, Photo, Reader, Taken, Things};

pub struct Hub;

/// The folders of an export that people read. All of it is in the other one as well.
const TO_READ: [&str; 7] = ["Calendars/", "Contacts/", "Wiki/", "Assistant/", "Mail/", "Posts/", "Data/"];

/// The tables with what some people shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Data {
    /// Who that was, such as `Everyone at home`.
    pub name: String,
    pub audience: Audience,
    /// How many things there are of each kind, such as `event`.
    pub kinds: BTreeMap<String, usize>,
    pub file: Id,
}

/// A file that is not among the photos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherFile {
    pub file: Id,
    pub name: String,
    /// The folders it is in.
    pub folder: Vec<String>,
    /// What the other hub knows it by.
    pub theirs: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: Vec<String>,
    pub keep_out_of_photos: bool,
}

/// Several things in one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Several {
    pub count: usize,
    pub file: Id,
}

impl Reader for Hub {
    fn read(&self, bundle: &Bundle, _: &Hints, taken: &mut Taken, things: &mut Things) {
        let tops: Vec<(String, String)> = bundle
            .entries
            .iter()
            .filter_map(|entry| {
                let (top, _) = entry.path.split_once(FOR_ANOTHER_HUB)?;
                (top.is_empty() || top.ends_with('/')).then(|| (entry.container.clone(), top.to_owned()))
            })
            .collect();
        for (n, top) in tops.iter().enumerate() {
            if !tops[..n].contains(top) {
                read(bundle, top, taken, things);
            }
        }
    }
}

/// Reads one export, which is in `top` of a zip file or of a folder that somebody chose.
fn read(bundle: &Bundle, (container, top): &(String, String), taken: &mut Taken, things: &mut Things) {
    let inside = |entry: &crate::Entry| match entry.container == *container {
        true => entry.path.strip_prefix(top.as_str()).map(str::to_owned),
        false => None,
    };
    let ids: HashMap<String, Id> =
        bundle.entries.iter().enumerate().filter_map(|(id, entry)| Some((inside(entry)?, id))).collect();
    let exact = |name: &str| ids.get(&format!("{FOR_ANOTHER_HUB}/{name}")).copied();

    if let Some(copy) = exact(FILES).and_then(|id| parsed::<FilesCopy>(bundle, id, things)) {
        let place = |path: &str| -> Vec<String> {
            let mut steps: Vec<String> = path.split('/').map(str::to_owned).collect();
            // What only they could see is private here as well. The rest is easy to find and to share again.
            if steps.first() == Some(&copy.own) {
                steps.remove(0);
            }
            steps
        };
        for folder in &copy.folders {
            let path = place(&folder.path);
            if !path.is_empty() {
                things.folders.push(Folder { path, keep_out_of_photos: folder.keep_out_of_photos });
            }
        }
        for file in copy.files {
            let Some(id) = ids.get(&file.path).copied() else { continue };
            taken.take(id);
            let mut folder = place(&file.path);
            let name = folder.pop().unwrap_or_default();
            match file.photo {
                Some(history) => {
                    things.photos.push(Photo { name, file: id, parts: vec![], history, theirs: Some(file.id) });
                }
                None => things.files.push(OtherFile { file: id, name, folder, theirs: file.id }),
            }
        }
    }
    let data = format!("{FOR_ANOTHER_HUB}/{DATA}/");
    let mut names: Vec<_> = ids.iter().filter(|(path, _)| path.starts_with(&data)).collect();
    names.sort();
    for (path, id) in names {
        let Some(copy) = parsed::<DataCopy>(bundle, *id, things) else { continue };
        let name = path[data.len()..].trim_end_matches(".json").to_owned();
        things.data.push(Data { name, audience: copy.audience, kinds: kinds(&copy), file: *id });
    }
    let chats = format!("{FOR_ANOTHER_HUB}/{ASSISTANT}/");
    let mut chats: Vec<_> = ids.iter().filter(|(path, _)| path.starts_with(&chats)).collect();
    chats.sort();
    things.assistant.extend(chats.into_iter().map(|(_, id)| *id));
    if let Some(id) = exact(WIKI)
        && let Some(pages) = parsed::<Vec<WikiPage>>(bundle, id, things)
    {
        things.wiki.push(Several { count: pages.len(), file: id });
    }
    let files = format!("{FOR_ANOTHER_HUB}/{WIKI_FILES}/");
    things.wiki_files.extend(ids.iter().filter_map(|(path, id)| {
        let page = path.strip_prefix(&files)?.strip_suffix(".json")?.parse().ok()?;
        Some((page, *id))
    }));
    if let Some(id) = exact(TASKS)
        && let Some(tasks) = parsed::<Vec<Schedule>>(bundle, id, things)
    {
        things.tasks.push(Several { count: tasks.len(), file: id });
    }
    if let Some(id) = exact(MAIL)
        && let Some(mail) = parsed::<MailCopy>(bundle, id, things)
    {
        let count = mail.labels.len() + mail.rules.len() + mail.templates.len();
        things.mail.push(Several { count, file: id });
    }
    let messages = exact(MESSAGES).and_then(|id| parsed::<Vec<MessagesCopy>>(bundle, id, things));
    let messages = messages.into_iter().flatten().filter_map(|chat| Some((*ids.get(&chat.path)?, chat)));
    things.messages.extend(messages);
    if let Some(id) = exact(POSTS)
        && let Some(posts) = parsed::<Vec<Post>>(bundle, id, things)
    {
        let count = posts.iter().filter(|post| comes_along(post)).count();
        if count > 0 {
            things.posts.push(Several { count, file: id });
        }
    }
    if let Some(id) = exact(ATTACHED)
        && let Some(all) = parsed::<Vec<WithAttachments>>(bundle, id, things)
    {
        let count = all.iter().map(|with| with.attachments.len()).sum();
        things.attachments.push(Several { count, file: id });
    }
    for (path, id) in &ids {
        if path.starts_with(FOR_ANOTHER_HUB) || TO_READ.iter().any(|folder| path.starts_with(folder)) {
            taken.take(*id);
        }
    }
}

/// What is in a file. It says so if it cannot be read.
fn parsed<T: DeserializeOwned>(bundle: &Bundle, id: Id, things: &mut Things) -> Option<T> {
    let entry = &bundle.entries[id];
    match bundle.whole_text(id).map(|text| serde_json::from_str(&text)) {
        Ok(Ok(it)) => Some(it),
        Ok(Err(error)) => {
            tracing::warn!("A part of an export cannot be read: {error}");
            things.trouble(entry, "It's damaged or from a newer version");
            None
        }
        Err(error) => {
            tracing::warn!("A part of an export cannot be read: {error}");
            things.trouble(entry, "It can't be read");
            None
        }
    }
}

/// How many there are of each kind. Whoever is at home in the hub that this is from, or only stands in for somebody else,
/// does not count.
fn kinds(copy: &DataCopy) -> BTreeMap<String, usize> {
    #[derive(Deserialize)]
    struct Entity {
        id: Uuid,
        kind: String,
    }
    #[derive(Deserialize)]
    #[serde(default)]
    struct Who {
        id: Uuid,
        at_home: bool,
        stands_in: bool,
    }
    impl Default for Who {
        fn default() -> Self {
            // Before there was a difference, everybody was at home.
            Self { id: Uuid::nil(), at_home: true, stands_in: false }
        }
    }
    let rows =
        |name: &'static str| copy.tables.iter().filter(move |table| table.name == name).flat_map(|table| &table.rows);
    let who = rows("people").chain(rows("organizations")).filter_map(|row| serde_json::from_str::<Who>(row.get()).ok());
    let others: HashSet<Uuid> = who.filter(|who| who.at_home || who.stands_in).map(|who| who.id).collect();
    let mut kinds = BTreeMap::new();
    for row in rows("entities") {
        if let Ok(Entity { id, kind }) = serde_json::from_str(row.get())
            && !others.contains(&id)
        {
            *kinds.entry(kind).or_default() += 1;
        }
    }
    kinds
}

/// Whether a post is somebody's own. A note that nobody sees on the wall any more stays behind, like something deleted.
pub fn comes_along(post: &Post) -> bool {
    post.is_mine && post.note.as_ref().is_none_or(|note| note.removed_at.is_none())
}
