use std::ops::Range;

use hub_blobs::{BlobId, ByteStream};
use hub_protocol::{ChangeFile, Destination, File, FileKind, NewFolder, PreviewSize, Space, clean_name};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer};

/// How many files one reply holds at most.
pub(crate) const PAGE: i64 = 500;

#[derive(sqlx::FromRow)]
pub(crate) struct Item {
    pub id: Uuid,
    pub audience: Uuid,
    pub parent: Option<Uuid>,
    pub kind: String,
    pub name: String,
    pub mime: String,
    pub blob: Option<Vec<u8>>,
    pub len: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub taken_at: SqlTimestamp,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub has_preview: bool,
    pub uploaded_by: Uuid,
    pub added_at: SqlTimestamp,
    pub trashed_at: Option<SqlTimestamp>,
}

/// `select` for [`Item`], to be continued with a condition on `i`.
macro_rules! items {
    ($rest:literal) => {
        concat!(
            "select i.id, i.audience, i.parent, i.kind, i.name, i.mime, i.blob, b.len, i.width, i.height, i.taken_at,
                    i.latitude, i.longitude, i.uploaded_by, i.added_at, i.trashed_at,
                    exists (select from previews p where p.source = i.blob) as has_preview
             from items i left join blobs b on b.id = i.blob ",
            $rest
        )
    };
}
pub(crate) use items;

pub(crate) fn blob_id(bytes: &[u8]) -> Result<BlobId> {
    let bytes = bytes.try_into().map_err(|_| FilesError::Storage(hub_blobs::Error::BadId))?;
    Ok(BlobId::from_bytes(bytes))
}

pub(crate) fn kind_name(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Folder => "folder",
        FileKind::Photo => "photo",
        FileKind::Video => "video",
        FileKind::File => "file",
    }
}

impl Item {
    pub fn show(self, viewer: &Viewer) -> File {
        File {
            id: self.id,
            space: viewer.space(self.audience),
            parent: self.parent,
            kind: match self.kind.as_str() {
                "folder" => FileKind::Folder,
                "photo" => FileKind::Photo,
                "video" => FileKind::Video,
                _ => FileKind::File,
            },
            name: self.name,
            mime: self.mime,
            size: self.len.unwrap_or_default() as u64,
            width: self.width.map(|n| n as u32),
            height: self.height.map(|n| n as u32),
            taken_at: self.taken_at.to_jiff(),
            place: self.latitude.zip(self.longitude),
            has_preview: self.has_preview,
            uploaded_by: self.uploaded_by,
            added_at: self.added_at.to_jiff(),
            trashed_at: self.trashed_at.map(SqlTimestamp::to_jiff),
        }
    }
}

impl Files {
    pub(crate) async fn item(&self, viewer: &Viewer, id: Uuid) -> Result<Item> {
        sqlx::query_as(items!("where i.id = $1 and i.audience = any($2)"))
            .bind(id)
            .bind(viewer.audiences())
            .fetch_optional(&self.0.pool)
            .await?
            .ok_or(FilesError::NotFound)
    }

    pub async fn file(&self, viewer: &Viewer, id: Uuid) -> Result<File> {
        Ok(self.item(viewer, id).await?.show(viewer))
    }

    /// What is in a folder, folders first.
    pub async fn list(&self, viewer: &Viewer, space: Space, parent: Option<Uuid>, after: i64) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = $1 and i.parent is not distinct from $2 and i.trashed_at is null
             order by i.kind <> 'folder', lower(i.name), i.id limit $3 offset $4"
        ))
        .bind(viewer.audience(space))
        .bind(parent)
        .bind(PAGE)
        .bind(after.max(0))
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    /// Photos and videos, newest first. `before` is the last one of the previous page.
    pub async fn photos(
        &self,
        viewer: &Viewer,
        space: Option<Space>,
        before: Option<(Timestamp, Uuid)>,
    ) -> Result<Vec<File>> {
        let audiences = match space {
            Some(space) => vec![viewer.audience(space)],
            None => viewer.audiences().to_vec(),
        };
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = any($1) and i.kind in ('photo', 'video') and i.trashed_at is null
               and ($2::timestamptz is null or (i.taken_at, i.id) < ($2, $3))
             order by i.taken_at desc, i.id desc limit $4"
        ))
        .bind(audiences)
        .bind(before.map(|(time, _)| time.to_sqlx()))
        .bind(before.map(|(_, id)| id))
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    /// What was moved to the trash. Things inside a trashed folder are not listed on their own.
    pub async fn trash(&self, viewer: &Viewer) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.audience = any($1) and i.trashed_at is not null
               and not exists (select from items p where p.id = i.parent and p.trashed_at = i.trashed_at)
             order by i.trashed_at desc, i.id limit $2"
        ))
        .bind(viewer.audiences())
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    pub async fn create_folder(&self, viewer: &Viewer, folder: NewFolder) -> Result<File> {
        let name = clean_file_name(&folder.name)?;
        let audience = viewer.audience(folder.space);
        self.check_folder(audience, folder.parent).await?;
        let id: Uuid = sqlx::query_scalar(
            "insert into items (audience, parent, kind, name, uploaded_by) values ($1, $2, 'folder', $3, $4) returning id",
        )
        .bind(audience)
        .bind(folder.parent)
        .bind(name)
        .bind(viewer.user)
        .fetch_one(&self.0.pool)
        .await?;
        self.tell_home(viewer, id).await;
        self.file(viewer, id).await
    }

    /// Makes sure that things can be put into a folder.
    pub(crate) async fn check_folder(&self, audience: Uuid, folder: Option<Uuid>) -> Result<()> {
        let Some(folder) = folder else { return Ok(()) };
        let found: bool = sqlx::query_scalar(
            "select exists (select from items
             where id = $1 and audience = $2 and kind = 'folder' and trashed_at is null)",
        )
        .bind(folder)
        .bind(audience)
        .fetch_one(&self.0.pool)
        .await?;
        if found { Ok(()) } else { Err(FilesError::NotFound) }
    }

    pub async fn change(&self, viewer: &Viewer, id: Uuid, change: ChangeFile) -> Result<File> {
        let item = self.item(viewer, id).await?;
        if let Some(name) = change.name {
            sqlx::query("update items set name = $2 where id = $1")
                .bind(id)
                .bind(clean_file_name(&name)?)
                .execute(&self.0.pool)
                .await?;
        }
        if let Some(destination) = change.move_to {
            self.move_item(viewer, &item, destination).await?;
        }
        self.tell_home(viewer, id).await;
        self.file(viewer, id).await
    }

    async fn move_item(&self, viewer: &Viewer, item: &Item, to: Destination) -> Result<()> {
        let audience = viewer.audience(to.space);
        self.check_folder(audience, to.parent).await?;
        let inside: Vec<Item> = self.with_contents(item.id).await?;
        if inside.iter().any(|i| Some(i.id) == to.parent) {
            return Err(FilesError::BadRequest("A folder cannot be moved into itself".into()));
        }
        if audience == item.audience {
            sqlx::query("update items set parent = $2 where id = $1")
                .bind(item.id)
                .bind(to.parent)
                .execute(&self.0.pool)
                .await?;
            return Ok(());
        }
        if to.space == Space::Private && inside.iter().any(|i| i.uploaded_by != viewer.user) {
            return Err(FilesError::NotAllowed("Only the person who added something can take it away from the others"));
        }

        // The other audience has another key, so everything is sealed again first.
        for blob in inside.iter().filter_map(|i| i.blob.as_deref()) {
            self.copy_to_audience(blob, item.audience, audience).await?;
        }
        let mut tx = self.0.pool.begin().await?;
        for i in &inside {
            sqlx::query(
                "update items set audience = $2, parent = case when id = $3 then $4 else parent end,
                    blob = (select there.id from blobs here join blobs there on there.content = here.content
                            where here.id = items.blob and there.audience = $2)
                 where id = $1",
            )
            .bind(i.id)
            .bind(audience)
            .bind(item.id)
            .bind(to.parent)
            .execute(&mut *tx)
            .await?;
            sqlx::query("update blobs set keep_until = now() where id = (select blob from items where id = $1)")
                .bind(i.id)
                .execute(&mut *tx)
                .await?;
            // Albums belong to an audience too.
            sqlx::query("delete from album_items where item = $1").bind(i.id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        self.0.new_pictures.notify_one();
        for i in &inside {
            if to.space == Space::Private {
                self.forget_at_home(i.id).await;
            } else {
                self.tell_home(viewer, i.id).await;
            }
        }
        self.remove_unused_blobs().await
    }

    async fn copy_to_audience(&self, blob: &[u8], from: Uuid, to: Uuid) -> Result<()> {
        let kept = sqlx::query(
            "update blobs there set keep_until = now() + interval '1 day' from blobs here
             where here.id = $1 and there.content = here.content and there.audience = $2",
        )
        .bind(blob)
        .bind(to)
        .execute(&self.0.pool)
        .await?;
        if kept.rows_affected() > 0 {
            return Ok(());
        }
        let content = self.0.store.read(&blob_id(blob)?, &self.key(from).await?, 0..u64::MAX).await?;
        let stored = self.0.store.put(&self.key(to).await?, content).await?;
        let mut tx = self.0.pool.begin().await?;
        let added = add_blob(&mut tx, to, &stored).await?;
        sqlx::query("update blobs set keep_until = now() + interval '1 day' where id = $1")
            .bind(added.as_bytes())
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into preview_jobs (blob) select $1 where exists (select from previews where source = $2)
                     on conflict do nothing",
        )
        .bind(added.as_bytes())
        .bind(blob)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The item and everything below it.
    async fn with_contents(&self, id: Uuid) -> Result<Vec<Item>> {
        Ok(sqlx::query_as(items!(
            "where i.id in (with recursive tree as (
                 select $1::uuid as id union select c.id from items c join tree on c.parent = tree.id
             ) select id from tree)"
        ))
        .bind(id)
        .fetch_all(&self.0.pool)
        .await?)
    }

    pub async fn move_to_trash(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        self.item(viewer, id).await?;
        // Everything gets the same time, so that bringing it back does not bring back what was trashed earlier.
        sqlx::query(
            "with recursive tree as (
                 select $1::uuid as id union select c.id from items c join tree on c.parent = tree.id
             ) update items set trashed_at = now() where id in (select id from tree) and trashed_at is null",
        )
        .bind(id)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    pub async fn bring_back(&self, viewer: &Viewer, id: Uuid) -> Result<File> {
        let item = self.item(viewer, id).await?;
        let Some(trashed_at) = item.trashed_at else { return Ok(item.show(viewer)) };
        let parent = match self.check_folder(item.audience, item.parent).await {
            Ok(()) => item.parent,
            // Its folder is gone, so it goes to the top.
            Err(FilesError::NotFound) => None,
            Err(error) => return Err(error),
        };
        sqlx::query(
            "with recursive tree as (
                 select $1::uuid as id union select c.id from items c join tree on c.parent = tree.id
             ) update items set trashed_at = null, parent = case when id = $1 then $3 else parent end
               where id in (select id from tree) and trashed_at = $2",
        )
        .bind(id)
        .bind(trashed_at)
        .bind(parent)
        .execute(&self.0.pool)
        .await?;
        self.file(viewer, id).await
    }

    /// Deletes something in the trash for good, whatever restore points there are, because a person asked for it.
    pub async fn erase(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        let item = self.item(viewer, id).await?;
        if item.trashed_at.is_none() {
            return Err(FilesError::BadRequest("Move it to the trash first".into()));
        }
        let inside = self.with_contents(id).await?;
        if !viewer.is_owner && inside.iter().any(|i| i.uploaded_by != viewer.user) {
            return Err(FilesError::NotAllowed("Only the person who added something can delete it for good"));
        }
        sqlx::query("delete from items where id = $1").bind(id).execute(&self.0.pool).await?;
        for i in inside {
            self.forget_at_home(i.id).await;
        }
        self.remove_unused_blobs().await
    }

    /// Part of the content, and how long all of it is.
    pub async fn content(&self, viewer: &Viewer, id: Uuid, range: Range<u64>) -> Result<ByteStream> {
        let item = self.item(viewer, id).await?;
        let blob = blob_id(item.blob.as_deref().ok_or(FilesError::NotFound)?)?;
        Ok(self.0.store.read(&blob, &self.key(item.audience).await?, range).await?)
    }

    pub async fn preview(&self, viewer: &Viewer, id: Uuid, size: PreviewSize) -> Result<ByteStream> {
        let item = self.item(viewer, id).await?;
        let blob: Vec<u8> = sqlx::query_scalar("select blob from previews where source = $1 and size = $2")
            .bind(item.blob)
            .bind(preview_name(size))
            .fetch_optional(&self.0.pool)
            .await?
            .ok_or(FilesError::NotFound)?;
        Ok(self.0.store.read(&blob_id(&blob)?, &self.key(item.audience).await?, 0..u64::MAX).await?)
    }

    /// Gives a household file its row in the home database, so that everything can link to it. Never called for
    /// private files. A failure is only logged: the AI may have changed that database, and files must keep working.
    pub(crate) async fn tell_home(&self, viewer: &Viewer, id: Uuid) {
        let tell = || async {
            let item = self.item(viewer, id).await?;
            if viewer.space(item.audience) == Space::Private {
                return Ok(());
            }
            sqlx::query(
                "insert into entities (id, kind, name) values ($1, $2, $3)
                 on conflict (id) do update set name = excluded.name",
            )
            .bind(id)
            .bind(&item.kind)
            .bind(&item.name)
            .execute(&mut *self.0.home.connection().await?)
            .await?;
            Ok::<_, FilesError>(())
        };
        if let Err(error) = persist(tell).await {
            tracing::warn!("The home database did not take note of file {id}: {error}");
        }
    }

    pub(crate) async fn forget_at_home(&self, id: Uuid) {
        let forget = || async {
            let mut home = self.0.home.connection().await?;
            sqlx::query("delete from entities where id = $1").bind(id).execute(&mut *home).await?;
            Ok::<_, FilesError>(())
        };
        if let Err(error) = persist(forget).await {
            tracing::warn!("The home database still mentions file {id}: {error}");
        }
    }
}

/// Tries a few times, because making a restore point interrupts whoever is using the home database.
pub(crate) async fn persist<T, F: Future<Output = Result<T>> + Send>(attempt: impl Fn() -> F) -> Result<T> {
    for _ in 0..3 {
        if let Ok(done) = attempt().await {
            return Ok(done);
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    attempt().await
}

/// Notes a stored file and returns the one to use, which is an older one if two were stored at the same moment.
pub(crate) async fn add_blob(tx: &mut PgConnection, audience: Uuid, stored: &hub_blobs::Stored) -> Result<BlobId> {
    // Updating nothing still locks the row, so it cannot be tidied away before something refers to it.
    let id: Vec<u8> = sqlx::query_scalar(
        "insert into blobs (id, audience, content, len) values ($1, $2, $3, $4)
         on conflict (audience, content) do update set len = excluded.len returning id",
    )
    .bind(stored.id.as_bytes())
    .bind(audience)
    .bind(stored.content.as_bytes())
    .bind(stored.len as i64)
    .fetch_one(tx)
    .await?;
    blob_id(&id)
}

pub(crate) fn preview_name(size: PreviewSize) -> &'static str {
    match size {
        PreviewSize::Small => "small",
        PreviewSize::Large => "large",
    }
}

/// A name every system can store, because apps save files under it.
pub(crate) fn clean_file_name(name: &str) -> Result<String> {
    let name: String = name.chars().map(|c| if r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let name = clean_name(&name)?;
    if name.chars().all(|c| c == '.') {
        return Err(FilesError::BadRequest("The name needs a letter or a number".into()));
    }
    Ok(name)
}
