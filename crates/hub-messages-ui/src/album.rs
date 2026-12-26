//! The pictures of a chat, one after the other in a window of their own.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, RenderImage, SharedString};
use hub_app::{
    Account, Thing,
    words::{at, size},
};
use hub_client::{
    Error, SentFile,
    messenger::{Attachment, Body, ChatView},
    protocol::Audience,
};
use hub_ui::Icon;
use hub_viewer_ui::{Content, Item, Look, Looker, Source, Work, looks_at};
use hub_views::chat::first_name;
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    MESSAGES,
    chats::Chats,
    old::{OldTalk, key_of as old_key},
    pictures::Pictures,
};

/// Before the ids in the key of such a window.
const PICTURE: &str = "picture/";

/// Where the pictures are.
#[derive(Clone)]
pub enum Place {
    Chat(Uuid),
    /// One from another app, which somebody looks through.
    Old(Entity<OldTalk>),
}

/// One picture of a chat, and all the others in it are next to it.
pub fn picture_of(place: Place, file: Uuid, cx: &mut App) -> Thing {
    let story = Story::of(&place, cx);
    let title = story.items(cx).and_then(|items| Some(items.into_iter().find(|item| item.id == file)?.title));
    let key = match &place {
        Place::Chat(chat) => key_of(&chat.to_string(), file),
        Place::Old(talk) => key_of(&old_key(talk.read(cx).id), file),
    };
    looks_at(file, (key, title.unwrap_or_else(|| "Photo".into()), Icon::Photos), "", move |cx| Story::of(&place, cx))
}

/// The same for one that comes back after the app was closed.
pub fn thing(key: &str, cx: &mut App) -> Option<Thing> {
    let (chat, file) = key.strip_prefix(PICTURE)?.split_once('/')?;
    Some(picture_of(Place::Chat(chat.parse().ok()?), file.parse().ok()?, cx))
}

fn key_of(chat: &str, file: Uuid) -> SharedString {
    format!("{}:{PICTURE}{chat}/{file}", MESSAGES.id).into()
}

struct Story {
    /// The hub gives out the files of a chat only to those who are in it.
    chat: Uuid,
    from: From,
    pictures: Entity<Pictures>,
}

enum From {
    Chat(Entity<Chats>),
    Old(Entity<OldTalk>),
}

/// Whoever sent it, or `None` for the person who looks at it.
fn item(chat: &str, sender: Option<&str>, sent: Timestamp, file: &Attachment) -> Item<Attachment> {
    Item {
        id: file.id,
        key: key_of(chat, file.id),
        title: match sender {
            Some(name) => format!("Photo from {}", first_name(name)).into(),
            None => "Photo you sent".into(),
        },
        detail: format!("{}, {}", at(sent), size(file.size.cast_signed())).into(),
        file: file.name.clone().into(),
        is_paper: false,
        what: file.clone(),
    }
}

fn items_of(chat: &ChatView) -> Vec<Item<Attachment>> {
    let key = chat.id.to_string();
    let all = chat.messages.iter().flat_map(|message| {
        let files = if let Body::Text { files, .. } = &message.body { &files[..] } else { &[] };
        let sender = (!message.is_mine).then_some(&*message.name);
        let key = &key;
        files.iter().filter(|file| file.is_picture()).map(move |file| item(key, sender, message.at, file))
    });
    all.collect()
}

impl Story {
    fn of(place: &Place, cx: &mut App) -> Self {
        let (chat, from) = match place {
            Place::Chat(chat) => (*chat, From::Chat(Chats::of(cx))),
            Place::Old(talk) => (talk.read(cx).id, From::Old(talk.clone())),
        };
        Self { chat, from, pictures: Pictures::of(cx) }
    }

    /// `None` as long as nobody knows.
    fn items(&self, cx: &App) -> Option<Vec<Item<Attachment>>> {
        match &self.from {
            From::Chat(chats) => {
                let chats = chats.read(cx);
                let chat = chats.view().chat(self.chat);
                chats.is_open().then(|| chat.map(|chat| items_of(chat)).unwrap_or_default())
            }
            From::Old(talk) => {
                let key = old_key(self.chat);
                let said = talk.read(cx).said(cx);
                let all = said.flat_map(|(message, author)| {
                    let sender = author.filter(|author| !author.is_me).map(|author| &*author.name);
                    let key = &key;
                    let pictures = message.files.iter().filter(|file| file.is_picture());
                    pictures.map(move |file| item(key, sender, message.at, file))
                });
                Some(all.collect())
            }
        }
    }
}

impl Source for Story {
    type What = Attachment;

    fn content(&self, cx: &mut App) -> Content<Attachment> {
        self.items(cx).map_or(Content::Coming, Content::Here)
    }

    fn look(&self, item: &Item<Attachment>, cx: &mut App) -> Look {
        match self.pictures.read(cx).is_damaged(&item.what) {
            true => Look::Nothing,
            false => Look::Pages(vec![item.what.shape.unwrap_or((4, 3))]),
        }
    }

    fn picture(&self, item: &Item<Attachment>, _: u32, is_large: bool, cx: &mut App) -> Option<Arc<RenderImage>> {
        self.pictures.update(cx, |pictures, cx| {
            let picture = pictures.get(self.chat, &item.what, is_large, cx).map(|picture| picture.image);
            // Its blur stands in for the small one.
            picture.or_else(|| if is_large { None } else { pictures.glimpse(&item.what) })
        })
    }

    fn fetch(&self, item: &Item<Attachment>, cx: &App) -> Box<dyn FnOnce(PathBuf) -> Work + Send> {
        let (session, chat, sent) = (Account::session(cx), self.chat, SentFile::from(&item.what));
        Box::new(move |path| Box::pin(async move { session.save_chat_file(chat, &sent, &path).await }))
    }

    fn keep(&self, item: &Item<Attachment>, cx: &App) -> Work {
        let (session, fetch) = (Account::session(cx), self.fetch(item, cx));
        let name = hub_app::open::safe_name(&item.what.name);
        Box::pin(async move {
            let folder = tempfile::tempdir().map_err(|error| Error::Disk(error.into()))?;
            let path = folder.path().join(name);
            fetch(path.clone()).await?;
            session.upload(&path, Audience::Private, None, |_| {}).await.map(drop)
        })
    }

    fn watch(&self, cx: &mut Context<Looker<Self>>) {
        cx.observe(&self.pictures, Looker::follow).detach();
        match &self.from {
            From::Chat(chats) => cx.observe(chats, Looker::follow).detach(),
            From::Old(talk) => cx.observe(talk, Looker::follow).detach(),
        }
    }

    fn more(&self, cx: &mut App) {
        if let From::Old(talk) = &self.from {
            talk.update(cx, |talk, cx| talk.look_back(cx));
        }
    }
}
