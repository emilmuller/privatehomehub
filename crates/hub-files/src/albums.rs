use hub_changes::who_deletes_for;
use hub_index::Touch;
use hub_postgres::trash::{self, Unwanted};
use hub_protocol::{Album, Face, File, HubKey, NewAlbum, NewTag, Tag, Tagged, clean_name};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, PAGE, items},
};

/// What an album is called in the trash.
pub(crate) const ALBUM: &str = "album";

#[derive(sqlx::FromRow)]
struct AlbumRow {
    id: Uuid,
    audience: Uuid,
    name: String,
    count: i64,
    cover: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct TagRow {
    id: Uuid,
    person: Uuid,
    home: Option<String>,
    name: String,
    #[sqlx(flatten)]
    at: At,
    confirmed: bool,
}

/// Where somebody is in a photo, if it is known.
#[derive(sqlx::FromRow)]
pub(crate) struct At {
    face_x: Option<f32>,
    face_y: Option<f32>,
    face_w: Option<f32>,
    face_h: Option<f32>,
}

impl At {
    pub fn face(&self) -> Option<Face> {
        Some(Face { x: self.face_x?, y: self.face_y?, width: self.face_w?, height: self.face_h? })
    }
}

impl TagRow {
    fn show(self) -> Tag {
        let who = match self.home.and_then(|key| key.parse::<HubKey>().ok()) {
            Some(home) => Tagged::Elsewhere { home, person: self.person },
            None => Tagged::Person(self.person),
        };
        let tag = NewTag { who, name: self.name, face: self.at.face() };
        Tag { id: self.id, tag, confirmed: self.confirmed, seen_by: None }
    }
}

impl Files {
    pub async fn albums(&self, viewer: &Viewer) -> Result<Vec<Album>> {
        let rows: Vec<AlbumRow> = sqlx::query_as(
            "select a.id, a.audience, a.name, count(i.id) as count,
                    (array_agg(i.id order by i.id = coalesce(c.stack, c.id) desc nulls last, i.taken_at desc)
                        filter (where i.id is not null))[1] as cover
             from albums a left join items c on c.id = a.cover
             left join album_items ai on ai.album = a.id
             left join items i on i.id = ai.item and i.trashed_at is null and (i.stack is null or i.stack = i.id
                 or not exists (select from album_items best where best.album = a.id and best.item = i.stack))
             where a.audience = any($1) group by a.id order by max(i.taken_at) desc nulls first, a.id",
        )
        .bind(viewer.audiences())
        .fetch_all(&self.0.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| Album {
                id: row.id,
                home: None,
                space: viewer.space(row.audience),
                name: row.name,
                count: row.count as u64,
                cover: row.cover,
                front: None,
            })
            .collect())
    }

    pub async fn create_album(&self, viewer: &Viewer, album: NewAlbum) -> Result<Album> {
        let (name, audience) = (clean_name(&album.name)?, viewer.audience(album.space)?);
        let id: Uuid =
            sqlx::query_scalar("insert into albums (audience, name, created_by) values ($1, $2, $3) returning id")
                .bind(audience)
                .bind(&name)
                .bind(viewer.user)
                .fetch_one(&self.0.pool)
                .await?;
        viewer.touched(id, audience, Touch::Added);
        self.home_changed();
        Ok(Album { id, home: None, space: album.space, name, count: 0, cover: None, front: None })
    }

    pub(crate) async fn album_audience(&self, viewer: &Viewer, album: Uuid) -> Result<Uuid> {
        sqlx::query_scalar("select audience from albums where id = $1 and audience = any($2)")
            .bind(album)
            .bind(viewer.audiences())
            .fetch_optional(&self.0.pool)
            .await?
            .ok_or(FilesError::NotFound)
    }

    pub async fn rename_album(&self, viewer: &Viewer, album: Uuid, name: &str) -> Result<()> {
        let audience = self.album_audience(viewer, album).await?;
        sqlx::query("update albums set name = $2, named_by_hub = false where id = $1")
            .bind(album)
            .bind(clean_name(name)?)
            .execute(&self.0.pool)
            .await?;
        viewer.touched(album, audience, Touch::Changed);
        self.home_changed();
        Ok(())
    }

    /// Has a photo of the album stand for it.
    pub async fn choose_cover(&self, viewer: &Viewer, album: Uuid, item: Uuid) -> Result<()> {
        self.album_audience(viewer, album).await?;
        let changed = sqlx::query(
            "update albums set cover = $2, cover_by_hand = true
             where id = $1 and exists (select from album_items where album = $1 and item = $2)",
        )
        .bind(album)
        .bind(item)
        .execute(&self.0.pool)
        .await?;
        if changed.rows_affected() == 0 { Err(FilesError::NotFound) } else { Ok(()) }
    }

    /// Deletes the album. The photos stay. Returns the change that restores it. One of another home only disappears here,
    /// where it can be shown again.
    pub async fn delete_album(&self, viewer: &Viewer, album: Uuid) -> Result<Option<Uuid>> {
        let audience = match self.album_audience(viewer, album).await {
            Err(FilesError::NotFound) => return self.hide_album(album).await.map(|()| None),
            audience => audience?,
        };
        let mut tx = self.0.pool.begin().await?;
        let name: Option<String> =
            sqlx::query_scalar("select name from albums where id = $1").bind(album).fetch_optional(&mut *tx).await?;
        let name = name.ok_or(FilesError::NotFound)?;
        let by = who_deletes_for(viewer.person, viewer.space(audience)).at_once(&mut tx).await?;
        let unwanted = Unwanted { table: Some("albums"), id: album, kind: ALBUM, name: &name, about: &Value::Null };
        if !trash::throw_away(&mut tx, by, unwanted).await? {
            return Err(FilesError::NotFound);
        }
        tx.commit().await?;
        viewer.deleted(album, audience, (ALBUM, &name));
        self.show_deleted(viewer, audience);
        self.home_changed();
        Ok(Some(by.deed))
    }

    /// Restores an album with the photos that were in it, for everyone who saw it, also in other homes. False if it is not in
    /// the trash any more, or if they do not see any more what is where it was.
    pub async fn restore_album(&self, viewer: &Viewer, album: Uuid) -> Result<bool> {
        let mut tx = self.0.pool.begin().await?;
        let deleted = match trash::restore(&mut tx, album, viewer.person).await {
            Ok(Some(deleted)) => deleted,
            Ok(None) | Err(sqlx::Error::RowNotFound) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let audience: Uuid =
            sqlx::query_scalar("select audience from albums where id = $1").bind(album).fetch_one(&mut *tx).await?;
        if !viewer.audiences().contains(&audience) {
            return Ok(false);
        }
        tx.commit().await?;
        self.0.homes.share_again(&[album], deleted.at.to_jiff()).await?;
        viewer.touched(album, audience, Touch::Added);
        self.show_deleted(viewer, audience);
        self.home_changed();
        Ok(true)
    }

    /// Without photos that are nearly equal to a better one in it.
    pub async fn album(&self, viewer: &Viewer, album: Uuid, after: i64) -> Result<Vec<File>> {
        match self.items_of_album(viewer, album, after).await {
            Err(FilesError::NotFound) => self.album_elsewhere(album, after).await,
            items => Ok(items?.into_iter().map(|item| item.show(viewer)).collect()),
        }
    }

    pub(crate) async fn items_of_album(&self, viewer: &Viewer, album: Uuid, after: i64) -> Result<Vec<Item>> {
        self.album_audience(viewer, album).await?;
        Ok(sqlx::query_as(items!(
            "join album_items ai on ai.item = i.id where ai.album = $1 and i.trashed_at is null
               and (i.stack is null or i.stack = i.id
                    or not exists (select from album_items best where best.album = $1 and best.item = i.stack))
             order by i.taken_at, i.id limit $2 offset $3"
        ))
        .bind(album)
        .bind(PAGE)
        .bind(after.max(0))
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// Which of these are in the album already.
    pub async fn those_in_album(&self, viewer: &Viewer, album: Uuid, items: &[Uuid]) -> Result<Vec<Uuid>> {
        self.album_audience(viewer, album).await?;
        Ok(sqlx::query_scalar("select item from album_items where album = $1 and item = any($2)")
            .bind(album)
            .bind(items)
            .fetch_all(&self.0.pool)
            .await?)
    }

    pub async fn add_to_album(&self, viewer: &Viewer, album: Uuid, item: Uuid) -> Result<()> {
        let audience = self.album_audience(viewer, album).await;
        let item = self.item(viewer, item).await?;
        if item.kind == "folder" {
            return Err(FilesError::BadRequest("Albums can only contain photos and videos, not folders".into()));
        }
        if item.kind == "enclosed" {
            return Err(FilesError::BadRequest("This is part of a document. Copy it to Photos first".into()));
        }
        let audience = match audience {
            Err(FilesError::NotFound) => return self.add_to_album_elsewhere(viewer, album, &item).await,
            audience => audience?,
        };
        if item.audience != audience {
            // Quietly sharing a private photo would be the worst possible surprise.
            return Err(FilesError::BadRequest("Share the photo with everyone at home first".into()));
        }
        sqlx::query("delete from not_in_albums where album = $1 and item = $2")
            .bind(album)
            .bind(item.id)
            .execute(&self.0.pool)
            .await?;
        sqlx::query("insert into album_items (album, item) values ($1, $2) on conflict do nothing")
            .bind(album)
            .bind(item.id)
            .execute(&self.0.pool)
            .await?;
        viewer.touched(album, audience, Touch::Changed);
        Ok(())
    }

    pub async fn remove_from_album(&self, viewer: &Viewer, album: Uuid, item: Uuid) -> Result<()> {
        let audience = match self.album_audience(viewer, album).await {
            Err(FilesError::NotFound) => return self.remove_from_album_elsewhere(album, item).await,
            audience => audience?,
        };
        // The hub does not put it there again.
        sqlx::query(
            "with gone as (delete from album_items where album = $1 and item = $2 returning album, item)
             insert into not_in_albums (album, item) select album, item from gone on conflict do nothing",
        )
        .bind(album)
        .bind(item)
        .execute(&self.0.pool)
        .await?;
        viewer.touched(album, audience, Touch::Changed);
        Ok(())
    }

    pub async fn tags(&self, viewer: &Viewer, item: Uuid) -> Result<Vec<Tag>> {
        self.item(viewer, item).await?;
        let rows: Vec<TagRow> = sqlx::query_as("select * from tags where item = $1 order by face_x, created_at")
            .bind(item)
            .fetch_all(&self.0.pool)
            .await?;
        let mut tags: Vec<Tag> = rows.into_iter().map(TagRow::show).collect();
        tags.extend(self.contact_tags(viewer, item).await?);
        Ok(tags)
    }

    /// Tags somebody. Tagging the same person again moves the tag and confirms a guess.
    pub async fn add_tag(&self, viewer: &Viewer, item: Uuid, tag: NewTag) -> Result<Tag> {
        let photo = self.item(viewer, item).await?;
        let inside = |n: f32| (0.0..=1.0).contains(&n);
        if tag
            .face
            .is_some_and(|f| ![f.x, f.y, f.width, f.height, f.x + f.width, f.y + f.height].into_iter().all(inside))
        {
            return Err(FilesError::BadRequest("The face is outside the photo".into()));
        }
        let (person, home, name) = match tag.who {
            // Whoever tags somebody doesn't have to know whether they are at home.
            Tagged::Person(id) | Tagged::Contact(id) => match self.0.home.person(id).await? {
                Some(person) => (id, None, person.name),
                None => return self.tag_contact(viewer, &photo, id, tag.face).await,
            },
            Tagged::Elsewhere { home, person } => (person, Some(home), clean_name(&tag.name)?),
        };
        let row: TagRow = sqlx::query_as(
            "insert into tags (item, person, home, name, face_x, face_y, face_w, face_h, confirmed, tagged_by)
             values ($1, $2, $3, $4, $5, $6, $7, $8, true, $9)
             on conflict (item, person, home) do update set name = excluded.name, confirmed = true,
                 tagged_by = excluded.tagged_by, face_x = coalesce(excluded.face_x, tags.face_x),
                 face_y = coalesce(excluded.face_y, tags.face_y), face_w = coalesce(excluded.face_w, tags.face_w),
                 face_h = coalesce(excluded.face_h, tags.face_h)
             returning *",
        )
        .bind(item)
        .bind(person)
        .bind(home.map(|key| key.to_string()))
        .bind(name)
        .bind(tag.face.map(|f| f.x))
        .bind(tag.face.map(|f| f.y))
        .bind(tag.face.map(|f| f.width))
        .bind(tag.face.map(|f| f.height))
        .bind(viewer.user)
        .fetch_one(&self.0.pool)
        .await?;
        sqlx::query("delete from not_them where item = $1 and person = $2")
            .bind(item)
            .bind(person)
            .execute(&self.0.pool)
            .await?;
        self.0.new_faces.notify_one();
        Ok(row.show())
    }

    /// Also the answer to a wrong guess, which is not made again.
    pub async fn remove_tag(&self, viewer: &Viewer, item: Uuid, tag: Uuid) -> Result<()> {
        let photo = self.item(viewer, item).await?;
        if self.untag_contact(viewer, &photo, tag).await? {
            return Ok(());
        }
        sqlx::query(
            "with gone as (delete from tags where id = $1 and item = $2 returning item, person, home)
             insert into not_them (item, person) select item, person from gone where home is null
             on conflict do nothing",
        )
        .bind(tag)
        .bind(item)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    /// Photos and videos with somebody who lives here or with a contact, newest first.
    pub async fn photos_of(&self, viewer: &Viewer, who: Uuid, after: i64) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = any($2) and i.trashed_at is null
               and (exists (select from tags t where t.item = i.id and t.person = $1 and t.home is null)
                    or $5 and exists (select from contact_tags t where t.item = i.id and t.contact = $1))
             order by i.taken_at desc, i.id desc limit $3 offset $4"
        ))
        .bind(who)
        .bind(viewer.audiences())
        .bind(PAGE)
        .bind(after.max(0))
        .bind(self.sees_contact(viewer, who).await?)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }
}
