use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
};

use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt, stream};
use hub_blobs::BlobId;
use hub_index::Touch;
use hub_protocol::{
    Audience, Destination, File, FileKind, Kept, NewUpload, Replaces, SameName, UploadState, free_name,
};
use jiff_sqlx::ToSqlx;
use parking_lot::Mutex;
use sqlx::{PgConnection, types::Json};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{add_blob, blob_id, clean_file_name, kind_name},
    previews::PDF,
    unsorted,
    versions::{Replaced, keep_version},
};

/// The uploads that a request is working on right now.
#[derive(Default)]
pub(crate) struct InUse {
    /// Each with whoever asks for it in the meantime.
    uploads: Mutex<HashMap<Uuid, Arc<Notify>>>,
    /// One of them is free again.
    freed: Notify,
}

impl InUse {
    pub(crate) fn ids(&self) -> Vec<Uuid> {
        self.uploads.lock().keys().copied().collect()
    }

    /// Nobody else works on this upload until the answer is dropped. An app that lost the connection or was closed goes on
    /// with a new request, while the hub may still be at the last one. What the app said there counts, so this waits until
    /// it is done.
    async fn reserve(&self, upload: Uuid) -> Reserved<'_> {
        loop {
            let freed = self.freed.notified();
            match self.uploads.lock().entry(upload) {
                Entry::Vacant(free) => {
                    let wanted = free.insert(Arc::default()).clone();
                    return Reserved { all: self, upload, wanted };
                }
                Entry::Occupied(taken) => taken.get().notify_one(),
            }
            freed.await;
        }
    }
}

struct Reserved<'a> {
    all: &'a InUse,
    upload: Uuid,
    /// Another request waits for it.
    wanted: Arc<Notify>,
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.all.uploads.lock().remove(&self.upload);
        self.all.freed.notify_waiters();
    }
}

impl Files {
    pub async fn begin_upload(&self, viewer: &Viewer, mut new: NewUpload) -> Result<UploadState> {
        new.name = clean_file_name(&new.name)?;
        if new.history.is_none() && self.goes_elsewhere(&new).await? {
            let (id, _) = self.open_upload(viewer, new).await?;
            return Ok(UploadState::Send { upload: id, offset: 0 });
        }
        if new.history.is_some() && new.replaces.is_some() {
            return Err(FilesError::BadRequest("Imported files can't replace existing ones".into()));
        }
        self.settle_name(viewer, &mut new).await?;
        if let Some(replaces) = &new.replaces {
            let mut tx = self.0.pool.begin().await?;
            unchanged(&mut tx, viewer.audience(new.space)?, replaces).await?;
        }
        let content =
            blob_id(&new.content.0).map_err(|_| FilesError::BadRequest("The checksum doesn't match".into()))?;
        if let Some(answer) = self.brought_before(viewer, &mut new, content).await? {
            return Ok(answer);
        }
        let audience = viewer.audience(new.space)?;
        if new.history.is_none() && new.replaces.is_none() {
            self.check_folder(audience, new.parent).await?;
        }

        let known: Option<Vec<u8>> = sqlx::query_scalar("select id from blobs where audience = $1 and content = $2")
            .bind(audience)
            .bind(content.as_bytes())
            .fetch_optional(&self.0.pool)
            .await?;
        if let Some(blob) = known
            && let Some(file) = self.add_again(viewer, &new, &blob).await?
        {
            return Ok(UploadState::Done(Box::new(file)));
        }

        let (id, _) = self.open_upload(viewer, new).await?;
        Ok(UploadState::Send { upload: id, offset: 0 })
    }

    /// Works out what [`SameName`] means for what is in the folder now.
    pub(crate) async fn settle_name(&self, viewer: &Viewer, new: &mut NewUpload) -> Result<()> {
        if new.same_name == SameName::Both || new.replaces.is_some() || new.history.is_some() {
            return Ok(());
        }
        let audience = viewer.audience(new.space)?;
        if new.same_name == SameName::Replace {
            let there: Option<(Uuid, Vec<u8>)> = sqlx::query_as(
                "select i.id, b.content from items i join blobs b on b.id = i.blob
                 where i.audience = $1 and i.parent is not distinct from $2 and lower(i.name) = $3
                   and i.trashed_at is null and i.kind in ('file', 'photo', 'video')
                 order by i.added_at desc, i.id desc limit 1",
            )
            .bind(audience)
            .bind(new.parent)
            .bind(new.name.to_lowercase())
            .fetch_optional(&self.0.pool)
            .await?;
            if let Some((file, content)) = there {
                new.replaces = Some(Replaces { file, content: content.into() });
                return Ok(());
            }
        }
        let taken = self.names_in(audience, new.parent).await?;
        new.name = free_name(&new.name, false, |name| taken.contains(&name.to_lowercase()));
        Ok(())
    }

    /// Adds a file that the hub has got from somewhere else than an app.
    pub async fn add(
        &self,
        viewer: &Viewer,
        to: Destination,
        name: String,
        mime: String,
        content: impl Into<Bytes>,
    ) -> Result<File> {
        self.add_here(viewer, to, name, mime, content.into(), false).await
    }

    /// Keeps a document that came in some other way than as an upload, such as with an email, in a chat or from a
    /// website. This is the one way to do that, whoever finds it worth keeping: what they see among the files already is
    /// not added again, and the assistant puts away what is new. Only they see it until somebody shares it.
    pub async fn keep(&self, viewer: &Viewer, name: String, mime: String, content: impl Into<Bytes>) -> Result<Kept> {
        self.keep_at(viewer, Destination { space: Audience::Private, parent: None }, name, mime, content).await
    }

    /// The same for what is `at` a folder until then.
    pub async fn keep_at(
        &self,
        viewer: &Viewer,
        at: Destination,
        name: String,
        mime: String,
        content: impl Into<Bytes>,
    ) -> Result<Kept> {
        let content = content.into();
        if let Some(file) = self.with_content(viewer, blake3::hash(&content).as_bytes()).await? {
            return Ok(Kept { file, was_there: true });
        }
        let file = self.add_here(viewer, at, name, mime, content, true).await?;
        Ok(Kept { file, was_there: false })
    }

    async fn add_here(
        &self,
        viewer: &Viewer,
        to: Destination,
        name: String,
        mime: String,
        content: Bytes,
        unsorted: bool,
    ) -> Result<File> {
        let new = NewUpload {
            space: to.space,
            parent: to.parent,
            name,
            mime,
            size: content.len() as u64,
            content: hub_protocol::Bytes(blake3::hash(&content).as_bytes().to_vec()),
            modified_at: None,
            replaces: None,
            history: None,
            unsorted,
            same_name: SameName::Both,
        };
        match self.begin_upload(viewer, new).await? {
            UploadState::Send { upload, offset } => {
                let rest = content.slice(offset as usize..);
                self.receive(viewer, upload, offset, stream::iter([Ok::<_, std::io::Error>(rest)])).await?;
                self.finish_upload(viewer, upload).await
            }
            UploadState::Done(file) => Ok(*file),
            UploadState::Deleted => Err(FilesError::NotFound),
        }
    }

    /// Makes room for a file that is on its way. Returns the upload and what the storage calls it.
    pub(crate) async fn open_upload(&self, viewer: &Viewer, new: NewUpload) -> Result<(Uuid, String)> {
        let id = Uuid::now_v7();
        let name_there = self.0.store.begin_upload().await?;
        sqlx::query("insert into uploads (id, name_there, user_id, request) values ($1, $2, $3, $4)")
            .bind(id)
            .bind(&name_there)
            .bind(viewer.user)
            .bind(Json(new))
            .execute(&self.0.pool)
            .await?;
        Ok((id, name_there))
    }

    /// Adds content the space already has. `None` if it vanished in the meantime or is unlike the original. Only the content
    /// is the same: what kind of file it is and when somebody changed it is up to the new one, as for any other file.
    async fn add_again(&self, viewer: &Viewer, new: &NewUpload, blob: &[u8]) -> Result<Option<File>> {
        if let Some(replaces) = &new.replaces {
            return self.replace_again(viewer, new, replaces, blob).await;
        }
        let is_part = new.history.as_ref().is_some_and(|history| history.part_of.is_some());
        let mut tx = self.0.pool.begin().await?;
        if self.came_already(&mut tx, viewer, new).await? {
            tx.rollback().await?;
            return self.one_that_came(viewer, new).await.map(Some);
        }
        let (kind, mime) = hub_media::kind(&new.mime, &new.name);
        let id: Option<Uuid> = sqlx::query_scalar(
            "insert into items (audience, parent, kind, name, mime, blob, width, height, seconds, taken_at, latitude,
                                longitude, uploaded_by, live_name, motion_at, motion_len)
             select audience, $2, $5, $3, $6, blob, width, height, seconds,
                    case when $5 = 'file' then coalesce($7, now()) else taken_at end, latitude, longitude, $4,
                    live_name, motion_at, motion_len
             from items where blob = $1 and kind <> 'enclosed' order by added_at limit 1 returning id",
        )
        .bind(blob)
        .bind(new.parent)
        .bind(&new.name)
        .bind(viewer.user)
        .bind(kind_name(if is_part { FileKind::Part } else { kind }))
        .bind(mime)
        .bind(new.modified_at.map(|time| time.to_sqlx()))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(id) = id else { return Ok(None) };
        if !is_part {
            // Parts have no previews.
            sqlx::query(
                "insert into preview_jobs (blob) select blob from items
                 where id = $1 and (kind in ('photo', 'video') or mime = $2)
                     and not exists (select from previews where source = blob) on conflict do nothing",
            )
            .bind(id)
            .bind(PDF)
            .execute(&mut *tx)
            .await?;
        }
        self.remember(&mut tx, viewer, new, id).await?;
        if new.unsorted {
            unsorted::mark(&mut tx, id, viewer.user).await?;
        }
        tx.commit().await?;
        if new.unsorted {
            self.0.new_unsorted.notify_one();
        }
        self.0.new_pictures.notify_one();
        self.home_changed();
        self.file(viewer, id).await.map(Some)
    }

    /// Gives a file content that another one in the space has already.
    async fn replace_again(
        &self,
        viewer: &Viewer,
        new: &NewUpload,
        replaces: &Replaces,
        blob: &[u8],
    ) -> Result<Option<File>> {
        let mut tx = self.0.pool.begin().await?;
        let now = unchanged(&mut tx, viewer.audience(new.space)?, replaces).await?;
        let (kind, mime) = hub_media::kind(&new.mime, &now.name);
        keep_version(&mut tx, replaces.file, blob_id(blob)?, why(new)).await?;
        let changed = sqlx::query(
            "update items i set kind = $3, mime = $4, blob = o.blob, width = o.width, height = o.height,
                 seconds = o.seconds,
                 taken_at = case when $3 in ('photo', 'video') then o.taken_at else coalesce($5, now()) end,
                 latitude = o.latitude, longitude = o.longitude,
                 live_name = o.live_name, motion_at = o.motion_at, motion_len = o.motion_len,
                 edited_at = coalesce($5, now())
             from (select * from items where blob = $2 and kind <> 'enclosed' order by added_at limit 1) o where i.id = $1",
        )
        .bind(replaces.file)
        .bind(blob)
        .bind(kind_name(kind))
        .bind(mime)
        .bind(new.modified_at.map(|time| time.to_sqlx()))
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            return Ok(None);
        }
        tx.commit().await?;
        self.0.new_documents.notify_one();
        self.home_changed();
        self.file(viewer, replaces.file).await.map(Some)
    }

    /// What another request added while this one was on its way.
    async fn one_that_came(&self, viewer: &Viewer, new: &NewUpload) -> Result<File> {
        match self.brought_before(viewer, &mut new.clone(), blob_id(&new.content.0)?).await? {
            Some(UploadState::Done(file)) => Ok(*file),
            _ => Err(FilesError::NotFound),
        }
    }

    async fn upload(&self, viewer: &Viewer, id: Uuid) -> Result<(String, NewUpload)> {
        let (name, Json(request)) =
            sqlx::query_as("select name_there, request from uploads where id = $1 and user_id = $2")
                .bind(id)
                .bind(viewer.user)
                .fetch_optional(&self.0.pool)
                .await?
                .ok_or(FilesError::NotFound)?;
        Ok((name, request))
    }

    /// How much has arrived.
    pub async fn upload_offset(&self, viewer: &Viewer, id: Uuid) -> Result<u64> {
        let _reserved = self.0.uploads.reserve(id).await;
        let (name, _) = self.upload(viewer, id).await?;
        Ok(self.0.store.upload_len(&name).await?)
    }

    /// Takes in the next piece and says how much has arrived.
    pub async fn receive<E: std::fmt::Display>(
        &self,
        viewer: &Viewer,
        id: Uuid,
        offset: u64,
        content: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<u64> {
        let reserved = self.0.uploads.reserve(id).await;
        let (name, request) = self.upload(viewer, id).await?;
        let mut left = request.size.saturating_sub(offset);
        let content =
            content.map_err(|e| hub_blobs::Error::Io(std::io::Error::other(e.to_string()))).and_then(|bytes| {
                // Nobody gets to fill the disk by sending more than announced.
                let fits = left.checked_sub(bytes.len() as u64);
                left = fits.unwrap_or_default();
                let result = match fits {
                    Some(_) => Ok(bytes),
                    None => Err(hub_blobs::Error::Io(std::io::Error::other("more was sent than announced"))),
                };
                std::future::ready(result)
            });
        // Whoever asks for the same upload has given up on this request. A phone that lost its network can't say so, and the
        // rest would never come.
        let content = content.take_until(reserved.wanted.notified());
        Ok(self.0.store.append(&name, offset, content).await?)
    }

    pub async fn finish_upload(&self, viewer: &Viewer, id: Uuid) -> Result<File> {
        {
            let _reserved = self.0.uploads.reserve(id).await;
            let (name, request) = self.upload(viewer, id).await?;
            if request.history.is_none() && self.goes_elsewhere(&request).await? {
                let file = self.pass_upload_on(request, self.0.store.upload_file(&name).await?).await?;
                // It is over there now, and nothing of it stays here.
                self.drop_upload(id, &name).await?;
                return Ok(file);
            }
        }
        let item = self.keep_upload(viewer, id, None).await?;
        self.file(viewer, item).await
    }

    /// Seals what has arrived and makes it a file, or the new content of the file `instead_of`.
    pub(crate) async fn keep_upload(&self, viewer: &Viewer, id: Uuid, instead_of: Option<Uuid>) -> Result<Uuid> {
        let _reserved = self.0.uploads.reserve(id).await;
        let (name, mut request) = self.upload(viewer, id).await?;
        let audience = viewer.audience(request.space)?;
        let instead_of = instead_of.or(request.replaces.as_ref().map(|replaces| replaces.file));
        if let Some(replaces) = &request.replaces {
            // Nobody has to wait for a large file to be sealed that will be refused.
            let mut tx = self.0.pool.begin().await?;
            let now = unchanged(&mut tx, audience, replaces).await?;
            (request.name, request.parent) = (now.name, now.parent);
        }
        // The folder may have been deleted while a long video was on its way.
        let part_of = request.history.as_ref().and_then(|history| history.part_of);
        let there = match part_of {
            // Without its photo, a part is nothing.
            Some(photo) => self.item(viewer, photo).await.map(drop),
            None => self.check_folder(audience, request.parent).await,
        };
        let parent = match there {
            Ok(()) => request.parent,
            Err(FilesError::NotFound) if part_of.is_none() => None,
            Err(error) => return Err(error),
        };

        let path = self.0.store.upload_file(&name).await?;
        let facts = tokio::task::spawn_blocking(move || hub_media::facts(&path)).await.unwrap_or_default();
        let (mut kind, mime) = hub_media::kind(&request.mime, &request.name);
        // Somebody else wrote what is in a mail, also when it is kept as a file.
        let is_from_outside = viewer.hands_on || mime == "message/rfc822";
        if part_of.is_some() {
            kind = FileKind::Part;
        }
        let key = self.key(audience).await?;
        // Our own apps say in advance what they send. Others do not.
        let expected: Option<BlobId> = match request.content.0.as_slice() {
            [] => None,
            content => Some(blob_id(content)?),
        };
        let stored = self.0.store.finish_upload(&name, &key, expected).await?;

        let mut tx = self.0.pool.begin().await?;
        let mut parent = parent;
        if let Some(replaces) = &request.replaces {
            // Somebody may have been quicker, also with another name or folder, which stays.
            match unchanged(&mut tx, audience, replaces).await {
                Ok(now) => (request.name, parent) = (now.name, now.parent),
                Err(error) => {
                    drop(tx);
                    self.give_up(id, &stored.id).await?;
                    return Err(error);
                }
            }
        }
        let blob = add_blob(&mut tx, audience, &stored).await?;
        if self.came_already(&mut tx, viewer, &request).await? {
            sqlx::query("delete from uploads where id = $1").bind(id).execute(&mut *tx).await?;
            tx.commit().await?;
            if blob != stored.id {
                self.0.store.delete(&stored.id).await?;
            }
            return Ok(self.one_that_came(viewer, &request).await?.id);
        }
        let by_name = || matches!(kind, FileKind::Photo | FileKind::Video).then(|| hub_media::taken_at(&request.name));
        let taken_at = facts.taken_at.or_else(|| by_name().flatten()).or(request.modified_at);
        const ADD: &str =
            "insert into items (audience, parent, kind, name, mime, blob, width, height, seconds, taken_at, latitude,
                                longitude, uploaded_by, live_name, motion_at, motion_len)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $13, coalesce($9, now()), $10, $11, $12, $14, $15, $16) returning id";
        // Edited pictures often lose what the camera wrote. When and where it was does not change.
        const REPLACE: &str =
            "update items set audience = $1, parent = $2, kind = $3, name = $4, mime = $5, blob = $6, width = $7, height = $8, seconds = $13,
                 taken_at = coalesce($9, case when $3 in ('photo', 'video') and kind = $3 then taken_at else now() end),
                 latitude = coalesce($10, latitude), longitude = coalesce($11, longitude),
                 live_name = $14, motion_at = $15, motion_len = $16, edited_at = coalesce($17, now())
             where id = $12 returning id";
        if let Some(old) = instead_of {
            keep_version(&mut tx, old, blob, why(&request)).await?;
        }
        let sent = sqlx::query_scalar(if instead_of.is_some() { REPLACE } else { ADD })
            .bind(audience)
            .bind(parent)
            .bind(kind_name(kind))
            .bind(&request.name)
            .bind(&mime)
            .bind(blob.as_bytes())
            .bind(facts.width.map(|n| n as i32))
            .bind(facts.height.map(|n| n as i32))
            .bind(taken_at.map(|time| time.to_sqlx()))
            .bind(facts.place.map(|p| p.0))
            .bind(facts.place.map(|p| p.1))
            // Who added it, or which one it is.
            .bind(instead_of.unwrap_or(viewer.user))
            .bind(facts.seconds.map(|n| n as f32))
            .bind(facts.live_name)
            .bind(facts.motion.as_ref().map(|motion| motion.start as i64))
            .bind(facts.motion.as_ref().map(|motion| (motion.end - motion.start) as i64));
        let sent = match instead_of {
            Some(_) => sent.bind(request.modified_at.map(|time| time.to_sqlx())),
            None => sent,
        };
        let item: Uuid = sent.fetch_one(&mut *tx).await?;
        if matches!(kind, FileKind::Photo | FileKind::Video) || mime == PDF {
            sqlx::query("insert into preview_jobs (blob) values ($1) on conflict do nothing")
                .bind(blob.as_bytes())
                .execute(&mut *tx)
                .await?;
        }
        if is_from_outside {
            sqlx::query("select comes_from_outside(array[$1])").bind(item).execute(&mut *tx).await?;
        }
        self.remember(&mut tx, viewer, &request, item).await?;
        let is_unsorted = request.unsorted && instead_of.is_none();
        if is_unsorted {
            unsorted::mark(&mut tx, item, viewer.user).await?;
        }
        sqlx::query("delete from uploads where id = $1").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;

        if blob != stored.id {
            self.0.store.delete(&stored.id).await?;
        }
        viewer.touched(item, audience, if instead_of.is_some() { Touch::Changed } else { Touch::Added });
        if is_unsorted {
            self.0.new_unsorted.notify_one();
        }
        self.0.new_pictures.notify_one();
        self.home_changed();
        Ok(item)
    }

    /// Forgets an upload whose content is sealed already, but which nobody needs.
    async fn give_up(&self, upload: Uuid, stored: &BlobId) -> Result<()> {
        sqlx::query("delete from uploads where id = $1").bind(upload).execute(&self.0.pool).await?;
        let used: bool = sqlx::query_scalar("select exists (select from blobs where id = $1)")
            .bind(stored.as_bytes())
            .fetch_one(&self.0.pool)
            .await?;
        if !used {
            self.0.store.delete(stored).await?;
        }
        Ok(())
    }

    pub async fn cancel_upload(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        let _reserved = self.0.uploads.reserve(id).await;
        let (name, _) = self.upload(viewer, id).await?;
        self.drop_upload(id, &name).await
    }

    async fn drop_upload(&self, id: Uuid, name_there: &str) -> Result<()> {
        self.0.store.cancel_upload(name_there).await?;
        sqlx::query("delete from uploads where id = $1").bind(id).execute(&self.0.pool).await?;
        Ok(())
    }
}

fn why(new: &NewUpload) -> Replaced {
    match new.same_name {
        SameName::Replace => Replaced::For,
        SameName::Both | SameName::Number => Replaced::Saved,
    }
}

/// Where a file that gets new content is now.
struct Now {
    name: String,
    parent: Option<Uuid>,
}

/// Makes sure that a file still holds what the person began with, and keeps it that way until the transaction ends.
async fn unchanged(tx: &mut PgConnection, audience: Uuid, replaces: &Replaces) -> Result<Now> {
    let now: Option<(String, Option<Uuid>)> = sqlx::query_as(
        "select i.name, i.parent from items i join blobs b on b.id = i.blob
         where i.id = $1 and i.audience = $2 and i.trashed_at is null
           and i.kind not in ('enclosed', 'part') and b.content = $3
         for update of i",
    )
    .bind(replaces.file)
    .bind(audience)
    .bind(&replaces.content.0)
    .fetch_optional(tx)
    .await?;
    now.map(|(name, parent)| Now { name, parent }).ok_or(FilesError::Conflict)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn a_new_request_goes_on_when_the_last_one_has_ended() {
        let (uploads, upload) = (InUse::default(), Uuid::now_v7());
        let last = uploads.reserve(upload).await;
        let new = async {
            drop(uploads.reserve(upload).await);
            drop(uploads.reserve(upload).await);
        };
        let last = async {
            // It is asked to end, and others don't wait for it.
            last.wanted.notified().await;
            drop(uploads.reserve(Uuid::now_v7()).await);
            assert_eq!(uploads.ids(), [upload]);
            drop(last);
        };
        timeout(Duration::from_secs(5), futures::future::join(new, last)).await.unwrap();
        assert!(uploads.ids().is_empty());
    }
}
