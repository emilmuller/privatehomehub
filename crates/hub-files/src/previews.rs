//! Small versions of photos, videos and the first pages of PDFs for every app, made in the background.

use std::io::{self, Read, Seek, SeekFrom};

use futures::{StreamExt, TryStreamExt};
use hub_blobs::{BlobId, Key};
use hub_media::{MAX_PICTURE, MediaError, Previews};
use hub_protocol::PreviewSize;
use hub_reader::Look;
use sqlx::PgExecutor;
use tokio::{runtime::Handle, sync::Semaphore};
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, blob_id, preview_name},
};

pub(crate) const TRIES: i32 = 3;

/// What a PDF is stored as, whatever the app said that added it.
pub(crate) const PDF: &str = "application/pdf";

/// Where the picture for a preview comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shows {
    Picture,
    /// Some moment of it.
    Video,
    /// Its first page.
    Pdf,
}

/// What was made, and the shape of a page. Photos and videos know their own.
pub(crate) struct Made {
    previews: Previews,
    page: Option<(u32, u32)>,
}

impl From<Previews> for Made {
    fn from(previews: Previews) -> Self {
        Self { previews, page: None }
    }
}

impl Shows {
    fn of(item: &Item) -> Self {
        match item.kind.as_str() {
            "video" => Self::Video,
            _ if item.mime.starts_with("video/") => Self::Video,
            _ if item.mime == PDF => Self::Pdf,
            _ => Self::Picture,
        }
    }
}

/// What somebody waits for takes a moment and some memory, and a small computer has little of both.
pub(crate) static DRAWING: Semaphore = Semaphore::const_new(2);

impl Files {
    /// Makes all previews that are missing, one picture at a time to leave the computer usable.
    pub(crate) async fn make_previews(&self) -> Result<()> {
        loop {
            // Counted before trying, so that a picture that crashes the hub is not tried forever.
            let job: Option<(Vec<u8>, Uuid, i64, bool, bool)> = sqlx::query_as(
                "with job as (
                     update preview_jobs set tries = tries + 1
                     where blob = (select j.blob from preview_jobs j join blobs b on b.id = j.blob where j.tries < $1
                         order by j.tries, b.added_at desc limit 1)
                     returning blob
                 ) select b.id, b.audience, b.len,
                          exists (select from items i where i.blob = b.id and (i.kind = 'video' or i.mime like 'video/%')),
                          exists (select from items i where i.blob = b.id and i.mime = $2)
                   from job join blobs b on b.id = job.blob",
            )
            .bind(TRIES)
            .bind(PDF)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some((blob, audience, len, is_video, is_pdf)) = job else { return Ok(()) };
            let shows = match (is_video, is_pdf) {
                (true, _) => Shows::Video,
                (_, true) => Shows::Pdf,
                _ => Shows::Picture,
            };
            let source = blob_id(&blob)?;
            let key = self.key(audience).await?;
            let reader = BlobReader::new(self.clone(), source, key.clone(), len as u64);
            let made = match tokio::task::spawn_blocking(move || reader.previews(shows)).await {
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
        let (Some(blob), Some(len)) = (&item.blob, item.len) else { return Ok(None) };
        let side = item.width.max(item.height).unwrap_or_default();
        if item.kind != "photo" || side <= hub_media::LARGE as i32 || len as u64 > MAX_PICTURE {
            return Ok(None);
        }
        let reader = BlobReader::new(self.clone(), blob_id(blob)?, self.key(item.audience).await?, len as u64);
        let _turn = DRAWING.acquire().await.expect("it is never closed");
        let work = move || reader.all().map_err(Into::into).and_then(hub_media::sharp);
        match tokio::task::spawn_blocking(work).await? {
            Ok(jpeg) => Ok(Some(jpeg)),
            Err(error) => {
                tracing::debug!("No sharp preview: {error}");
                Ok(None)
            }
        }
    }

    /// How large each page of a PDF is on paper.
    pub(crate) async fn pages(&self, viewer: &Viewer, id: Uuid) -> Result<Vec<(u32, u32)>> {
        self.look_into(viewer, id, |look| Some(look.pages())).await
    }

    /// One of them as a JPEG with so many pixels along its longer side. It's made when somebody asks for it, and not kept.
    pub(crate) async fn page(&self, viewer: &Viewer, id: Uuid, page: u32, side: u32) -> Result<Vec<u8>> {
        self.look_into(viewer, id, move |look| look.draw(page as usize, side)).await
    }

    async fn look_into<T: Send + 'static>(
        &self,
        viewer: &Viewer,
        id: Uuid,
        what: impl FnOnce(&Look) -> Option<T> + Send + 'static,
    ) -> Result<T> {
        let item = self.item(viewer, id).await?;
        let (Some(blob), Some(len)) = (&item.blob, item.len) else { return Err(FilesError::NotFound) };
        if item.mime != PDF {
            return Err(FilesError::NotFound);
        }
        let reader = BlobReader::new(self.clone(), blob_id(blob)?, self.key(item.audience).await?, len as u64);
        let _turn = DRAWING.acquire().await.expect("it is never closed");
        let work = move || {
            let content = reader.all()?;
            io::Result::Ok(Look::open(&item.name, PDF, &content).and_then(|look| what(&look)))
        };
        match tokio::task::spawn_blocking(work).await {
            Ok(seen) => seen.map_err(image::ImageError::from)?.ok_or(FilesError::NotFound),
            // Whatever crashes on it cannot show it either.
            Err(crashed) => {
                tracing::warn!("Drawing a page of {id} failed: {crashed}");
                Err(FilesError::NotFound)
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
        let (key, shows) = (self.key(item.audience).await?, Shows::of(item));
        let reader = BlobReader::new(self.clone(), id, key.clone(), len as u64);
        match tokio::task::spawn_blocking(move || reader.previews(shows)).await? {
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

    pub(crate) async fn keep_previews(&self, key: &Key, source: &[u8], made: impl Into<Made>) -> Result<()> {
        let Made { previews, page } = made.into();
        let mut stored = Vec::new();
        for (size, jpeg) in previews.sizes {
            let put = self.0.store.put(key, futures::stream::iter([Ok(jpeg.into())]).boxed()).await?;
            stored.push((size, put.id));
        }
        let saved = self.save_previews(source, &stored, &previews.glimpse, page).await;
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
        page: Option<(u32, u32)>,
    ) -> Result<Vec<BlobId>> {
        let mut tx = self.0.pool.begin().await?;
        // One after the other, if two made them at the same moment.
        let is_wanted =
            sqlx::query("select from blobs where id = $1 for update").bind(source).execute(&mut *tx).await?;
        let mut saved = Vec::new();
        if is_wanted.rows_affected() == 1 && !self.has_previews(source, &mut *tx).await? {
            for (size, id) in previews {
                sqlx::query(
                    "insert into previews (source, size, blob, glimpse, width, height) values ($1, $2, $3, $4, $5, $6)
                     on conflict (source, size) do update set blob = excluded.blob, glimpse = excluded.glimpse,
                         width = excluded.width, height = excluded.height",
                )
                .bind(source)
                .bind(preview_name(*size))
                .bind(id.as_bytes())
                .bind((*size == PreviewSize::Small).then_some(glimpse))
                .bind(page.map(|(width, _)| width as i32))
                .bind(page.map(|(_, height)| height as i32))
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

    fn previews(self, shows: Shows) -> Result<Made, MediaError> {
        match shows {
            Shows::Video => hub_media::video_previews(self).map(Into::into),
            Shows::Picture => self.all().map_err(Into::into).and_then(hub_media::previews).map(Into::into),
            Shows::Pdf => {
                let look = Look::open("", PDF, &self.all()?);
                let page = look.as_ref().and_then(|look| look.page(0, hub_media::LARGE));
                let (page, look) = page.zip(look).ok_or(MediaError::Damaged)?;
                Ok(Made { previews: hub_media::previews_of(page)?, page: look.pages().first().copied() })
            }
        }
    }

    pub fn all(self) -> io::Result<Vec<u8>> {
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
