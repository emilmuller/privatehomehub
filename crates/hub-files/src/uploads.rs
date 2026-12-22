use bytes::Bytes;
use futures::{Stream, TryStreamExt};
use hub_blobs::BlobId;
use hub_protocol::{File, NewUpload, UploadState};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{add_blob, blob_id, clean_file_name, kind_name},
    media,
};

/// Marks an upload as in use until dropped.
struct Busy<'a>(&'a Files, Uuid);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.0.busy.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

impl Files {
    fn reserve(&self, upload: Uuid) -> Result<Busy<'_>> {
        if self.0.busy.lock().unwrap_or_else(|e| e.into_inner()).insert(upload) {
            Ok(Busy(self, upload))
        } else {
            Err(FilesError::BadRequest("Another request is still sending this file".into()))
        }
    }

    pub async fn begin_upload(&self, viewer: &Viewer, mut new: NewUpload) -> Result<UploadState> {
        new.name = clean_file_name(&new.name)?;
        let audience = viewer.audience(new.space);
        self.check_folder(audience, new.parent).await?;
        let content = blob_id(&new.content.0).map_err(|_| FilesError::BadRequest("The fingerprint is wrong".into()))?;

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

        let id = Uuid::now_v7();
        let name_there = self.0.store.begin_upload().await?;
        sqlx::query("insert into uploads (id, name_there, user_id, request) values ($1, $2, $3, $4)")
            .bind(id)
            .bind(name_there)
            .bind(viewer.user)
            .bind(Json(new))
            .execute(&self.0.pool)
            .await?;
        Ok(UploadState::Send { upload: id, offset: 0 })
    }

    /// Adds content the space already has. `None` if it vanished in the meantime or is unlike the original.
    async fn add_again(&self, viewer: &Viewer, new: &NewUpload, blob: &[u8]) -> Result<Option<File>> {
        let id: Option<Uuid> = sqlx::query_scalar(
            "insert into items (audience, parent, kind, name, mime, blob, width, height, taken_at, latitude, longitude,
                                uploaded_by)
             select audience, $2, kind, $3, mime, blob, width, height, taken_at, latitude, longitude, $4
             from items where blob = $1 order by added_at limit 1 returning id",
        )
        .bind(blob)
        .bind(new.parent)
        .bind(&new.name)
        .bind(viewer.user)
        .fetch_optional(&self.0.pool)
        .await?;
        let Some(id) = id else { return Ok(None) };
        self.tell_home(viewer, id).await;
        self.file(viewer, id).await.map(Some)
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
        let (name, _) = self.upload(viewer, id).await?;
        Ok(self.0.store.upload_len(&name).await?)
    }

    pub async fn receive<E: std::fmt::Display>(
        &self,
        viewer: &Viewer,
        id: Uuid,
        offset: u64,
        content: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<u64> {
        let (name, request) = self.upload(viewer, id).await?;
        let _busy = self.reserve(id)?;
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
        Ok(self.0.store.append(&name, offset, content).await?)
    }

    pub async fn finish_upload(&self, viewer: &Viewer, id: Uuid) -> Result<File> {
        let (name, request) = self.upload(viewer, id).await?;
        let _busy = self.reserve(id)?;
        let audience = viewer.audience(request.space);
        // The folder may have been deleted while a long video was on its way.
        let parent = match self.check_folder(audience, request.parent).await {
            Ok(()) => request.parent,
            Err(FilesError::NotFound) => None,
            Err(error) => return Err(error),
        };

        let path = self.0.store.upload_file(&name).await?;
        let facts = tokio::task::spawn_blocking(move || media::facts(&path)).await.unwrap_or_default();
        let (kind, mime) = media::kind(&request.mime, &request.name);
        let key = self.key(audience).await?;
        let expected: BlobId = blob_id(&request.content.0)?;
        let stored = self.0.store.finish_upload(&name, &key, Some(expected)).await?;

        let mut tx = self.0.pool.begin().await?;
        let blob = add_blob(&mut tx, audience, &stored).await?;
        let taken_at = facts.taken_at.or(request.modified_at).unwrap_or_else(Timestamp::now);
        let item: Uuid = sqlx::query_scalar(
            "insert into items (audience, parent, kind, name, mime, blob, width, height, taken_at, latitude, longitude,
                                uploaded_by)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) returning id",
        )
        .bind(audience)
        .bind(parent)
        .bind(kind_name(kind))
        .bind(&request.name)
        .bind(mime)
        .bind(blob.as_bytes())
        .bind(facts.width.map(|n| n as i32))
        .bind(facts.height.map(|n| n as i32))
        .bind(taken_at.to_sqlx())
        .bind(facts.place.map(|p| p.0))
        .bind(facts.place.map(|p| p.1))
        .bind(viewer.user)
        .fetch_one(&mut *tx)
        .await?;
        if kind == hub_protocol::FileKind::Photo {
            sqlx::query("insert into preview_jobs (blob) values ($1) on conflict do nothing")
                .bind(blob.as_bytes())
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("delete from uploads where id = $1").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;

        if blob != stored.id {
            self.0.store.delete(&stored.id).await?;
        }
        self.0.new_pictures.notify_one();
        self.tell_home(viewer, item).await;
        self.file(viewer, item).await
    }

    pub async fn cancel_upload(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        let (name, _) = self.upload(viewer, id).await?;
        let _busy = self.reserve(id)?;
        self.0.store.cancel_upload(&name).await?;
        sqlx::query("delete from uploads where id = $1").bind(id).execute(&self.0.pool).await?;
        Ok(())
    }
}
