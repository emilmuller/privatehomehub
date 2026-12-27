//! Pages and memos for the search.
//!
//! A page is one thing for what everybody may hear of it, and another one for what is private on it. So whoever looks for
//! something that others will see finds the page without its private lines.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Weak},
};

use anyhow::Context;
use futures::future::BoxFuture;
use hub_index::{Audience, Index, Key, OPEN, OUTSIDE, Part, Rooms, Source, Thing, version_from};
use hub_protocol::{wiki::AppliesTo, wiki_data::LiveBlock};
use parking_lot::Mutex;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    Inner, Wiki, Wikis,
    page::{Line, PageRow, Seen, Sight, Source as From},
    text::{heading, without_links, without_values},
};

pub const PAGES: &str = "wiki";
pub const MEMOS: &str = "memos";
/// Another one has all pages read again, after a change to [`Found::thing`].
const VERSION: &str = "4";

/// Lets everything be found that is in one of the wikis.
pub fn add_to(index: &Index, wikis: &Wikis) {
    let library = Library(Arc::downgrade(&wikis.0));
    index.keep_in(Arc::new(library.clone()));
    index.add(Arc::new(Pages { library: library.clone(), shown: Mutex::default() }));
    index.add(Arc::new(Memos(library)));
}

/// What the search calls the private lines of a page.
pub(crate) fn private_part(page: Uuid) -> Uuid {
    let hash = blake3::derive_key("Private Home Hub: the private lines of a page of the wiki", page.as_bytes());
    let bytes = hash.first_chunk().copied().unwrap_or_default();
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// These pages, as the search knows them.
pub(crate) fn with_private_parts(pages: &[Uuid]) -> impl Iterator<Item = Uuid> {
    pages.iter().flat_map(|page| [*page, private_part(*page)])
}

/// The index belongs to the wikis and not the other way round.
#[derive(Clone)]
struct Library(Weak<Inner>);

impl Library {
    async fn wiki(&self, audience: Audience) -> anyhow::Result<Option<Wiki>> {
        let Some(inner) = self.0.upgrade() else { return Ok(None) };
        Ok(Wikis(inner).if_there(audience).await?)
    }
}

/// What the search needs is kept next to the wiki of the same people. They share a few connections, and a database each
/// would take eight megabytes before there is anything in it.
impl Rooms for Library {
    fn room(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<PgPool>> {
        Box::pin(async move {
            let wikis = Wikis(self.0.upgrade().context("the wikis are closed")?);
            Ok(match audience {
                Audience::Home => wikis.home().pool,
                Audience::Own(whose) => wikis.own(whose).await?.pool,
            })
        })
    }
}

/// Which lines somebody finds, for each thing that the index has read. A page can lose lines without being changed, when
/// something they rest on is not there any more.
type Shown = HashMap<(Audience, Uuid), u64>;

struct Pages {
    library: Library,
    shown: Mutex<Shown>,
}

struct Found {
    row: PageRow,
    lines: Vec<Line>,
    is_private: bool,
}

impl Found {
    fn id(&self) -> Uuid {
        if self.is_private { private_part(self.row.id) } else { self.row.id }
    }

    /// The lines never change, so their names are enough.
    fn version(&self) -> u64 {
        let lines = self.lines.iter().map(|line| line.id.to_string());
        version_from(
            [VERSION.into(), self.row.cover.folder.clone(), self.row.cover.name.clone()].into_iter().chain(lines),
        )
    }

    fn thing(&self, seen: &Seen) -> Thing {
        let is_outside = |line: &Line| {
            !line.cites.is_empty()
                && line.cites.iter().all(|cite| seen.sources.get(&cite.source).is_none_or(|source| source.outside))
        };
        // A part is what stands below one heading.
        let mut parts: Vec<Part> = Vec::new();
        for line in &self.lines {
            let level = heading(&line.text);
            if level.is_some() || parts.is_empty() {
                let name = level.map(|level| without_links(line.text[level..].trim()));
                parts.push(Part { name, id: Some(self.row.id), ..Part::default() });
            }
            // A query says how to find something, and nobody searches for that.
            let is_live = LiveBlock::read(&line.text).is_some();
            if let Some(part) = parts.last_mut().filter(|_| level.is_none() && !is_live) {
                part.text += &without_links(&without_values(&line.text));
                part.text.push('\n');
            }
        }
        parts.retain(|part| !part.text.is_empty() || part.name.is_some());
        let mut labels = Vec::new();
        if !self.is_private {
            labels.push(OPEN.into());
        }
        if self.lines.iter().filter(|line| heading(&line.text).is_none()).all(is_outside) {
            labels.push(OUTSIDE.into());
        }
        let sources =
            self.lines.iter().flat_map(|line| &line.cites.0).filter_map(|cite| seen.sources.get(&cite.source));
        let rests_on: BTreeSet<Uuid> = sources.filter_map(|source| source.thing).collect();
        let is_skill = self.row.cover.applies_to() == Some(AppliesTo::WhenItFits);
        Thing {
            key: Key::new(PAGES, self.id()),
            version: self.version(),
            kind: if is_skill { "skill" } else { "wiki" }.into(),
            title: self.row.cover.name.clone(),
            within: self.row.cover.folder.clone(),
            parts,
            at: self.lines.iter().map(|line| line.made_at.to_jiff()).max(),
            labels,
            with: rests_on.into_iter().collect(),
        }
    }
}

impl Pages {
    /// All pages the way they are found now, or only these.
    async fn found(&self, audience: Audience, only: Option<&[Uuid]>) -> anyhow::Result<(Vec<Found>, Option<Seen>)> {
        let Some(wiki) = self.library.wiki(audience).await? else { return Ok((Vec::new(), None)) };
        let mut rows = wiki.rows().await?;
        if let Some(only) = only {
            rows.retain(|row| only.contains(&row.id) || only.contains(&private_part(row.id)));
        }
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let seen = wiki.seen(wiki.lines_on(&ids).await?, Sight::All, false).await?;
        let mut found = Vec::new();
        for row in rows {
            for is_private in [false, true] {
                // Headings say what the lines below them are about, so they are only on the open part if one of those is.
                let lines: Vec<Line> = seen.lines.iter().filter(|line| line.page == row.id).cloned().collect();
                let lines = side(lines, is_private);
                let one = Found { row: row.clone(), lines, is_private };
                if !one.lines.is_empty() && only.is_none_or(|only| only.contains(&one.id())) {
                    found.push(one);
                }
            }
        }
        Ok((found, Some(seen)))
    }

    fn shown(&self) -> parking_lot::MutexGuard<'_, Shown> {
        self.shown.lock()
    }
}

/// Either the open lines or the private ones, with the headings above them.
fn side(lines: Vec<Line>, private: bool) -> Vec<Line> {
    let lines = lines.into_iter().filter(|line| line.private == private || (private && heading(&line.text).is_some()));
    crate::page::without_empty_headings(lines.collect())
}

impl Source for Pages {
    fn name(&self) -> &'static str {
        PAGES
    }

    fn is_evidence(&self) -> bool {
        false
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move {
            let (found, _) = self.found(audience, None).await?;
            let all: Vec<(Uuid, u64)> = found.iter().map(|one| (one.id(), one.version())).collect();
            let mut shown = self.shown();
            shown.retain(|(of, _), _| *of != audience);
            shown.extend(all.iter().map(|(id, version)| ((audience, *id), *version)));
            Ok(all)
        })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let (found, seen) = self.found(audience, Some(ids)).await?;
            let Some(seen) = seen else { return Ok(Vec::new()) };
            let things: Vec<Thing> = found.iter().map(|one| one.thing(&seen)).collect();
            let mut shown = self.shown();
            for id in ids {
                shown.remove(&(audience, *id));
            }
            shown.extend(things.iter().map(|thing| ((audience, thing.key.id), thing.version)));
            Ok(things)
        })
    }

    /// Only if every line is still there that the index has read. Otherwise it reads the page again first.
    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let (found, _) = self.found(audience, Some(ids)).await?;
            let shown = self.shown();
            let is_same = |one: &&Found| shown.get(&(audience, one.id())) == Some(&one.version());
            Ok(found.iter().filter(is_same).map(Found::id).collect())
        })
    }
}

struct Memos(Library);

impl Memos {
    async fn rows(&self, audience: Audience, only: Option<&[Uuid]>) -> anyhow::Result<Vec<From>> {
        match self.0.wiki(audience).await? {
            Some(wiki) => Ok(wiki.memo_rows(only).await?),
            None => Ok(Vec::new()),
        }
    }
}

impl Source for Memos {
    fn name(&self) -> &'static str {
        MEMOS
    }

    /// They never change.
    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move {
            Ok(self.rows(audience, None).await?.into_iter().map(|memo| (memo.id, version_from([memo.id]))).collect())
        })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move { Ok(self.rows(audience, Some(ids)).await?.into_iter().map(memo).collect()) })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move { Ok(self.rows(audience, Some(ids)).await?.into_iter().map(|memo| memo.id).collect()) })
    }
}

fn memo(memo: From) -> Thing {
    let open = (!memo.private).then(|| OPEN.into());
    let outside = memo.outside.then(|| OUTSIDE.into());
    let quote = Part { name: Some("Said".into()), text: memo.quote.clone(), ..Part::default() };
    Thing {
        key: Key::new(MEMOS, memo.id),
        version: version_from([memo.id]),
        kind: "memo".into(),
        title: memo.text.clone(),
        within: memo.said_by_name.clone(),
        parts: if memo.quote.is_empty() { Vec::new() } else { vec![quote] },
        at: memo.said_at.map(jiff_sqlx::Timestamp::to_jiff),
        labels: open.into_iter().chain(outside).collect(),
        with: memo.said_by.into_iter().chain(memo.talk).collect(),
    }
}
