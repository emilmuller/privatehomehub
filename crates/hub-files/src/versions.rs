//! What a file held before it got new content, whether a person or a program saved it or a newer version of a document
//! came in.

use hub_blobs::BlobId;
use hub_index::Touch;
use hub_protocol::{File, FileVersion};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, blob_id},
};

/// Programs that save every minute leave one version in this time.
const EVERY: &str = "1 hour";
/// What they leave is deleted after that.
const KEPT_FOR: &str = "30 days";

/// Why something gets new content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Replaced {
    /// Somebody saved it, or a program did.
    Saved,
    /// Something else takes its place, so what it held is worth as much as before.
    For,
}

/// Keeps what a file holds now, before it gets `new`. Returns the version, unless there is nothing to keep.
pub(crate) async fn keep_version(
    tx: &mut PgConnection,
    item: Uuid,
    new: BlobId,
    why: Replaced,
) -> Result<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "insert into items (audience, parent, kind, name, mime, blob, width, height, seconds, taken_at, latitude,
                            longitude, uploaded_by, live_name, motion_at, motion_len, edited_at, replaced_at, stays)
         select i.audience, i.id, 'part', i.name, i.mime, i.blob, i.width, i.height, i.seconds, i.taken_at, i.latitude,
                i.longitude, i.uploaded_by, i.live_name, i.motion_at, i.motion_len, i.edited_at, now(), $3
         from items i join blobs b on b.id = i.blob
         where i.id = $1 and b.len > 0 and i.blob <> $2 and ($3 or not exists (
             select from items v where v.parent = i.id and v.replaced_at > now() - $4::interval))
         returning id",
    )
    .bind(item)
    .bind(new.as_bytes())
    .bind(why == Replaced::For)
    .bind(EVERY)
    .fetch_optional(tx)
    .await?)
}

/// Gives a file what another item of the same people holds. When and where a photo was taken does not change with it.
async fn take_content(tx: &mut PgConnection, item: Uuid, of: Uuid) -> Result<()> {
    sqlx::query(
        "update items i set mime = o.mime, blob = o.blob, width = o.width, height = o.height, seconds = o.seconds,
             taken_at = case when i.kind in ('photo', 'video') then i.taken_at else o.taken_at end,
             live_name = o.live_name, motion_at = o.motion_at, motion_len = o.motion_len, edited_at = now()
         from items o where i.id = $1 and o.id = $2 and o.audience = i.audience",
    )
    .bind(item)
    .bind(of)
    .execute(tx)
    .await?;
    Ok(())
}

impl Files {
    /// What it held before, the newest first.
    pub(crate) async fn versions(&self, viewer: &Viewer, id: Uuid) -> Result<Vec<FileVersion>> {
        let versions: Vec<(Uuid, i64, SqlTimestamp)> = sqlx::query_as(
            "select v.id, b.len, v.replaced_at from items v join blobs b on b.id = v.blob
             where v.parent = $1 and v.audience = any($2) and v.replaced_at is not null order by v.replaced_at desc, v.id",
        )
        .bind(id)
        .bind(viewer.audiences())
        .fetch_all(&self.0.pool)
        .await?;
        let version = |(id, size, until): (Uuid, i64, SqlTimestamp)| FileVersion {
            id,
            size: size as u64,
            until: until.to_jiff(),
        };
        Ok(versions.into_iter().map(version).collect())
    }

    /// Gives a file what it held before. What it holds now is a version then, so this can be undone in the same way.
    pub async fn restore_version(&self, viewer: &Viewer, id: Uuid, version: Uuid) -> Result<File> {
        let item = self.own_item(viewer, id).await?;
        let mut tx = self.0.pool.begin().await?;
        let blob: Option<Vec<u8>> = sqlx::query_scalar(
            "select v.blob from items v join items i on i.id = v.parent
             where v.id = $1 and i.id = $2 and i.trashed_at is null and v.replaced_at is not null for update of i",
        )
        .bind(version)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let blob = blob.ok_or(FilesError::NotFound)?;
        keep_version(&mut tx, id, blob_id(&blob)?, Replaced::For).await?;
        take_content(&mut tx, id, version).await?;
        // It is what the file holds now.
        sqlx::query("delete from items where id = $1").bind(version).execute(&mut *tx).await?;
        tx.commit().await?;
        self.has_new_content(viewer, &item);
        self.file(viewer, id).await
    }

    fn has_new_content(&self, viewer: &Viewer, item: &Item) {
        viewer.touched(item.id, item.audience, Touch::Changed);
        self.0.new_documents.notify_one();
        self.0.new_pictures.notify_one();
        self.home_changed();
    }

    /// Whether two files hold exactly the same.
    pub async fn are_the_same(&self, viewer: &Viewer, one: Uuid, other: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select count(distinct b.content) = 1 and count(*) = 2 from items i join blobs b on b.id = i.blob
             where i.id = any($1) and i.audience = any($2)",
        )
        .bind([one, other])
        .bind(viewer.audiences())
        .fetch_one(&self.0.pool)
        .await?)
    }

    /// A file turns out to be a newer version of one that is there, or the same once more. The older one keeps its name and
    /// its place, everything that refers to it stays right, and what it held is a version of it. The new one goes to the
    /// trash, and whoever looks for it finds the older one. Returns that, with the version that it left.
    ///
    /// Both have to be for the same people, unless they hold the same.
    pub async fn become_version(&self, viewer: &Viewer, new: Uuid, old: Uuid) -> Result<(File, Option<Uuid>)> {
        let (new, old) = (self.own_item(viewer, new).await?, self.own_item(viewer, old).await?);
        let is_file =
            |item: &Item| matches!(item.kind.as_str(), "file" | "photo" | "video") && item.trashed_at.is_none();
        if new.id == old.id || !is_file(&new) || !is_file(&old) {
            return Err(FilesError::BadRequest("Only one file can be a newer version of another".into()));
        }
        let is_same = self.are_the_same(viewer, new.id, old.id).await?;
        if !is_same && new.mime != old.mime {
            return Err(FilesError::BadRequest("A newer version has to be the same kind of file".into()));
        }
        if !is_same && new.audience != old.audience {
            return Err(FilesError::BadRequest("Both files have to be visible to the same people".into()));
        }
        let mut tx = self.0.pool.begin().await?;
        let there: Vec<Uuid> =
            sqlx::query_scalar("select id from items where id = any($1) and trashed_at is null order by id for update")
                .bind([new.id, old.id])
                .fetch_all(&mut *tx)
                .await?;
        if there.len() < 2 {
            return Err(FilesError::Conflict);
        }
        let mut version = None;
        if !is_same {
            let blob = blob_id(new.blob.as_deref().ok_or(FilesError::NotFound)?)?;
            version = keep_version(&mut tx, old.id, blob, Replaced::For).await?;
            take_content(&mut tx, old.id, new.id).await?;
        }
        // Whatever became the new one before is the older one now as well.
        sqlx::query(
            "update items set became = $2, was_same = case when id = $1 then $3 else was_same end
             where id = $1 or became = $1",
        )
        .bind(new.id)
        .bind(old.id)
        .bind(is_same)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.move_to_trash_as_part(viewer, new.id).await?;
        if !is_same {
            self.has_new_content(viewer, &old);
        }
        Ok((self.file(viewer, old.id).await?, version))
    }

    /// Makes two files of them again. `version` is what the older one gets back.
    pub async fn part_again(&self, viewer: &Viewer, new: Uuid, old: Uuid, version: Option<Uuid>) -> Result<File> {
        if let Some(version) = version {
            self.restore_version(viewer, old, version).await?;
            // The new one has it.
            sqlx::query(
                "delete from items v using items n where v.parent = $1 and v.replaced_at is not null and n.id = $2
                   and v.blob = n.blob",
            )
            .bind(old)
            .bind(new)
            .execute(&self.0.pool)
            .await?;
        }
        self.bring_back(viewer, new).await
    }

    /// The file that this one became, for as long as it is in the trash.
    pub(crate) async fn became(&self, viewer: &Viewer, id: Uuid) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "select o.id from items i join items o on o.id = i.became
             where i.id = $1 and i.trashed_at is not null and o.trashed_at is null and o.audience = any($2)",
        )
        .bind(id)
        .bind(viewer.audiences())
        .fetch_optional(&self.0.pool)
        .await?)
    }

    /// What all of these, and everything in them, held before.
    pub(crate) async fn versions_in(&self, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "with recursive tree as (
                 select unnest($1::uuid[]) as id union select c.id from items c join tree on c.parent = tree.id
             ) select id from items join tree using (id) where replaced_at is not null",
        )
        .bind(ids)
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// Deletes what programs left when they saved.
    pub(crate) async fn forget_versions(&self) -> Result<()> {
        sqlx::query("delete from items where not stays and replaced_at < now() - $1::interval")
            .bind(KEPT_FOR)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }
}
