//! Photos and videos that people bring along from other services.
//!
//! Bringing them again must be harmless, because people get new exports, miss a part of one, or are interrupted. So the
//! hub remembers what each person brought, by content. Nothing is added twice, and what somebody deleted, moved or
//! changed here stays that way.

use bytes::Bytes;
use futures::Stream;
use hub_blobs::BlobId;
use hub_protocol::{Audience, History, NewUpload, UploadState, clean_name};
use jiff_sqlx::ToSqlx;
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{blob_id, clean_file_name},
};

/// As long as a comment, which is what a caption becomes.
const LONGEST_CAPTION: usize = 2000;

struct Brought {
    item: Uuid,
    complete: bool,
    albums: Vec<String>,
}

impl Files {
    async fn content_mark(&self, private: Uuid, content: BlobId) -> Result<[u8; 32]> {
        let key = blake3::derive_key("private-home-hub 2026 brought along", self.key(private).await?.as_bytes());
        Ok(*blake3::keyed_hash(&key, content.as_bytes()).as_bytes())
    }

    /// The answer to an upload from another service that has nothing new. Otherwise, the upload is prepared to go where
    /// it belongs.
    pub(crate) async fn brought_before(
        &self,
        viewer: &Viewer,
        new: &mut NewUpload,
        content: BlobId,
    ) -> Result<Option<UploadState>> {
        let Some(history) = &new.history else { return Ok(None) };
        if new.space != Audience::Private {
            // Sharing is a decision of its own.
            return Err(FilesError::BadRequest("Imported files have to be private at first".into()));
        }
        let private = viewer.audience(Audience::Private)?;
        let mark = self.content_mark(private, content).await?;
        let known: Option<(Option<Uuid>, bool, Vec<String>)> =
            sqlx::query_as("select item, complete, albums from brought where audience = $1 and mark = $2")
                .bind(private)
                .bind(mark.as_slice())
                .fetch_optional(&self.0.pool)
                .await?;
        let before = match known {
            Some((None, ..)) => return Ok(Some(UploadState::Deleted)),
            Some((Some(item), complete, albums)) => Some(Brought { item, complete, albums }),
            // It may have come here in another way, and may be for everyone already.
            None if history.part_of.is_none() => {
                let item: Option<Uuid> = sqlx::query_scalar(
                    "select i.id from items i join blobs b on b.id = i.blob
                     where b.content = $1 and i.audience = any($2) and i.kind in ('photo', 'video')
                       and i.trashed_at is null
                     order by i.audience <> $3, i.added_at limit 1",
                )
                .bind(content.as_bytes())
                .bind(viewer.audiences())
                .bind(private)
                .fetch_optional(&self.0.pool)
                .await?;
                item.map(|item| Brought { item, complete: false, albums: Vec::new() })
            }
            None => None,
        };
        if let Some(before) = before {
            let item = match self.item(viewer, before.item).await {
                Ok(item) if item.trashed_at.is_none() => item,
                // In the trash, or somebody else took it back for themselves.
                Ok(_) | Err(FilesError::NotFound) => return Ok(Some(UploadState::Deleted)),
                Err(error) => return Err(error),
            };
            let mut tx = self.0.pool.begin().await?;
            // What is for everyone by now is not the place for what somebody said about it elsewhere.
            let is_private = item.audience == private;
            if is_private && history.is_complete && !before.complete && history.part_of.is_none() {
                self.tell_about(&mut tx, viewer, item.id, history).await?;
            }
            let albums = if is_private { history.albums.as_slice() } else { &[] };
            let albums = put_into(&mut tx, viewer, item.id, albums, before.albums).await?;
            note(&mut tx, private, &mark, item.id, history.is_complete || before.complete, &albums).await?;
            tx.commit().await?;
            return Ok(Some(UploadState::Done(Box::new(self.file(viewer, item.id).await?))));
        }
        if let Some(photo) = history.part_of {
            let photo = self.item(viewer, photo).await?;
            if photo.trashed_at.is_some() || photo.uploaded_by != viewer.user {
                return Ok(Some(UploadState::Deleted));
            }
            if photo.kind != "photo" && photo.kind != "video" {
                return Err(FilesError::BadRequest("Only photos and videos have parts".into()));
            }
            new.space = viewer.space(photo.audience);
            new.parent = Some(photo.id);
        } else {
            // Photos find their place by themselves, and albums are for the rest.
            new.parent = None;
        }
        Ok(None)
    }

    /// Whether the same came along in another request that was quicker. Until `tx` ends, no other request can.
    pub(crate) async fn came_already(&self, tx: &mut PgConnection, viewer: &Viewer, new: &NewUpload) -> Result<bool> {
        if new.history.is_none() {
            return Ok(false);
        }
        let private = viewer.audience(Audience::Private)?;
        let mark = self.content_mark(private, blob_id(&new.content.0)?).await?;
        let lock = i64::from_le_bytes(std::array::from_fn(|at| mark[at]));
        sqlx::query("select pg_advisory_xact_lock($1)").bind(lock).execute(&mut *tx).await?;
        Ok(sqlx::query_scalar("select exists (select from brought where audience = $1 and mark = $2)")
            .bind(private)
            .bind(mark.as_slice())
            .fetch_one(tx)
            .await?)
    }

    /// Notes that somebody brought a new item, and what the other service knew about it.
    pub(crate) async fn remember(
        &self,
        tx: &mut PgConnection,
        viewer: &Viewer,
        new: &NewUpload,
        item: Uuid,
    ) -> Result<()> {
        let Some(history) = &new.history else { return Ok(()) };
        let private = viewer.audience(Audience::Private)?;
        let mark = self.content_mark(private, blob_id(&new.content.0)?).await?;
        let mut albums = Vec::new();
        if history.part_of.is_none() {
            self.tell_about(tx, viewer, item, history).await?;
            albums = put_into(tx, viewer, item, &history.albums, Vec::new()).await?;
        }
        note(tx, private, &mark, item, history.is_complete, &albums).await
    }

    /// Tags the people of this home that go by one of these names. Whoever was tagged and removed again stays removed.
    async fn tag_people(&self, tx: &mut PgConnection, viewer: &Viewer, item: Uuid, names: &[String]) -> Result<()> {
        if names.is_empty() {
            return Ok(());
        }
        let names: Vec<String> = names.iter().map(|name| name.trim().to_lowercase()).collect();
        for person in self.0.home.people().await?.iter().filter(|person| names.contains(&person.name.to_lowercase())) {
            sqlx::query(
                "insert into tags (item, person, name, confirmed, tagged_by) select $1, $2, $3, true, $4
                 where not exists (select from not_them where item = $1 and person = $2)
                 on conflict (item, person, home) do nothing",
            )
            .bind(item)
            .bind(person.id)
            .bind(&person.name)
            .bind(viewer.user)
            .execute(&mut *tx)
            .await?;
        }
        Ok(())
    }

    /// Brings a file from a service that the hub is connected to. The content is read before anybody knows whether the
    /// hub has it already. `None` if somebody deleted it here.
    pub async fn bring<E: std::fmt::Display>(
        &self,
        viewer: &Viewer,
        mut new: NewUpload,
        content: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<Option<Uuid>> {
        new.name = clean_file_name(&new.name)?;
        if new.history.is_none() || new.replaces.is_some() {
            return Err(FilesError::BadRequest("Only imported files can be added here".into()));
        }
        let (upload, name_there) = self.open_upload(viewer, new.clone()).await?;
        let brought = async {
            new.size = self.receive(viewer, upload, 0, content).await?;
            let path = self.0.store.upload_file(&name_there).await?;
            let read = move || {
                let mut hasher = blake3::Hasher::new();
                std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
                std::io::Result::Ok(*hasher.finalize().as_bytes())
            };
            let content = tokio::task::spawn_blocking(read).await?.map_err(hub_blobs::Error::Io)?;
            new.content = content.to_vec().into();
            if let Some(state) = self.brought_before(viewer, &mut new, BlobId::from_bytes(content)).await? {
                self.cancel_upload(viewer, upload).await?;
                return Ok(match state {
                    UploadState::Done(file) => Some(file.id),
                    _ => None,
                });
            }
            sqlx::query("update uploads set request = $2 where id = $1")
                .bind(upload)
                .bind(Json(new))
                .execute(&self.0.pool)
                .await?;
            Ok(Some(self.finish_upload(viewer, upload).await?.id))
        };
        let brought = brought.await;
        if brought.is_err() {
            // It begins again another time.
            let _ = self.cancel_upload(viewer, upload).await;
        }
        brought
    }

    /// Something changed about a photo in the service it came from. What did not change there says nothing, so that what
    /// somebody did here stays.
    pub async fn tell_more(&self, viewer: &Viewer, item: Uuid, before: &History, now: &History) -> Result<()> {
        let private = viewer.audience(Audience::Private)?;
        let item = self.item(viewer, item).await?;
        if item.audience != private || item.trashed_at.is_some() {
            return Ok(());
        }
        let news = History {
            taken_at: now.taken_at.filter(|_| now.taken_at != before.taken_at),
            place: now.place.filter(|_| now.place != before.place),
            caption: if now.caption == before.caption { String::new() } else { now.caption.clone() },
            loved: now.loved && !before.loved,
            people: now.people.iter().filter(|name| !before.people.contains(name)).cloned().collect(),
            ..History::default()
        };
        let mut tx = self.0.pool.begin().await?;
        self.tell_about(&mut tx, viewer, item.id, &news).await?;
        if before.loved && !now.loved {
            sqlx::query("delete from hearts where item = $1 and person = $2")
                .bind(item.id)
                .bind(viewer.person)
                .execute(&mut *tx)
                .await?;
        }
        let known: Option<(Vec<u8>, Vec<String>)> =
            sqlx::query_as("select mark, albums from brought where audience = $1 and item = $2 limit 1 for update")
                .bind(private)
                .bind(item.id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some((mark, albums)) = known {
            let albums = put_into(&mut tx, viewer, item.id, &now.albums, albums).await?;
            sqlx::query("update brought set albums = $3 where audience = $1 and mark = $2")
                .bind(private)
                .bind(mark)
                .bind(&albums)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.home_changed();
        Ok(())
    }

    async fn tell_about(&self, tx: &mut PgConnection, viewer: &Viewer, item: Uuid, history: &History) -> Result<()> {
        let place = history.place.filter(|(latitude, longitude)| latitude.abs() <= 90. && longitude.abs() <= 180.);
        sqlx::query(
            "update items set taken_at = coalesce($2, taken_at), latitude = coalesce($3, latitude),
                 longitude = coalesce($4, longitude) where id = $1",
        )
        .bind(item)
        .bind(history.taken_at.map(|time| time.to_sqlx()))
        .bind(place.map(|place| place.0))
        .bind(place.map(|place| place.1))
        .execute(&mut *tx)
        .await?;
        self.tag_people(tx, viewer, item, &history.people).await?;
        let caption: String = history.caption.trim().chars().take(LONGEST_CAPTION).collect();
        if caption.is_empty() && !history.loved {
            return Ok(());
        }
        let person = self.person(viewer).await?;
        if !caption.is_empty() {
            sqlx::query(
                "insert into comments (item, person, name, text, at) select id, $2, $3, $4, taken_at from items
                 where id = $1 and not exists (select from comments where item = $1 and person = $2 and text = $4)",
            )
            .bind(item)
            .bind(person.id)
            .bind(&person.name)
            .bind(&caption)
            .execute(&mut *tx)
            .await?;
        }
        if history.loved {
            sqlx::query("insert into hearts (item, person, name) values ($1, $2, $3) on conflict do nothing")
                .bind(item)
                .bind(person.id)
                .bind(&person.name)
                .execute(&mut *tx)
                .await?;
        }
        Ok(())
    }
}

/// Puts a photo into private albums it was not in before. Returns all it was ever put into.
async fn put_into(
    tx: &mut PgConnection,
    viewer: &Viewer,
    item: Uuid,
    albums: &[String],
    before: Vec<String>,
) -> Result<Vec<String>> {
    let private = viewer.audience(Audience::Private)?;
    let mut all = before;
    for name in albums {
        let Ok(name) = clean_name(&name.chars().take(60).collect::<String>()) else { continue };
        if all.contains(&name) {
            continue;
        }
        if let Some(album) = album_for(tx, viewer, private, &name).await? {
            sqlx::query("insert into album_items (album, item) values ($1, $2) on conflict do nothing")
                .bind(album)
                .bind(item)
                .execute(&mut *tx)
                .await?;
        }
        all.push(name);
    }
    Ok(all)
}

/// The album that has this name elsewhere. `None` if somebody deleted it here.
async fn album_for(tx: &mut PgConnection, viewer: &Viewer, private: Uuid, name: &str) -> Result<Option<Uuid>> {
    // Several photos of a new album arrive at once.
    sqlx::query("select pg_advisory_xact_lock(hashtextextended($1::text || $2, 0))")
        .bind(private)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    let known: Option<Option<Uuid>> =
        sqlx::query_scalar("select album from brought_albums where audience = $1 and name = $2")
            .bind(private)
            .bind(name)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(album) = known {
        return Ok(album);
    }
    let there: Option<Uuid> =
        sqlx::query_scalar("select id from albums where audience = $1 and name = $2 order by created_at limit 1")
            .bind(private)
            .bind(name)
            .fetch_optional(&mut *tx)
            .await?;
    let album = match there {
        Some(album) => album,
        None => {
            sqlx::query_scalar("insert into albums (audience, name, created_by) values ($1, $2, $3) returning id")
                .bind(private)
                .bind(name)
                .bind(viewer.user)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    sqlx::query("insert into brought_albums (audience, name, album) values ($1, $2, $3)")
        .bind(private)
        .bind(name)
        .bind(album)
        .execute(tx)
        .await?;
    Ok(Some(album))
}

async fn note(
    tx: &mut PgConnection,
    private: Uuid,
    mark: &[u8; 32],
    item: Uuid,
    complete: bool,
    albums: &[String],
) -> Result<()> {
    sqlx::query(
        "insert into brought (audience, mark, item, complete, albums) values ($1, $2, $3, $4, $5)
         on conflict (audience, mark) do update set item = $3, complete = $4, albums = $5",
    )
    .bind(private)
    .bind(mark.as_slice())
    .bind(item)
    .bind(complete)
    .bind(albums)
    .execute(tx)
    .await?;
    Ok(())
}
