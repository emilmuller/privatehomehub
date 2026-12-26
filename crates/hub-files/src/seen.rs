//! What files look like, for the AI, which has no app to open them in.

use std::io::{Cursor, Read, Seek};

use bytes::Bytes;
use futures::TryStreamExt;
use hub_media::{MediaError, jpeg, on_white, video_stills};
use hub_protocol::{File, PreviewSize};
use hub_reader::Look;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::blob_id,
    previews::{BlobReader, DRAWING, PDF},
};

/// Whoever looks at more pixels makes them fewer first.
const SIDE: u32 = 1568;
/// Of each of several moments in a video.
const STILL_SIDE: u32 = 800;
const STILLS: usize = 6;
/// Pages of a document at once.
const MOST_PAGES: usize = 6;
/// One of many pictures.
const SMALL_SIDE: u32 = 512;

/// How much of a file somebody wants to see.
#[derive(Debug, Clone, Copy)]
pub enum Closely<'a> {
    /// One small picture, for looking at many files.
    No,
    /// A large one, several moments of a video, or the first pages of a document.
    Yes,
    /// These pages of a document, the first of which is 1.
    Pages(&'a [u32]),
}

/// Which part of a file a picture shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shows {
    /// A photo, or something of a video or a document.
    It,
    Page(u32),
    /// A moment of a video, in seconds.
    Moment(f64),
}

#[derive(Debug)]
pub struct Seen {
    pub file: File,
    /// JPEGs. There are none if nobody can say what it looks like, as with a text.
    pub pictures: Vec<(Shows, Vec<u8>)>,
    /// How many pages a document has.
    pub pages: Option<usize>,
}

/// Something that is not stored among the files, such as what came with an email or a message.
#[derive(Debug, Clone)]
pub struct Loose {
    pub name: String,
    pub mime: String,
    pub content: Bytes,
}

/// The pages somebody wants of so many, with the first of them being 1.
fn wanted(closely: Closely, count: usize) -> Vec<u32> {
    let all = 1..=count as u32;
    match closely {
        Closely::Pages(pages) if !pages.is_empty() => {
            pages.iter().copied().filter(|page| all.contains(page)).take(MOST_PAGES).collect()
        }
        Closely::No => all.take(1).collect(),
        _ => all.take(MOST_PAGES).collect(),
    }
}

/// A few moments of a video.
fn moments(video: impl Read + Seek, most: usize) -> Result<Vec<(Shows, Vec<u8>)>, MediaError> {
    let stills = video_stills(video, most)?.into_iter().map(|(still, at)| {
        let is_large = still.width().max(still.height()) > STILL_SIDE;
        let small = if is_large { still.thumbnail(STILL_SIDE, STILL_SIDE) } else { still };
        Ok((Shows::Moment(at), jpeg(&on_white(small), 84)?))
    });
    stills.collect()
}

impl Files {
    pub async fn look_at(&self, viewer: &Viewer, id: Uuid, closely: Closely<'_>) -> Result<Seen> {
        let item = self.item(viewer, id).await?;
        let is_video = item.kind == "video" || item.mime.starts_with("video/");
        let (mime, file) = (item.mime.clone(), item.show(viewer));
        let mut seen = Seen { file, pictures: Vec::new(), pages: None };
        if matches!(closely, Closely::No) {
            seen.pictures.extend(self.all_of_it(viewer, id, PreviewSize::Small).await?);
            return Ok(seen);
        }
        if mime == PDF {
            let count = self.pages(viewer, id).await?.len();
            seen.pages = Some(count);
            for page in wanted(closely, count) {
                seen.pictures.push((Shows::Page(page), self.page(viewer, id, page - 1, SIDE).await?));
            }
        } else if is_video {
            seen.pictures = self.moments_of(viewer, id).await?;
        }
        if seen.pictures.is_empty() && seen.pages.is_none() {
            seen.pictures.extend(self.all_of_it(viewer, id, PreviewSize::Large).await?);
        }
        Ok(seen)
    }

    async fn all_of_it(&self, viewer: &Viewer, id: Uuid, size: PreviewSize) -> Result<Option<(Shows, Vec<u8>)>> {
        let jpeg = match self.preview(viewer, id, size).await {
            Err(FilesError::NotFound) => return Ok(None),
            jpeg => jpeg?.map_ok(|bytes| bytes.to_vec()).try_concat().await?,
        };
        Ok(Some((Shows::It, jpeg)))
    }

    /// None if the video is of a kind that nobody here can open.
    async fn moments_of(&self, viewer: &Viewer, id: Uuid) -> Result<Vec<(Shows, Vec<u8>)>> {
        let item = self.item(viewer, id).await?;
        let (Some(blob), Some(len)) = (&item.blob, item.len) else { return Err(FilesError::NotFound) };
        let video = BlobReader::new(self.clone(), blob_id(blob)?, self.key(item.audience).await?, len as u64);
        let seen =
            drawn(move || moments(video, STILLS).inspect_err(|error| tracing::debug!("No moments: {error}")).ok());
        Ok(seen.await.unwrap_or_default())
    }

    /// Pictures of something that is not stored here, and how many pages it has if it is a document.
    pub async fn look_at_loose(&self, loose: &Loose, closely: Closely<'_>) -> (Vec<(Shows, Vec<u8>)>, Option<usize>) {
        let Loose { name, mime, content } = loose.clone();
        if mime.starts_with("video/") {
            let most = if matches!(closely, Closely::No) { 1 } else { STILLS };
            let seen = drawn(move || moments(Cursor::new(content), most).ok()).await;
            return (seen.unwrap_or_default(), None);
        }
        let side = if matches!(closely, Closely::No) { SMALL_SIDE } else { SIDE };
        let is_document = hub_reader::Kind::of(&name, &mime) == Some(hub_reader::Kind::Pdf);
        let pages: Vec<u32> = match closely {
            Closely::Pages(pages) => pages.to_vec(),
            _ => Vec::new(),
        };
        let is_small = matches!(closely, Closely::No);
        let seen = drawn(move || {
            let look = Look::open(&name, &mime, &content)?;
            if !is_document {
                return Some((vec![(Shows::It, look.draw(0, side)?)], None));
            }
            let count = look.pages().len();
            let closely = if is_small { Closely::No } else { Closely::Pages(&pages) };
            let drawn = wanted(closely, count).into_iter();
            let drawn = drawn.filter_map(|page| Some((Shows::Page(page), look.draw(page as usize - 1, side)?)));
            Some((drawn.collect(), Some(count)))
        });
        seen.await.unwrap_or_default()
    }
}

/// Files come from anywhere, so whatever crashes on one just cannot show it.
async fn drawn<T: Send + 'static>(work: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let _turn = DRAWING.acquire().await.expect("it is never closed");
    let drawn = tokio::task::spawn_blocking(work).await;
    drawn.inspect_err(|crashed| tracing::warn!("Looking at a file failed: {crashed}")).ok().flatten()
}
