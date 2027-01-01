//! Makes files, photos, albums and folders part of the search for everything, with what is written in them, who is in
//! them and what they show. What is in a document is found on its own.
//!
//! Triggers say what has changed, see `0037_findable.sql`.

use std::{collections::HashMap, time::Duration};

use futures::future::BoxFuture;
use hub_index::{Audience, Key, OUTSIDE, Only, Part, Source, Thing};
use hub_protocol::homes::ALBUMS;
use jiff_sqlx::Timestamp;
use sqlx::{postgres::PgListener, types::Json};
use uuid::Uuid;

use crate::{Files, Result};

pub(crate) const NAME: &str = "files";
/// Where the triggers speak.
const CHANNEL: &str = "findable";
/// Comes before the id of a mark, see [`Source::send_mark`].
const MARK: &str = "mark";

/// What cameras and programs call their pictures. Nobody looks for that, and it says nothing.
const CAMERAS: [&str; 39] = [
    "burst",
    "capture",
    "clip",
    "copy",
    "dji",
    "dsc",
    "dscf",
    "dscn",
    "edited",
    "fb",
    "gopr",
    "gx",
    "image",
    "imag",
    "img",
    "live",
    "mov",
    "movie",
    "mp",
    "mvi",
    "original",
    "p",
    "pasted",
    "photo",
    "pic",
    "picture",
    "portrait",
    "pxl",
    "received",
    "sam",
    "screenshot",
    "signal",
    "snapchat",
    "vid",
    "video",
    "wa",
    "whatsapp",
    "at",
    "am",
];

/// Everything that is said about something that can be found. When this changes, it is read again.
///
/// Goes on with a condition on `f`. What it says must not depend on who asks: all of it is for one audience, so the name
/// of a private album is left out for a photo that everybody can see.
macro_rules! findable {
    ($what:literal, $rest:literal) => {
        concat!(
            "select ",
            $what,
            " from (
                 -- The number at the end is another one whenever `thing` says something else about the same row.
                 select f.*, hashtextextended(f::text, 1) as version from (
                 select i.id, i.audience, i.kind, i.name, i.mime, i.taken_at as at, i.blob, t.version as read,
                        nullif(i.location, '') as location,
                        case when i.kind = 'enclosed' then null else up.name end as folder,
                        case when i.kind = 'enclosed' then up.name end as document,
                        case when i.kind = 'enclosed' then up.mime end as document_mime,
                        e.pages, e.under, coalesce(e.about, nullif(i.about, '')) as about,
                        array(select g.name from tags g where g.item = i.id order by g.name) as people,
                        array(select a.name from album_items ai join albums a on a.id = ai.album
                              where ai.item = i.id and a.audience = i.audience order by a.name) as albums,
                        (select jsonb_agg(jsonb_build_array(c.id, c.name, c.text) order by c.id)
                         from comments c where c.item = i.id) as said,
                        coalesce(b.outside, false) as outside, null::uuid as home,
                        array(select g.person from tags g where g.item = i.id
                              union select a.id from album_items ai join albums a on a.id = ai.album
                              where ai.item = i.id and a.audience = i.audience
                              union select i.parent where i.parent is not null order by 1) as with_ids
                 from items i left join items up on up.id = i.parent left join blobs b on b.id = i.blob
                 left join enclosed e on e.item = i.id
                 left join texts t on t.source = i.blob
                 where i.trashed_at is null and i.kind <> 'part' and (i.stack is null or i.stack = i.id)
                   and not exists (select from items m where m.motion = i.id and m.trashed_at is null)
                 union all
                 select a.id, a.audience, 'album', a.name, '', a.created_at, null, null, null, null, null, null, null, null,
                        null, '{}', '{}', null, false, null, '{}'::uuid[]
                 from albums a
                 union all
                 select a.id, (select id from audiences where owner is null), 'album', a.name, '', null, null, null, null,
                        null, null, null, null, null, null, '{}', '{}', null, true, a.home, '{}'::uuid[]
                 from albums_elsewhere a where a.area = 'photos'
                 ) f
             ) f ",
            $rest
        )
    };
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    kind: String,
    name: String,
    mime: String,
    at: Option<Timestamp>,
    location: Option<String>,
    folder: Option<String>,
    document: Option<String>,
    document_mime: Option<String>,
    pages: Option<Vec<i32>>,
    under: Option<String>,
    about: Option<String>,
    people: Vec<String>,
    albums: Vec<String>,
    said: Option<Json<Vec<(Uuid, String, String)>>>,
    /// Somebody made it who does not live here.
    outside: bool,
    /// The home that shares it.
    home: Option<Uuid>,
    /// Who is in it, its albums, and the folder or the document that it is in.
    with_ids: Vec<Uuid>,
    version: i64,
}

impl Files {
    /// Tells the search whenever something can be found differently, for as long as the hub runs.
    pub(crate) async fn keep_findable(&self) {
        loop {
            match self.pass_on_what_changes().await {
                Err(sqlx::Error::PoolClosed) => return,
                Err(error) => tracing::debug!("Not listening for what can be found: {error}"),
                Ok(()) => {}
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Until the connection is lost.
    async fn pass_on_what_changes(&self) -> sqlx::Result<()> {
        let mut listener = PgListener::connect_with(&self.0.pool).await?;
        listener.eager_reconnect(false);
        listener.listen(CHANNEL).await?;
        // What happened before nobody knows.
        let owners: Vec<Option<Uuid>> =
            sqlx::query_scalar("select owner from audiences").fetch_all(&self.0.pool).await?;
        for owner in owners {
            self.0.index.look_again(NAME, owner.map_or(Audience::Home, Audience::Own));
        }
        while let Some(news) = listener.try_recv().await? {
            let (whose, ids) = news.payload().split_once(' ').unwrap_or((news.payload(), ""));
            if whose == MARK {
                if let Ok(mark) = ids.parse() {
                    self.0.index.arrived(mark);
                }
                continue;
            }
            let audience = whose.parse().map_or(Audience::Home, Audience::Own);
            match ids {
                "" => self.0.index.look_again(NAME, audience),
                ids => self.0.index.changed(NAME, audience, ids.split(',').filter_map(|id| id.parse().ok())),
            }
        }
        Ok(())
    }

    /// Whose files these are. `None` if there are none yet, and for a chat.
    async fn audience_for(&self, audience: Audience) -> Result<Option<Uuid>> {
        let owner = match audience {
            Audience::Home => None,
            Audience::Own(user) => Some(user),
        };
        Ok(sqlx::query_scalar("select id from audiences where owner is not distinct from $1")
            .bind(owner)
            .fetch_optional(&self.0.pool)
            .await?)
    }

    /// With what is written in them, or only with what they are called.
    async fn things(&self, audience: Uuid, ids: &[Uuid], with_text: bool) -> Result<Vec<Thing>> {
        let rows: Vec<Row> = sqlx::query_as(findable!("f.*", "where f.audience = $1 and f.id = any($2)"))
            .bind(audience)
            .bind(ids)
            .fetch_all(&self.0.pool)
            .await?;
        let pages: Vec<(Uuid, i32, Option<String>, String)> = sqlx::query_as(
            "select i.id, p.page, min(p.name), string_agg(p.text, '' order by p.part)
             from items i join text_parts p on p.source = i.blob where i.id = any($1)
             group by i.id, p.page order by i.id, p.page",
        )
        .bind(if with_text { ids } else { &[] })
        .fetch_all(&self.0.pool)
        .await?;
        let mut written: HashMap<Uuid, Vec<Part>> = HashMap::new();
        for (id, page, name, text) in pages {
            written.entry(id).or_default().push(Part { name, page: Some(page as u32), text, ..Part::default() });
        }
        let mut things = Vec::with_capacity(rows.len());
        for row in rows {
            let home = row.home.and_then(|home| self.home_of(home)).map(|home| home.name);
            let mut pages = written.remove(&row.id).unwrap_or_default();
            // Where there is only one, its number says nothing.
            if let [page] = &mut pages[..] {
                page.page = None;
            }
            things.push(thing(row, home, pages));
        }
        Ok(things)
    }
}

fn thing(row: Row, home: Option<String>, pages: Vec<Part>) -> Thing {
    let is_enclosed = row.document.is_some();
    let is_picture = row.kind == "photo" || is_enclosed && row.mime.starts_with("image/");
    let is_video = row.kind == "video" || is_enclosed && row.mime.starts_with("video/");
    let about = row.about.unwrap_or_default();
    let kind = match row.kind.as_str() {
        "enclosed" if is_picture => "picture",
        "enclosed" if is_video => "video",
        // A file like any other, only somewhere else.
        "enclosed" => "file",
        kind => kind,
    };
    // What somebody calls it. Without that, the title only says what kind of thing it is.
    let name = match kind {
        "picture" | "video" if is_enclosed && !about.is_empty() => Some(about.clone()),
        "picture" => None,
        "photo" | "video" if is_from_a_camera(&row.name) => None,
        _ => Some(row.name),
    };
    let only_words = name.is_none() && row.under.is_none();
    let title = name.unwrap_or_else(|| match kind {
        "photo" => "Photo".into(),
        "video" => "Video".into(),
        _ => "Image".into(),
    });
    let place = row.document.zip(row.document_mime).map(|(name, mime)| {
        let pages: Vec<u32> = row.pages.iter().flatten().map(|page| *page as u32).collect();
        let place = hub_reader::place(&name, &mime, &pages, row.under.as_deref());
        if place.is_empty() { name } else { format!("{name}, {place}") }
    });
    let mut within = row.albums;
    within.extend(place.into_iter().chain(row.folder).chain(home));
    let mut lines = vec![row.people.join(", "), row.location.unwrap_or_default(), row.under.unwrap_or_default()];
    // Of a picture in a document, that is the title.
    lines.insert(0, if is_enclosed { String::new() } else { about });
    lines.retain(|line| !line.is_empty());
    let mut parts = Vec::new();
    if only_words || !lines.is_empty() {
        parts.push(Part { only_words, text: lines.join("\n"), ..Part::default() });
    }
    parts.extend(pages.into_iter().filter(|page| !page.text.trim().is_empty()));
    let said = row.said.into_iter().flat_map(|said| said.0);
    parts.extend(said.map(|(id, name, text)| Part { name: Some(name), id: Some(id), text, ..Part::default() }));
    Thing {
        key: Key::new(NAME, row.id),
        version: row.version.cast_unsigned(),
        kind: kind.to_owned().into(),
        title,
        within: within.join(", "),
        parts,
        at: row.at.map(|at| at.to_jiff()),
        labels: row.outside.then(|| OUTSIDE.into()).into_iter().collect(),
        with: row.with_ids,
    }
}

/// Whether nobody has thought about this name.
fn is_from_a_camera(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let mut words = stem.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty());
    // Programs like to use numbers with letters in them.
    let is_number = stem.len() >= 16 && stem.chars().all(|c| c.is_ascii_hexdigit() || "-_ ()".contains(c));
    is_number || words.all(|word| CAMERAS.contains(&word.to_lowercase().as_str()))
}

impl Source for Files {
    fn name(&self) -> &'static str {
        NAME
    }

    fn kinds(&self) -> &'static [&'static str] {
        &["photo", "video", "file", "folder", "album"]
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move {
            let Some(audience) = self.audience_for(audience).await? else { return Ok(Vec::new()) };
            let all: Vec<(Uuid, i64)> = sqlx::query_as(findable!(
                "f.id, f.version",
                "where f.audience = $1 order by f.at desc nulls first, f.id"
            ))
            .bind(audience)
            .fetch_all(&self.0.pool)
            .await?;
            Ok(all.into_iter().map(|(id, version)| (id, version.cast_unsigned())).collect())
        })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let Some(audience) = self.audience_for(audience).await? else { return Ok(Vec::new()) };
            Ok(self.things(audience, ids, true).await?)
        })
    }

    fn name_them<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let Some(audience) = self.audience_for(audience).await? else { return Ok(Vec::new()) };
            Ok(self.things(audience, ids, false).await?)
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(audience) = self.audience_for(audience).await? else { return Ok(Vec::new()) };
            let there = sqlx::query_scalar(
                "select id from items where id = any($1) and audience = $2 and trashed_at is null
                 union all select id from albums where id = any($1) and audience = $2
                 union all select e.id from albums_elsewhere e join audiences a on a.owner is null
                     where e.id = any($1) and a.id = $2 and e.area = $3",
            )
            .bind(ids)
            .bind(audience)
            .bind(ALBUMS);
            Ok(there.fetch_all(&self.0.pool).await?)
        })
    }

    fn send_mark(&self, _audience: Audience, mark: Uuid) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            // It comes after everything that is written already.
            sqlx::query("select pg_notify($1, $2)")
                .bind(CHANNEL)
                .bind(format!("{MARK} {mark}"))
                .execute(&self.0.pool)
                .await?;
            Ok(true)
        })
    }

    fn mention<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(audience) = self.audience_for(audience).await? else { return Ok(Vec::new()) };
            let inside = sqlx::query_scalar(
                "select id from items where parent = any($1) and audience = $2 and trashed_at is null
                 union select i.id from album_items a join items i on i.id = a.item
                     where a.album = any($1) and i.audience = $2 and i.trashed_at is null",
            )
            .bind(ids)
            .bind(audience);
            Ok(inside.fetch_all(&self.0.pool).await?)
        })
    }

    fn inside<'a>(&'a self, shelf: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            // Whoever can reach the shelf of a contact finds the photos that it is in, on any shelf.
            let with_contacts = self.photos_with_contacts(shelf, ids).await?;
            let Some(audience) = self.audience_for(shelf).await? else { return Ok(with_contacts) };
            // What everybody sees does not say that it is in a private album.
            let inside = sqlx::query_scalar(
                "with recursive below as (
                     select id from items where parent = any($1) and audience = $2 and kind = 'folder'
                     union select i.id from items i join below b on i.parent = b.id where i.kind = 'folder')
                 select id from below
                 union all select i.id from albums a join album_items ai on ai.album = a.id join items i on i.id = ai.item
                     where a.id = any($1) and a.audience = $2 and i.audience <> $2",
            )
            .bind(ids)
            .bind(audience);
            let mut inside: Vec<Uuid> = inside.fetch_all(&self.0.pool).await?;
            inside.extend(with_contacts);
            Ok(inside)
        })
    }

    fn look_for<'a>(
        &'a self,
        audience: Audience,
        text: &'a str,
        only: &'a Only,
    ) -> BoxFuture<'a, anyhow::Result<Vec<(Uuid, f32)>>> {
        Box::pin(async move {
            if !only.is_for(&["photo", "video", "picture"]) {
                return Ok(Vec::new());
            }
            let Some(audience) = self.audience_for(audience).await? else { return Ok(Vec::new()) };
            Ok(self.shown(audience, text, only).await?)
        })
    }

    fn get_ready(&self) {
        self.0.eyes.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::is_from_a_camera;

    #[test]
    fn names_that_cameras_give() {
        for name in [
            "IMG_4211.jpg",
            "PXL_20260704_101500123.MP.jpg",
            "20261224_120000.jpg",
            "WhatsApp Image 2026-12-24 at 10.15.00.jpeg",
            "0f8fad5b-d9cb-469f-a165-70867728950e.jpg",
            "Screenshot 2026-12-24.png",
        ] {
            assert!(is_from_a_camera(name), "{name}");
        }
        for name in ["Emma on the beach.jpg", "Cat 1.jpg", "Nå.png", "Receipt dishwasher 2025.jpg"] {
            assert!(!is_from_a_camera(name), "{name}");
        }
    }
}
