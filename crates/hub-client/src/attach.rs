//! Files on their way into a chat: what to know about one before it is sent, and pictures that are there sooner.

use std::{
    fs::File,
    io::{Cursor, Read, Seek},
    path::{Path, PathBuf},
};

use bytes::Bytes;
use hub_messenger::{Attachment, Preview};
use image::{DynamicImage, RgbaImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
use uuid::Uuid;

use crate::{Error, SentFile, Session};

/// Larger ones get a preview that is there sooner.
const LARGE: u64 = 700_000;
const PREVIEW: u32 = 1400;

/// Something to send, from the disk or the clipboard.
#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    Memory { name: String, content: Bytes },
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Self::Memory { name, .. } => name.clone(),
        }
    }

    pub fn size(&self) -> std::io::Result<u64> {
        match self {
            Self::File(path) => Ok(std::fs::metadata(path)?.len()),
            Self::Memory { content, .. } => Ok(content.len() as u64),
        }
    }

    /// What kind of file it is, by its name.
    pub fn media(&self) -> String {
        media(Path::new(&self.name()))
    }

    /// What it looks like, turned the way it was taken, and how many seconds it takes if it is a video. `None` for
    /// anything else. Reads all of a picture, so not for the thread that draws.
    pub fn picture(&self) -> std::io::Result<Option<(DynamicImage, Option<f64>)>> {
        /// Nothing that a camera makes is larger.
        const MOST: u64 = 200_000_000;
        let media = self.media();
        Ok(if media.starts_with("image/") {
            let picture = match self {
                Self::File(_) if self.size()? > MOST => None,
                Self::File(path) => open_picture(&std::fs::read(path)?),
                Self::Memory { content, .. } => open_picture(content),
            };
            picture.map(|picture| (picture, None))
        } else if media.starts_with("video/") {
            match self {
                Self::File(path) => still(File::open(path)?),
                Self::Memory { content, .. } => still(Cursor::new(content)),
            }
        } else {
            None
        })
    }
}

/// What to know about a file before it is sent.
#[derive(Clone)]
pub struct Prepared {
    pub media: String,
    pub size: u64,
    pub shape: Option<(u32, u32)>,
    pub glimpse: Option<Vec<u8>>,
    pub preview: Option<Bytes>,
    /// A small square one for the person who sends it, right away.
    pub small: Option<RgbaImage>,
    /// How long a video or a voice message is.
    pub seconds: Option<u32>,
    /// How loud a voice message is over time. Whoever recorded it knows, and has to say so.
    pub waves: Option<Vec<u8>>,
}

impl Prepared {
    /// Reads a whole picture or finds one in a video, so not for the thread that draws.
    pub fn new(source: &Source) -> std::io::Result<Self> {
        let (media, size) = (source.media(), source.size()?);
        let picture = source.picture()?;
        // Not everything that can show a JPEG knows what iPhones make.
        let is_common = ["image/jpeg", "image/png", "image/gif", "image/webp"].contains(&media.as_str());
        let mut prepared = Prepared {
            media,
            size,
            shape: None,
            glimpse: None,
            preview: None,
            small: None,
            seconds: None,
            waves: None,
        };
        let Some((picture, seconds)) = picture else {
            return Ok(prepared);
        };
        prepared.seconds = seconds.map(|seconds| seconds.round().max(1.) as u32);
        prepared.shape = Some((picture.width(), picture.height()));
        let tiny = picture.thumbnail(100, 100).into_rgba8();
        prepared.glimpse =
            Some(thumbhash::rgba_to_thumb_hash(tiny.width() as usize, tiny.height() as usize, tiny.as_raw()));
        prepared.small = Some(picture.resize_to_fill(176, 176, FilterType::Triangle).into_rgba8());
        if size > LARGE || !is_common {
            let smaller = if picture.width().max(picture.height()) > PREVIEW {
                picture.resize(PREVIEW, PREVIEW, FilterType::CatmullRom)
            } else {
                picture
            };
            let mut jpeg = Vec::new();
            let encoder = JpegEncoder::new_with_quality(&mut jpeg, 82);
            if smaller.into_rgb8().write_with_encoder(encoder).is_ok() {
                prepared.preview = Some(jpeg.into());
            }
        }
        Ok(prepared)
    }
}

impl Session {
    /// Gives a file to the hub, ready to go with a message. `sent` hears how many bytes of it are on their way.
    pub async fn attach(
        &self,
        chat: Uuid,
        source: Source,
        prepared: Prepared,
        sent: impl Fn(u64) + Clone + Send + Sync + 'static,
    ) -> Result<Attachment, Error> {
        let preview = match prepared.preview {
            Some(preview) => {
                let SentFile { id, key } = self.send_chat_bytes(chat, preview).await?;
                Some(Preview { id, key })
            }
            None => None,
        };
        let name = source.name();
        let SentFile { id, key } = match source {
            Source::File(path) => self.send_chat_file(chat, &path, sent).await?,
            Source::Memory { content, .. } => self.send_chat_bytes(chat, content).await?,
        };
        let Prepared { media, size, shape, glimpse, seconds, waves, .. } = prepared;
        let (glimpse, waves) = (glimpse.map(Into::into), waves.map(Into::into));
        Ok(Attachment { id, key, name, media, size, shape, glimpse, preview, seconds, waves })
    }
}

/// Opens a picture and turns it the way it was taken.
pub fn open_picture(bytes: &[u8]) -> Option<DynamicImage> {
    hub_media::open(bytes).ok()
}

/// What a video looks like, and how many seconds it takes.
fn still(video: impl Read + Seek) -> Option<(DynamicImage, Option<f64>)> {
    hub_media::video_still(video).ok().map(|(picture, seconds)| (picture, Some(seconds)))
}

fn media(path: &Path) -> String {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    match ending.as_str() {
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" | "heif" => "image/heic",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
    .into()
}
