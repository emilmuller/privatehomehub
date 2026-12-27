//! The chats that the AI shares with somebody, for when it works for that person elsewhere.

use std::{
    collections::HashSet,
    sync::{Arc, Weak},
};

use anyhow::Context;
use bytes::Bytes;
use futures::future::BoxFuture;
use hub_agent::{Chats, Line, Listener, Neighbour, SentFile, SharedChat};
use hub_messenger::{Address, Body, ChatKind, ChatView, Content, Event, Message, Text};
use hub_protocol::HubKey;
use uuid::Uuid;

use crate::{ChatAi, Inner, people, said};

/// What the agents hold. Weak, because the AI in the chats holds them too, and has to close its file when the hub stops.
pub struct SharedChats(Weak<Inner>);

impl SharedChats {
    pub fn new(ai: &ChatAi) -> Self {
        Self(Arc::downgrade(&ai.0))
    }
}

impl Chats for SharedChats {
    fn shared_with(&self, account: Uuid) -> BoxFuture<'_, Vec<SharedChat>> {
        Box::pin(async move {
            let Some(ai) = self.0.upgrade() else { return Vec::new() };
            let you = Address { account, ..ai.messenger.me() };
            let shown = |chat: &ChatView| {
                let others = people(chat).filter(|member| member.address != you);
                SharedChat {
                    id: chat.id,
                    title: title_for(chat, you),
                    is_group: chat.kind == ChatKind::Group,
                    has_guests: chat.members.iter().any(|member| member.address.home != you.home),
                    others: others.map(|member| member.name.clone()).collect(),
                    lines: lines(chat, you),
                }
            };
            let locked = ai.locked_for(you).await;
            let view = ai.messenger.view().borrow().clone();
            view.chats.iter().filter(|chat| is_shared(chat, you, &locked)).map(|chat| shown(chat)).collect()
        })
    }

    fn neighbours(&self) -> Vec<Neighbour> {
        let Some(ai) = self.0.upgrade() else { return Vec::new() };
        let view = ai.messenger.view().borrow().clone();
        let home = ai.messenger.me().home;
        let known = view.contacts.iter().filter(|contact| contact.address.home == home);
        let known = known.filter_map(|contact| {
            Some(Neighbour { account: contact.address.account, person: contact.person?, name: contact.name.clone() })
        });
        known.collect()
    }

    fn say(&self, chat: Uuid, text: String) -> anyhow::Result<()> {
        let ai = self.0.upgrade().context("The hub is being switched off")?;
        ai.messenger.say(chat, Content::Text(Text { text: text.clone(), ..Text::default() }))?;
        tokio::spawn(async move {
            let memory = ai.rooms.lock().await.get(&chat).map(|room| room.memory);
            if let Some(memory) = memory
                && let Err(error) = ai.agents.wrote_in_room(memory, &text).await
            {
                tracing::warn!("The AI does not know what it wrote in a chat: {error:#}");
            }
        });
        Ok(())
    }

    fn sent(&self, to: Listener, id: Uuid) -> BoxFuture<'_, Option<SentFile>> {
        Box::pin(async move {
            let ai = self.0.upgrade()?;
            let me = ai.messenger.me();
            match to {
                Listener::Account(account) => {
                    let you = Address { account, ..me };
                    let locked = ai.locked_for(you).await;
                    let view = ai.messenger.view().borrow().clone();
                    let mut shared = view.chats.iter().filter(|chat| is_shared(chat, you, &locked));
                    shared.find_map(|chat| sent(chat.id, me.home, since(chat, |who| who == you), id))
                }
                // Whoever came in last does not hear of what was sent before.
                Listener::Everyone { chat } => {
                    let view = ai.messenger.view().borrow().clone();
                    let mut chats = view.chats.iter().filter(|chat| !chat.gone && chat.me().is_some());
                    let chat = chats.find(|known| known.id == chat)?;
                    sent(chat.id, me.home, since(chat, |who| people(chat).any(|member| member.address == who)), id)
                }
            }
        })
    }

    fn fetch(&self, file: &SentFile) -> BoxFuture<'_, anyhow::Result<Bytes>> {
        let (ai, SentFile { chat, id, key, .. }) = (self.0.upgrade(), file.clone());
        Box::pin(async move { ai.context("The hub is being switched off")?.content(chat, id, &key.0).await })
    }
}

impl Inner {
    /// The chats that a child doesn't get to read yet. None if nobody can say.
    async fn locked_for(&self, you: Address) -> Option<HashSet<Uuid>> {
        let locked = self.messages.locked(you, None).await;
        locked.inspect_err(|error| tracing::warn!("Nobody can say what somebody may read: {error}")).ok()
    }
}

/// Whether the AI and `you` are both in it, and nothing keeps `you` from reading it.
fn is_shared(chat: &ChatView, you: Address, locked: &Option<HashSet<Uuid>>) -> bool {
    let is_open = locked.as_ref().is_some_and(|locked| !locked.contains(&chat.id));
    is_open && !chat.gone && chat.me().is_some() && chat.member(you).is_some()
}

/// What `you` call a chat: its name, or who else is in it.
pub fn title_for(chat: &ChatView, you: Address) -> String {
    if chat.kind == ChatKind::Group && !chat.title.is_empty() {
        return chat.title.clone();
    }
    let others = people(chat).filter(|member| member.address != you).map(|member| member.name.clone());
    others.collect::<Vec<_>>().join(", ")
}

/// Everything since the last of `who` came in.
fn since(chat: &ChatView, who: impl Fn(Address) -> bool) -> impl Iterator<Item = &Message> {
    let came = chat.messages.iter().rposition(|message| match &message.body {
        Body::Event(Event::Added { who: added, .. }) => who(*added),
        _ => false,
    });
    chat.messages.iter().skip(came.unwrap_or(0))
}

/// What `you` can read as well.
fn lines(chat: &ChatView, you: Address) -> Vec<Line> {
    let said = since(chat, |who| who == you).filter_map(|message| said(chat, message, you));
    said.map(|said| Line { text: said.in_full(), name: said.name, at: said.at }).collect()
}

/// A file that was sent in one of these messages.
fn sent<'a>(chat: Uuid, home: HubKey, messages: impl Iterator<Item = &'a Message>, id: Uuid) -> Option<SentFile> {
    messages.into_iter().find_map(|message| {
        let Body::Text { files, .. } = &message.body else { return None };
        let file = files.iter().find(|file| file.id == id)?;
        Some(SentFile {
            chat,
            id,
            key: file.key.clone(),
            name: file.name.clone(),
            mime: file.media.clone(),
            size: file.size,
            by: message.name.clone(),
            is_from_a_guest: message.from.home != home,
            at: message.at,
            small: file.preview.as_ref().map(|small| (small.id, small.key.clone())),
        })
    })
}
