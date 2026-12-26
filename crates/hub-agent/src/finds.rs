//! What people and the AI said to each other, and what it does by itself, for the search.
//!
//! All of it stands on the shelf of one account, or of one chat.

use std::sync::{Arc, Weak};

use futures::future::BoxFuture;
use hub_index::{Audience, Index, Key, Part, Source, Thing, version_from, version_of};
use hub_protocol::ai::ConversationKind;
use uuid::Uuid;

use crate::{
    Agents, Inner,
    books::{Body, Books, said, text_of},
};

pub const CONVERSATIONS: &str = "conversations";
/// Those that the AI does at some time or when something happens.
pub const TASKS: &str = "tasks";

/// Characters of one message. Nobody searches for the end of a very long text that somebody pasted.
const LONGEST: usize = 40_000;

/// Where the books of all accounts are.
#[derive(Clone)]
struct Library(Weak<Inner>);

impl Library {
    /// `None` for somebody who has never used the AI, and for the family, which has no books of its own.
    async fn books(&self, audience: Audience) -> anyhow::Result<Option<Books>> {
        let (Some(inner), Audience::Own(id)) = (self.0.upgrade(), audience) else { return Ok(None) };
        inner.books.open_if_there(id, Books::open).await
    }

    async fn there(&self, audience: Audience, query: &'static str, ids: &[Uuid]) -> anyhow::Result<Vec<Uuid>> {
        let Some(books) = self.books(audience).await? else { return Ok(Vec::new()) };
        Ok(sqlx::query_scalar(query).bind(ids).fetch_all(&books.pool).await?)
    }

    async fn tasks(&self, audience: Audience) -> anyhow::Result<Vec<Thing>> {
        let Some(books) = self.books(audience).await? else { return Ok(Vec::new()) };
        let all: Vec<(Uuid, String, String, String)> =
            sqlx::query_as("select id, title, words, instructions from schedules where source is null")
                .fetch_all(&books.pool)
                .await?;
        let things = all.into_iter().map(|(id, title, words, instructions)| Thing {
            key: Key::new(TASKS, id),
            version: 0,
            kind: "scheduled_task".into(),
            title,
            within: String::new(),
            parts: [words, instructions].into_iter().filter(|text| !text.is_empty()).map(Part::from).collect(),
            at: None,
            labels: Vec::new(),
            with: Vec::new(),
        });
        Ok(things.collect())
    }
}

/// Lets all of it be found.
pub(crate) fn add_to(index: &Index, agents: &Agents) {
    let library = Library(Arc::downgrade(&agents.0));
    index.add(Arc::new(Conversations(library.clone())));
    index.add(Arc::new(Tasks(library)));
}

/// Every conversation is one thing, and each message with what the AI answered is a part of it.
struct Conversations(Library);

/// Nobody looks for how the AI puts the wiki in order, or for what a helper reported to it.
fn can_be_found(kind: ConversationKind) -> bool {
    matches!(kind, ConversationKind::Chat | ConversationKind::Task | ConversationKind::Idea)
}

fn version_of_talk(head: Option<Uuid>, title: &str) -> u64 {
    version_from([head.unwrap_or_default().as_bytes(), title.as_bytes()])
}

impl Source for Conversations {
    fn name(&self) -> &'static str {
        CONVERSATIONS
    }

    fn is_evidence(&self) -> bool {
        false
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move {
            let Some(books) = self.0.books(audience).await? else { return Ok(Vec::new()) };
            let query =
                "select id, head_id, title from conversations where kind in ('chat', 'task') order by updated_at desc";
            let all: Vec<(Uuid, Option<Uuid>, String)> = sqlx::query_as(query).fetch_all(&books.pool).await?;
            Ok(all.into_iter().map(|(id, head, title)| (id, version_of_talk(head, &title))).collect())
        })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let Some(books) = self.0.books(audience).await? else { return Ok(Vec::new()) };
            let mut things = Vec::new();
            for id in ids {
                let Some(talk) = books.talk(*id).await?.filter(|talk| can_be_found(talk.shown.kind)) else { continue };
                things.push(Thing {
                    key: Key::new(CONVERSATIONS, *id),
                    version: version_of_talk(talk.head, &talk.shown.title),
                    kind: "conversation".into(),
                    parts: exchanges(&books, talk.head).await?,
                    title: talk.shown.title,
                    within: String::new(),
                    at: Some(talk.shown.updated_at),
                    labels: Vec::new(),
                    with: Vec::new(),
                });
            }
            Ok(things)
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        let query = "select id from conversations where id = any($1) and kind in ('chat', 'task')";
        Box::pin(self.0.there(audience, query, ids))
    }

    fn connected(&self, audience: Audience, id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(books) = self.0.books(audience).await? else { return Ok(Vec::new()) };
            let of_project = sqlx::query_scalar("select id from conversations where project_id = $1").bind(id);
            Ok(of_project.fetch_all(&books.pool).await?)
        })
    }
}

/// A question says little without its answer, and an answer without its question.
async fn exchanges(books: &Books, head: Option<Uuid>) -> sqlx::Result<Vec<Part>> {
    let mut parts: Vec<Part> = Vec::new();
    for entry in books.path(head).await? {
        let (is_person, text) = match &entry.body {
            Body::Person { content, .. } => (true, text_of(content)),
            Body::Ai { reply, .. } => (false, said(reply)),
            _ => continue,
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let text = &text[..text.floor_char_boundary(LONGEST)];
        match parts.last_mut().filter(|_| !is_person) {
            Some(last) => {
                last.text.push_str("\n\n");
                last.text.push_str(text);
            }
            None => parts.push(Part { id: Some(entry.id), text: text.to_owned(), ..Part::default() }),
        }
    }
    Ok(parts)
}

/// There are few enough of them to read all of them every time.
struct Tasks(Library);

impl Source for Tasks {
    fn name(&self) -> &'static str {
        TASKS
    }

    fn is_evidence(&self) -> bool {
        false
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move {
            Ok(self.0.tasks(audience).await?.iter().map(|task| (task.key.id, version_of(task))).collect())
        })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let all = self.0.tasks(audience).await?.into_iter();
            let these = all.filter(|task| ids.contains(&task.key.id));
            Ok(these.map(|task| Thing { version: version_of(&task), ..task }).collect())
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(self.0.there(audience, "select id from schedules where id = any($1) and source is null", ids))
    }
}
