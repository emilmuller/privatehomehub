//! The chats that the AI shares with somebody, for when it works for that person elsewhere.

use std::sync::{Arc, Weak};

use anyhow::Context;
use bytes::Bytes;
use futures::{TryStreamExt, future::BoxFuture};
use hub_agent::{Chats, Line, Listener, Neighbour, SentFile, SharedChat};
use hub_messenger::{Address, Body, ChatKind, ChatView, Content, Event, Message, Text, pieces};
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
    fn shared_with(&self, account: Uuid) -> Vec<SharedChat> {
        let Some(ai) = self.0.upgrade() else { return Vec::new() };
        let me = ai.messenger.me();
        let you = Address { account, ..me };
        let view = ai.messenger.view().borrow().clone();
        let chats = view.chats.iter().filter(|chat| !chat.gone && chat.me().is_some() && chat.member(you).is_some());
        chats
            .map(|chat| {
                let others: Vec<_> =
                    people(chat).filter(|member| member.address != you).map(|member| member.name.clone()).collect();
                SharedChat {
                    id: chat.id,
                    title: title_for(chat, you),
                    is_group: chat.kind == ChatKind::Group,
                    has_guests: chat.members.iter().any(|member| member.address.home != me.home),
                    others,
                    lines: lines(chat, you),
                }
            })
            .collect()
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
        ai.messenger.say(chat, Content::Text(Text { text: text.clone(), answers: None, files: Vec::new() }))?;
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

    fn sent(&self, to: Listener, id: Uuid) -> Option<SentFile> {
        let ai = self.0.upgrade()?;
        let me = ai.messenger.me();
        let view = ai.messenger.view().borrow().clone();
        let mut chats = view.chats.iter().filter(|chat| !chat.gone && chat.me().is_some());
        match to {
            Listener::Account(account) => {
                let you = Address { account, ..me };
                let mut shared = chats.filter(|chat| chat.member(you).is_some());
                shared.find_map(|chat| sent(chat.id, me.home, since(chat, |who| who == you), id))
            }
            // Whoever came in last does not hear of what was sent before.
            Listener::Everyone { chat } => {
                let chat = chats.find(|known| known.id == chat)?;
                sent(chat.id, me.home, since(chat, |who| people(chat).any(|member| member.address == who)), id)
            }
        }
    }

    fn fetch(&self, file: &SentFile) -> BoxFuture<'_, anyhow::Result<Bytes>> {
        let (ai, SentFile { chat, id, key, .. }) = (self.0.upgrade(), file.clone());
        Box::pin(async move {
            let ai = ai.context("The hub is being switched off")?;
            let (_, sealed) = ai.messages.file(ai.me, chat, id).await?;
            let content = pieces::opened(sealed.map_err(anyhow::Error::from), pieces::locker(&key.0)?);
            Ok(content.try_concat().await?.into())
        })
    }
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
