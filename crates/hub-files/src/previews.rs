//! Small versions of photos and videos for every app, made in the background.

use std::io::{self, Read, Seek, SeekFrom};

use futures::{StreamExt, TryStreamExt};
use hub_blobs::{BlobId, Key};
use hub_media::{MAX_PICTURE, MediaError, Previews};
use hub_protocol::PreviewSize;
use sqlx::PgExecutor;
use tokio::{runtime::Handle, sync::Semaphore};
use uuid::Uuid;

use crate::{
    Files, FilesError, Result,
    items::{Item, blob_id, preview_name},
};

const TRIES: i32 = 3;

impl Files {
    /// Makes all previews that are missing, one picture at a time to leave the computer usable.
    pub(crate) async fn make_previews(&self) -> Result<()> {
        loop {
            // Counted before trying, so that a picture that crashes the hub is not tried forever.
            let job: Option<(Vec<u8>, Uuid, i64, bool)> = sqlx::query_as(
                "with job as (
                     update preview_jobs set tries = tries + 1
                     where blob = (select j.blob from preview_jobs j join blobs b on b.id = j.blob where j.tries < $1
                         order by j.tries, b.added_at desc limit 1)
                     returning blob
                 ) select b.id, b.audience, b.len,
                          exists (select from items i where i.blob = b.id and (i.kind = 'video' or i.mime like 'video/%'))
                   from job join blobs b on b.id = job.blob",
            )
            .bind(TRIES)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some((blob, audience, len, is_video)) = job else { return Ok(()) };
            let source = blob_id(&blob)?;
            let key = self.key(audience).await?;
            let reader = BlobReader::new(self.clone(), source, key.clone(), len as u64);
            let made = match tokio::task::spawn_blocking(move || reader.previews(is_video)).await {
                Ok(Ok(made)) => made,
                Ok(Err(error)) => {
                    tracing::debug!("No preview for {source}: {error}");
                    // Trying again will not help.
                    sqlx::query("update preview_jobs set tries = $2 where blob = $1")
                        .bind(&blob)
                        .bind(TRIES)
                        .execute(&self.0.pool)
                        .await?;
                    continue;
                }
                Err(crashed) => {
                    tracing::warn!("Making a preview for {source} failed: {crashed}");
                    continue;
                }
            };
            self.keep_previews(&key, &blob, made).await?;
        }
    }

    /// The photo as sharp as a large screen can show it. There is none if the large preview shows all of it already.
    pub(crate) async fn sharp_preview(&self, item: &Item) -> Result<Option<Vec<u8>>> {
        /// Each one takes a moment and some memory, and a small computer has little of both.
        static AT_ONCE: Semaphore = Semaphore::const_new(2);
        let (Some(blob), Some(len)) = (&item.blob, item.len) else { return Ok(None) };
        let side = item.width.max(item.height).unwrap_or_default();
        if item.kind != "photo" || side <= hub_media::LARGE as i32 || len as u64 > MAX_PICTURE {
            return Ok(None);
        }
        let reader = BlobReader::new(self.clone(), blob_id(blob)?, self.key(item.audience).await?, len as u64);
        let _turn = AT_ONCE.acquire().await.expect("it is never closed");
        let work = move || reader.all().map_err(Into::into).and_then(hub_media::sharp);
        match tokio::task::spawn_blocking(work).await? {
            Ok(jpeg) => Ok(Some(jpeg)),
            Err(error) => {
                tracing::debug!("No sharp preview: {error}");
                Ok(None)
            }
        }
    }

    /// Makes the previews of a file whose own are gone from the store, for somebody who is looking at it right now. A hub
    /// that was restored from a backup has thousands to make, and nobody waits until it is a photo's turn.
    pub(crate) async fn remake_previews(&self, item: &Item) -> Result<()> {
        /// The rest of the computer has the files to get back at the same time.
        static AT_ONCE: Semaphore = Semaphore::const_new(2);
        let (Some(blob), Some(len)) = (&item.blob, item.len) else { return Err(FilesError::NotFound) };
        let _turn = AT_ONCE.acquire().await.expect("it is never closed");
        if self.has_previews(blob, &self.0.pool).await? {
            return Ok(());
        }
        let id = blob_id(blob)?;
        if !self.0.store.contains(&id).await? {
            return Err(hub_blobs::Error::NotFound(id).into());
        }
        let (key, is_video) = (self.key(item.audience).await?, item.kind == "video" || item.mime.starts_with("video/"));
        let reader = BlobReader::new(self.clone(), id, key.clone(), len as u64);
        match tokio::task::spawn_blocking(move || reader.previews(is_video)).await? {
            Ok(made) => self.keep_previews(&key, blob, made).await,
            Err(error) => {
                tracing::debug!("No preview: {error}");
                Err(FilesError::NotFound)
            }
        }
    }

    /// Whether there are previews, and in the store too.
    async fn has_previews(&self, source: &[u8], database: impl PgExecutor<'_>) -> Result<bool> {
        let blobs: Vec<Vec<u8>> =
            sqlx::query_scalar("select blob from previews where source = $1").bind(source).fetch_all(database).await?;
        for blob in &blobs {
            if !self.0.store.contains(&blob_id(blob)?).await? {
                return Ok(false);
            }
        }
        Ok(!blobs.is_empty())
    }

    pub(crate) async fn keep_previews(&self, key: &Key, source: &[u8], made: Previews) -> Result<()> {
        let mut stored = Vec::new();
        for (size, jpeg) in made.sizes {
            let put = self.0.store.put(key, futures::stream::iter([Ok(jpeg.into())]).boxed()).await?;
            stored.push((size, put.id));
        }
        let saved = self.save_previews(source, &stored, &made.glimpse).await;
        for (_, id) in stored.iter().filter(|(_, id)| !saved.as_ref().is_ok_and(|saved| saved.contains(id))) {
            self.0.store.delete(id).await?;
        }
        saved.map(drop)
    }

    /// Finishes a job. All sizes appear at the same moment, because apps ask for any of them once there is a preview.
    /// Returns the ones that are in use now.
    async fn save_previews(
        &self,
        source: &[u8],
        previews: &[(PreviewSize, BlobId)],
        glimpse: &[u8],
    ) -> Result<Vec<BlobId>> {
        let mut tx = self.0.pool.begin().await?;
        // One after the other, if two made them at the same moment.
        let is_wanted =
            sqlx::query("select from blobs where id = $1 for update").bind(source).execute(&mut *tx).await?;
        let mut saved = Vec::new();
        if is_wanted.rows_affected() == 1 && !self.has_previews(source, &mut *tx).await? {
            for (size, id) in previews {
                sqlx::query(
                    "insert into previews (source, size, blob, glimpse) values ($1, $2, $3, $4)
                     on conflict (source, size) do update set blob = excluded.blob, glimpse = excluded.glimpse",
                )
                .bind(source)
                .bind(preview_name(*size))
                .bind(id.as_bytes())
                .bind((*size == PreviewSize::Small).then_some(glimpse))
                .execute(&mut *tx)
                .await?;
                saved.push(*id);
            }
        }
        sqlx::query("delete from preview_jobs where blob = $1").bind(source).execute(&mut *tx).await?;
        tx.commit().await?;
        self.0.new_previews.notify_one();
        self.0.new_faces.notify_one();
        self.0.new_texts.notify_one();
        Ok(saved)
    }
}

/// Reads a sealed file here and there, for things that wait while they read. A long video never has to be opened as a
/// whole, or lie around unsealed.
pub(crate) struct BlobReader {
    files: Files,
    id: BlobId,
    key: Key,
    len: u64,
    at: u64,
    /// The last piece that was read, and where it begins.
    piece: Vec<u8>,
    from: u64,
    runtime: Handle,
}

const PIECE: u64 = 1 << 20;

impl BlobReader {
    /// Must be called where Tokio runs, and used where waiting is fine.
    pub fn new(files: Files, id: BlobId, key: Key, len: u64) -> Self {
        Self { files, id, key, len, at: 0, piece: Vec::new(), from: 0, runtime: Handle::current() }
    }

    fn read_range(&self, from: u64, to: u64) -> io::Result<Vec<u8>> {
        self.runtime.block_on(async {
            let content = self.files.0.store.read(&self.id, &self.key, from..to).await.map_err(io::Error::other)?;
            content.map_ok(|bytes| bytes.to_vec()).try_concat().await.map_err(io::Error::other)
        })
    }

    fn previews(self, is_video: bool) -> Result<Previews, MediaError> {
        match is_video {
            true => hub_media::video_previews(self),
            false => self.all().map_err(Into::into).and_then(hub_media::previews),
        }
    }

    fn all(self) -> io::Result<Vec<u8>> {
        if self.len > MAX_PICTURE {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.read_range(0, self.len)
    }
}

impl Read for BlobReader {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let end = self.from + self.piece.len() as u64;
        if !(self.from..end).contains(&self.at) {
            if self.at >= self.len {
                return Ok(0);
            }
            self.piece = self.read_range(self.at, self.len.min(self.at + PIECE))?;
            self.from = self.at;
        }
        let rest = &self.piece[(self.at - self.from) as usize..];
        let count = rest.len().min(into.len());
        into[..count].copy_from_slice(&rest[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for BlobReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.len.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}
