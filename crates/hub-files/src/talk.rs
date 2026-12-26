//! What people say about a file.

use std::collections::{HashMap, HashSet};

use futures::future::BoxFuture;
use hub_changes::Trash;
use hub_postgres::trash::Thrown;
use hub_protocol::{
    FileDetails, FileKind, Person,
    homes::{ALBUMS, FILES},
};
use hub_talk::{Books, Me, Subject, TalkError, Thing, say_again, talk, unsay_again};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, items},
};

impl From<FilesError> for TalkError {
    fn from(error: FilesError) -> Self {
        match error {
            FilesError::NotFound => Self::NotFound,
            FilesError::Talk(error) => error,
            FilesError::Homes(error) => Self::Homes(error),
            FilesError::Database(error) => Self::Database(error),
            other => Self::Subject(other.to_string()),
        }
    }
}

/// Comments about files. Files themselves have a trash that people see on the page Files.
impl Trash for Files {
    fn databases(&self, _: hub_changes::Viewer) -> BoxFuture<'_, anyhow::Result<Vec<PgPool>>> {
        Box::pin(async { Ok(vec![self.0.pool.clone()]) })
    }

    fn restore(&self, viewer: hub_changes::Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move { Ok(say_again(self, &Me::from(viewer), &thing).await?) })
    }

    fn delete(&self, viewer: hub_changes::Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move { Ok(unsay_again(self, &Me::from(viewer), &thing).await?) })
    }
}

impl Subject for Files {
    fn books(&self) -> &Books {
        &self.0.said
    }

    async fn thing(&self, me: &Me, id: Uuid) -> Result<Thing, TalkError> {
        let viewer = self.viewer(me.user, me.person, me.is_owner).await?;
        match self.item(&viewer, id).await {
            Ok(item) => Ok(Thing::Here { is_mine: item.uploaded_by == me.user }),
            Err(FilesError::NotFound) => {
                let (home, theirs) = self.where_away(id).await?;
                Ok(Thing::There { home, theirs })
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn seen_by(&self, things: &[Uuid]) -> Result<HashMap<Uuid, Vec<Uuid>>, TalkError> {
        let places: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
            "select ai.item, ai.album, $2 from album_items ai join items i on i.id = ai.item
             where ai.item = any($1) and i.trashed_at is null
             union all
             select si.item, si.set_id, s.area from set_items si join sets s on s.id = si.set_id
                 join items i on i.id = si.item
             where si.item = any($1) and i.trashed_at is null
             union all
             select up.item, up.place, $3 from (
                 with recursive up as (
                     select id as item, id as place, parent from items where id = any($1) and trashed_at is null
                     union select up.item, o.id, o.parent from items o join up on o.id = up.parent
                 ) select item, place from up
             ) up",
        )
        .bind(things)
        .bind(ALBUMS)
        .bind(FILES)
        .fetch_all(&self.0.pool)
        .await?;
        let areas: HashSet<&str> = places.iter().map(|(.., area)| area.as_str()).collect();
        let mut lent = HashMap::new();
        for area in areas {
            lent.insert(area.to_owned(), self.0.homes.who_sees(area).await?);
        }
        let mut seen: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for (item, place, area) in places {
            for home in lent[&area].get(&place.to_string()).into_iter().flatten() {
                let homes = seen.entry(item).or_default();
                if !homes.contains(home) {
                    homes.push(*home);
                }
            }
        }
        Ok(seen)
    }

    async fn here(&self, home: Uuid, theirs: Uuid) -> Result<Option<Uuid>, TalkError> {
        Ok(sqlx::query_scalar(
            "select i.id from items_elsewhere i join albums_elsewhere a on a.id = i.album
             where a.home = $1 and i.theirs = $2 limit 1",
        )
        .bind(home)
        .bind(theirs)
        .fetch_optional(&self.0.pool)
        .await?)
    }

    async fn name(&self, person: Uuid) -> Result<String, TalkError> {
        let person = self.0.home.person(person).await.map_err(FilesError::from)?;
        Ok(person.ok_or(TalkError::NotFound)?.name)
    }
}

impl Files {
    pub async fn details(&self, viewer: &Viewer, id: Uuid) -> Result<FileDetails> {
        let file = self.file(viewer, id).await?;
        let me = Me { user: viewer.user, person: viewer.person, is_owner: viewer.is_owner };
        let talk = talk(self, &me, id).await?;
        if file.home.is_some() {
            return Ok(FileDetails::only(file, talk));
        }
        let pool = &self.0.pool;
        let albums = sqlx::query_scalar("select album from album_items where item = $1").bind(id).fetch_all(pool);
        let parts = sqlx::query_as::<_, Item>(items!("where i.parent = $1 and i.kind = 'part' order by i.id"))
            .bind(id)
            .fetch_all(pool);
        let (albums, parts) = tokio::try_join!(albums, parts)?;
        let inside = match file.kind {
            FileKind::File | FileKind::Enclosed => self.enclosed_in(viewer, id).await?,
            _ => Vec::new(),
        };
        Ok(FileDetails {
            edited: self.edit_of(id).await?,
            tags: self.tags(viewer, id).await?,
            file,
            parts: parts.into_iter().map(|part| part.show(viewer)).collect(),
            inside,
            albums,
            talk,
        })
    }

    pub(crate) async fn person(&self, viewer: &Viewer) -> Result<Person> {
        self.0.home.person(viewer.person).await?.ok_or(FilesError::NotFound)
    }
}
