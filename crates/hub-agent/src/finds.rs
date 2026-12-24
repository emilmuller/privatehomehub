//! What people and the AI said to each other, and what it remembered and wrote down, for the search.
//!
//! All of it stands on the shelf of one account, or of one chat. Only shared pages are for the whole family.

use std::sync::{Arc, Weak};

use futures::future::BoxFuture;
use hub_index::{Audience, Index, Key, OPEN, Part, Source, Thing, version_from, version_of};
use hub_protocol::ai::{ConversationKind, PageKind};
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use crate::{
    Agents, Inner,
    books::{Body, Books, said, text_of},
    pages::{self, Row},
};

pub const CONVERSATIONS: &str = "conversations";
pub const MEMORIES: &str = "memories";
pub const PAGES: &str = "pages";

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

    /// The pages that count now.
    async fn pages(&self, audience: Audience) -> anyhow::Result<Vec<Row>> {
        let Some(inner) = self.0.upgrade() else { return Ok(Vec::new()) };
        Ok(match audience {
            Audience::Home => pages::shared(&inner.shared.home.home).await?,
            Audience::Own(_) => match self.books(audience).await? {
                Some(books) => pages::own(&books).await?,
                None => Vec::new(),
            },
        })
    }
}

/// Lets everything that was said and learned be found.
pub(crate) fn add_to(index: &Index, agents: &Agents) {
    let library = Library(Arc::downgrade(&agents.0));
    index.add(Arc::new(Conversations(library.clone())));
    index.add(Arc::new(Memories(library.clone())));
    index.add(Arc::new(Pages(library)));
}

/// Every conversation is one thing, and each message with what the AI answered is a part of it.
struct Conversations(Library);

/// Nobody looks for how the AI puts its pages in order, or for what a helper reported to it.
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
                });
            }
            Ok(things)
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        let query = "select id from conversations where id = any($1) and kind in ('chat', 'task')";
        Box::pin(self.0.there(audience, query, ids))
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

struct Memories(Library);

impl Memories {
    async fn all(&self, audience: Audience, only: Option<&[Uuid]>) -> anyhow::Result<Vec<Thing>> {
        let Some(books) = self.0.books(audience).await? else { return Ok(Vec::new()) };
        let query = "select id, text, private, created_at from memories where $1::uuid[] is null or id = any($1)
                     order by id desc";
        let rows: Vec<(Uuid, String, bool, SqlTimestamp)> =
            sqlx::query_as(query).bind(only).fetch_all(&books.pool).await?;
        let things = rows.into_iter().map(|(id, text, private, at)| {
            let mut thing = Thing {
                key: Key::new(MEMORIES, id),
                version: 0,
                kind: "memory".into(),
                title: String::new(),
                within: String::new(),
                parts: vec![text.into()],
                at: Some(at.to_jiff()),
                labels: if private { Vec::new() } else { vec![OPEN.into()] },
            };
            thing.version = version_of(&thing);
            thing
        });
        Ok(things.collect())
    }
}

impl Source for Memories {
    fn name(&self) -> &'static str {
        MEMORIES
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move { Ok(versions(self.all(audience, None).await?)) })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(self.all(audience, Some(ids)))
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(self.0.there(audience, "select id from memories where id = any($1)", ids))
    }
}

fn versions(things: Vec<Thing>) -> Vec<(Uuid, u64)> {
    things.into_iter().map(|thing| (thing.key.id, thing.version)).collect()
}

struct Pages(Library);

/// Every version of a page is another row, so the id comes from what does not change.
pub fn page_id(name: &str, private: bool) -> Uuid {
    let hash = blake3::hash(format!("{private} {name}").as_bytes());
    Uuid::new_v8(hash.as_bytes().first_chunk().copied().unwrap_or_default())
}

impl Pages {
    async fn all(&self, audience: Audience) -> anyhow::Result<Vec<Thing>> {
        let things = self.0.pages(audience).await?.into_iter().map(|page| {
            let mut thing = Thing {
                key: Key::new(PAGES, page_id(&page.name, page.private)),
                version: 0,
                kind: if page.kind() == PageKind::Skill { "skill" } else { "page" }.into(),
                title: page.name,
                within: page.about,
                parts: vec![page.text.into()],
                // What it says holds now, whenever it was written.
                at: None,
                labels: if page.private { Vec::new() } else { vec![OPEN.into()] },
            };
            thing.version = version_of(&thing);
            thing
        });
        Ok(things.collect())
    }
}

/// There are few enough pages to read all of them every time.
impl Source for Pages {
    fn name(&self) -> &'static str {
        PAGES
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move { Ok(versions(self.all(audience).await?)) })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            Ok(self.all(audience).await?.into_iter().filter(|page| ids.contains(&page.key.id)).collect())
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let there = self.0.pages(audience).await?.into_iter().map(|page| page_id(&page.name, page.private));
            Ok(there.filter(|id| ids.contains(id)).collect())
        })
    }
}
