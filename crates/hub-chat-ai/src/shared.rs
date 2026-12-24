//! The chats that the AI shares with somebody, for when it works for that person elsewhere.

use std::sync::{Arc, Weak};

use anyhow::Context;
use hub_agent::{Chats, Line, Neighbour, SharedChat};
use hub_messenger::{Address, Body, ChatKind, ChatView, Content, Event, Text};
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
                    has_guests: people(chat).any(|member| member.address.home != me.home),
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
}

/// What `you` call a chat: its name, or who else is in it.
pub fn title_for(chat: &ChatView, you: Address) -> String {
    if chat.kind == ChatKind::Group && !chat.title.is_empty() {
        return chat.title.clone();
    }
    let others = people(chat).filter(|member| member.address != you).map(|member| member.name.clone());
    others.collect::<Vec<_>>().join(", ")
}

/// What `you` can read as well: everything since they came in.
fn lines(chat: &ChatView, you: Address) -> Vec<Line> {
    let came = chat.messages.iter().rposition(|message| match &message.body {
        Body::Event(Event::Added { who, .. }) => *who == you,
        _ => false,
    });
    let messages = chat.messages.iter().skip(came.unwrap_or(0));
    let said = messages.filter_map(|message| said(message, message.from.home));
    said.map(|said| Line { text: said.in_full(), name: said.name, at: said.at }).collect()
}
