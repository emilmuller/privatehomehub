//! Chats that somebody brought along from another app. They can be read and never go on.
//!
//! Only the person who brought one can open it: this device seals it with a key that follows from their account key, so
//! the hub keeps pages it cannot read, and every other device of the person can. A chat of many years is only opened
//! page by page.

use std::collections::{HashMap, HashSet};

use hub_crypto::locker::Locker;
use hub_messenger::Attachment;
use hub_protocol::{Bytes, ProblemCode, chats::*};
use jiff::Timestamp;
use reqwest::Method;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{Error, Session};

/// How many messages a page has. One twice as long is divided.
const PAGE: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldChat {
    #[serde(skip)]
    pub id: Uuid,
    #[serde(skip)]
    version: i64,
    /// Where it comes from, such as `WhatsApp`.
    pub service: String,
    pub title: String,
    pub is_group: bool,
    pub people: Vec<OldAuthor>,
    /// The oldest first.
    pub pages: Vec<OldPage>,
}

/// Somebody who wrote in an old chat, as the other app called them. That is only a name, and proves nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldAuthor {
    pub name: String,
    /// Whoever brought the chat along.
    #[serde(default)]
    pub is_me: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldPage {
    pub id: Uuid,
    pub count: usize,
    pub first: Timestamp,
    pub last: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldMessage {
    /// Made from what it says and when, to recognise it in another export.
    pub mark: Bytes,
    pub at: Timestamp,
    /// Which of [`OldChat::people`] wrote it. `None` for what the app itself said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<usize>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Attachment>,
    /// There was a picture or something else that the export does not have.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_left_out: bool,
}

impl OldChat {
    pub fn count(&self) -> usize {
        self.pages.iter().map(|page| page.count).sum()
    }

    pub fn last(&self) -> Option<Timestamp> {
        self.pages.last().map(|page| page.last)
    }
}

fn locker(session: &Session) -> Locker {
    Locker::new(&session.account_key().derive("old chats"))
}

fn seal(locker: &Locker, place: &[Uuid], what: &impl Serialize) -> Bytes {
    locker.seal(&at(place), &serde_json::to_vec(what).expect("plain data")).into()
}

fn open<T: DeserializeOwned>(locker: &Locker, place: &[Uuid], sealed: &Bytes) -> Result<T, Error> {
    let data = locker.open(&at(place), sealed.as_ref()).map_err(|_| Error::Protocol)?;
    serde_json::from_slice(&data).map_err(|_| Error::Protocol)
}

/// A page only opens as the page of its chat that it is.
fn at(place: &[Uuid]) -> Vec<u8> {
    place.iter().flat_map(|id| id.as_bytes()).copied().collect()
}

impl Session {
    /// Old chats of this person, the one with the newest message first. Follow the topic [`OLD_CHATS`].
    pub async fn old_chats(&self) -> Result<Vec<OldChat>, Error> {
        let covers: Vec<OldChatCover> = self.get("/old-chats").await?;
        let locker = locker(self);
        let mut chats: Vec<OldChat> = covers
            .into_iter()
            .filter_map(|cover| match open::<OldChat>(&locker, &[cover.id], &cover.data) {
                Ok(chat) => Some(OldChat { id: cover.id, version: cover.version, ..chat }),
                // After recovering an account with a link, the key is another one.
                Err(_) => {
                    tracing::warn!("The old chat {} does not open", cover.id);
                    None
                }
            })
            .collect();
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.last()));
        Ok(chats)
    }

    pub async fn old_page(&self, chat: Uuid, page: Uuid) -> Result<Vec<OldMessage>, Error> {
        let sealed: Bytes = self.get(&format!("/old-chats/{chat}/pages/{page}")).await?;
        open(&locker(self), &[chat, page], &sealed)
    }

    /// Deletes an old chat with everything in it.
    pub async fn delete_old_chat(&self, chat: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/old-chats/{chat}"), |request| request).await.map(drop)
    }

    /// Makes room for a chat, so that files can be sent for it.
    pub async fn begin_old_chat(&self, writing: &OldChatWriter) -> Result<(), Error> {
        self.send(Method::POST, &format!("/old-chats/{}", writing.chat.id), |request| request).await.map(drop)
    }

    /// Opens a whole chat to add messages to it.
    pub async fn write_old_chat(&self, chat: OldChat) -> Result<OldChatWriter, Error> {
        let mut pages = Vec::with_capacity(chat.pages.len());
        for page in &chat.pages {
            pages.push(Page { id: Some(page.id), messages: self.old_page(chat.id, page.id).await? });
        }
        Ok(OldChatWriter::with(chat, pages))
    }

    /// Saves what was added. If the app is closed halfway, the chat is as it was before. `is_complete` says that no
    /// more files are on their way, so those that no message mentions can go.
    pub async fn save_old_chat(&self, writer: &mut OldChatWriter, is_complete: bool) -> Result<(), Error> {
        let locker = locker(self);
        let chat = writer.chat.id;
        for page in writer.pages.iter_mut().filter(|page| page.id.is_none()) {
            let id = Uuid::now_v7();
            let sealed = seal(&locker, &[chat, id], &page.messages);
            let path = format!("/old-chats/{chat}/pages/{id}");
            self.send(Method::PUT, &path, |request| request.json(&sealed)).await?;
            page.id = Some(id);
        }
        writer.chat.pages = writer.pages.iter().filter_map(Page::describe).collect();
        let files = writer.pages.iter().flat_map(|page| &page.messages).flat_map(|message| &message.files);
        let files = files.flat_map(|file| [Some(file.id), file.preview.as_ref().map(|preview| preview.id)]).flatten();
        let cover = NewOldChatCover {
            version: writer.chat.version,
            data: seal(&locker, &[chat], &writer.chat),
            pages: writer.chat.pages.iter().map(|page| page.id).collect(),
            files: is_complete.then(|| files.collect()),
        };
        let saved = self.send(Method::PUT, &format!("/old-chats/{chat}"), |request| request.json(&cover)).await;
        if let Err(error) = saved {
            // The answer to an earlier try may have got lost.
            let is_known = matches!(&error, Error::Refused(problem) if problem.code == ProblemCode::Conflict);
            let there = if is_known { self.old_chats().await? } else { return Err(error) };
            let same = there.iter().find(|there| there.id == chat && there.pages == writer.chat.pages);
            writer.chat.version = same.ok_or(error)?.version;
            return Ok(());
        }
        writer.chat.version += 1;
        Ok(())
    }
}

#[derive(Debug)]
struct Page {
    /// `None` for one that has changed since it was saved. It gets a new id, so the old one stays until it is replaced.
    id: Option<Uuid>,
    messages: Vec<OldMessage>,
}

impl Page {
    fn describe(&self) -> Option<OldPage> {
        let (first, last) = (self.messages.first()?.at, self.messages.last()?.at);
        Some(OldPage { id: self.id?, count: self.messages.len(), first, last })
    }
}

/// Puts messages into an old chat. Exports overlap, so it knows which ones are there already.
#[derive(Debug)]
pub struct OldChatWriter {
    chat: OldChat,
    pages: Vec<Page>,
    /// By mark, whether something was left out of the message.
    known: HashMap<Bytes, bool>,
}

impl OldChatWriter {
    pub fn new(service: &str, title: &str, is_group: bool) -> Self {
        let chat = OldChat {
            id: Uuid::now_v7(),
            version: 0,
            service: service.into(),
            title: title.into(),
            is_group,
            people: Vec::new(),
            pages: Vec::new(),
        };
        Self::with(chat, Vec::new())
    }

    fn with(chat: OldChat, pages: Vec<Page>) -> Self {
        let messages = pages.iter().flat_map(|page| &page.messages);
        let known = messages.map(|message| (message.mark.clone(), message.is_left_out)).collect();
        Self { chat, pages, known }
    }

    pub fn chat(&self) -> &OldChat {
        &self.chat
    }

    /// Whether this chat could use a message: it is new, or has what was left out before.
    pub fn wants(&self, mark: &Bytes, has_file: bool) -> bool {
        self.known.get(mark).is_none_or(|is_left_out| *is_left_out && has_file)
    }

    /// How many of these messages the chat has.
    pub fn has(&self, marks: &HashSet<Bytes>) -> usize {
        marks.iter().filter(|mark| self.known.contains_key(*mark)).count()
    }

    /// The number of a person in this chat. `is_me` is only noted if nobody else is.
    pub fn person(&mut self, name: &str, is_me: bool) -> usize {
        let people = &mut self.chat.people;
        let at = people.iter().position(|person| person.name == name).unwrap_or_else(|| {
            people.push(OldAuthor { name: name.into(), is_me: false });
            people.len() - 1
        });
        if is_me && !people.iter().any(|person| person.is_me) {
            people[at].is_me = true;
        }
        at
    }

    /// Adds a message where it belongs in time, or gives one that is there what was left out.
    pub fn add(&mut self, message: OldMessage) {
        if !self.wants(&message.mark, !message.files.is_empty()) {
            return;
        }
        let is_there = self.known.insert(message.mark.clone(), message.is_left_out).is_some();
        if is_there {
            for page in &mut self.pages {
                if let Some(old) = page.messages.iter_mut().find(|old| old.mark == message.mark) {
                    // Who and when stay, because the first export may have known the seconds.
                    *old = OldMessage { at: old.at, from: old.from, ..message };
                    page.id = None;
                    return;
                }
            }
            return;
        }
        // After everything of the same moment, because exports are in order.
        let at = self.pages.partition_point(|page| page.messages.first().is_some_and(|first| first.at <= message.at));
        let at = at.saturating_sub(1);
        if self.pages.is_empty() || at + 1 == self.pages.len() && self.pages[at].is_full_before(&message) {
            self.pages.push(Page { id: None, messages: vec![message] });
            return;
        }
        let page = &mut self.pages[at];
        let place = page.messages.partition_point(|other| other.at <= message.at);
        page.messages.insert(place, message);
        page.id = None;
        if page.messages.len() >= PAGE * 2 {
            let rest = page.messages.split_off(PAGE);
            self.pages.insert(at + 1, Page { id: None, messages: rest });
        }
    }
}

impl Page {
    /// Whether a message that comes at the end needs a new page.
    fn is_full_before(&self, message: &OldMessage) -> bool {
        self.messages.len() >= PAGE && self.messages.last().is_some_and(|last| last.at <= message.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(number: i64) -> OldMessage {
        OldMessage {
            mark: number.to_be_bytes().to_vec().into(),
            at: Timestamp::from_second(1_700_000_000 + number).unwrap(),
            from: Some(0),
            text: number.to_string(),
            files: Vec::new(),
            is_left_out: false,
        }
    }

    fn said(writer: &OldChatWriter) -> Vec<String> {
        writer.pages.iter().flat_map(|page| &page.messages).map(|message| message.text.clone()).collect()
    }

    #[test]
    fn exports_that_overlap_become_one_chat() {
        let mut writer = OldChatWriter::new("WhatsApp", "Anna", false);
        let expected: Vec<String> = (0..3000).map(|number| number.to_string()).collect();
        // The newest first, as with an export with pictures that only reaches back a little.
        for number in (2000..3000).chain(0..2500) {
            writer.add(message(number));
        }
        assert_eq!(said(&writer), expected);
        assert!(writer.pages.iter().all(|page| (1..PAGE * 2).contains(&page.messages.len())));
    }

    #[test]
    fn only_pages_that_change_are_saved_again() {
        let mut writer = OldChatWriter::new("WhatsApp", "Anna", false);
        (0..2000).for_each(|number| writer.add(message(number)));
        writer.pages.iter_mut().for_each(|page| page.id = Some(Uuid::now_v7()));
        let before = writer.pages.len();
        (1500..2001).for_each(|number| writer.add(message(number)));
        assert_eq!(writer.pages.iter().filter(|page| page.id.is_none()).count(), 1);
        assert_eq!(writer.pages.len(), before + 1);
    }

    #[test]
    fn a_picture_can_come_later() {
        let mut writer = OldChatWriter::new("WhatsApp", "Anna", false);
        writer.add(OldMessage { is_left_out: true, text: "<Media omitted>".into(), ..message(1) });
        assert!(!writer.wants(&message(1).mark, false) && writer.wants(&message(1).mark, true));
        let file = Attachment {
            id: Uuid::now_v7(),
            key: vec![1].into(),
            name: "a.jpg".into(),
            media: "image/jpeg".into(),
            size: 1,
            shape: None,
            glimpse: None,
            preview: None,
            seconds: None,
        };
        writer.add(OldMessage { files: vec![file], text: String::new(), ..message(1) });
        let [page] = &writer.pages[..] else { panic!("one page") };
        assert_eq!((page.messages.len(), page.messages[0].files.len()), (1, 1));
        assert!(!page.messages[0].is_left_out);
    }
}
