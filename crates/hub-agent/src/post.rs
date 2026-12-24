//! What people say to each other, as far as the AI may read it, and how it passes something on.
//!
//! Chats are end-to-end encrypted. The AI can only read those that it is a member of, and it shows somebody only those
//! that they are in too, from when they came in. To somebody who shares no such chat, it speaks in their own conversation
//! with it.

use std::sync::{Arc, OnceLock, Weak};

use anyhow::Context;
use hub_ai::{Part, Reply, Stop, Usage};
use hub_protocol::ai::{AiEvent, ConversationKind};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    Agents, Inner,
    books::{Body, Books},
    finds::CONVERSATIONS,
    show, tools,
};

/// A chat that both the AI and the person it works for are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedChat {
    pub id: Uuid,
    /// The name of the group, or of the other person.
    pub title: String,
    pub is_group: bool,
    /// Everybody else in it, except for the AI.
    pub others: Vec<String>,
    /// Somebody in it does not live here.
    pub has_guests: bool,
    /// The oldest first.
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub at: Timestamp,
    pub text: String,
}

/// Somebody who has an account here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    pub account: Uuid,
    pub person: Uuid,
    pub name: String,
}

/// The part of the hub that opens and seals letters for the AI.
pub trait Chats: Send + Sync {
    fn shared_with(&self, account: Uuid) -> Vec<SharedChat>;

    fn neighbours(&self) -> Vec<Neighbour>;

    /// Says something as the AI. It arrives as soon as everybody's devices can be reached.
    fn say(&self, chat: Uuid, text: String) -> anyhow::Result<()>;
}

/// The way from one account to others. Empty until the hub has started.
#[derive(Default)]
pub struct Post {
    chats: OnceLock<Arc<dyn Chats>>,
    agents: OnceLock<Weak<Inner>>,
}

impl Post {
    pub fn chats(&self) -> Option<&dyn Chats> {
        self.chats.get().map(|chats| &**chats)
    }

    /// Tells somebody at home something in their own conversation with the AI, where they can answer it.
    pub async fn pass_on(&self, from: &str, to: &Neighbour, text: &str) -> anyhow::Result<()> {
        let agents = Agents(self.agents.get().and_then(Weak::upgrade).context("The hub is being switched off")?);
        let account = agents.account(to.account, to.person).await?;
        let title = format!("From {from}");
        let talk = account.books.new_talk(ConversationKind::Chat, None, &title, None, None, true).await?.shown;
        account.show(talk.clone());
        let bodies = vec![
            Body::Notice { text: format!("{from} asked the assistant to pass this on"), note: String::new() },
            Body::Ai {
                reply: Reply {
                    parts: vec![Part::Text { text: text.into() }],
                    stop: Stop::Done,
                    usage: Usage::default(),
                    original: None,
                },
                made: None,
            },
        ];
        let mut connection = account.books.pool.acquire().await?;
        for entry in Books::append(&mut connection, talk.id, None, bodies).await? {
            if let Some(entry) = show::entry(&entry) {
                account.emit(AiEvent::Entry { conversation: talk.id, entry });
            }
        }
        account.changed(CONVERSATIONS, talk.id);
        account.point_to(talk.id, &title, &tools::first_words(text, 240), true).await?;
        Ok(())
    }
}

impl Agents {
    /// Lets the AI take part in what people say to each other. For when the hub starts.
    pub fn join(&self, chats: Arc<dyn Chats>) {
        let post = &self.0.shared.post;
        let is_first = post.chats.set(chats).is_ok() && post.agents.set(Arc::downgrade(&self.0)).is_ok();
        debug_assert!(is_first, "there is only one post");
    }
}
