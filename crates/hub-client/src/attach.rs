//! Files on their way into a chat: what to know about one before it is sent, and pictures that are there sooner.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

use bytes::Bytes;
use hub_messenger::{Attachment, Preview};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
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
}

/// What to know about a file before it is sent.
pub struct Prepared {
    pub media: String,
    pub size: u64,
    pub shape: Option<(u32, u32)>,
    pub glimpse: Option<Vec<u8>>,
    pub preview: Option<Bytes>,
    /// A small square one for the person who sends it, right away.
    pub small: Option<RgbaImage>,
}

impl Prepared {
    /// Reads a whole picture, so not for the thread that draws.
    pub fn new(source: &Source) -> std::io::Result<Self> {
        let name = source.name();
        let media = media(Path::new(&name));
        let is_picture = media.starts_with("image/");
        let (size, content) = match source {
            Source::File(path) => {
                let size = std::fs::metadata(path)?.len();
                // Nothing that a camera makes is larger.
                let content = (is_picture && size < 200_000_000).then(|| std::fs::read(path).map(Bytes::from));
                (size, content.transpose()?)
            }
            Source::Memory { content, .. } => (content.len() as u64, Some(content.clone())),
        };
        let mut prepared = Prepared { media, size, shape: None, glimpse: None, preview: None, small: None };
        let Some(picture) = content.filter(|_| is_picture).and_then(|content| open_picture(&content)) else {
            return Ok(prepared);
        };
        prepared.shape = Some((picture.width(), picture.height()));
        let tiny = picture.thumbnail(100, 100).into_rgba8();
        prepared.glimpse =
            Some(thumbhash::rgba_to_thumb_hash(tiny.width() as usize, tiny.height() as usize, tiny.as_raw()));
        prepared.small = Some(picture.resize_to_fill(176, 176, FilterType::Triangle).into_rgba8());
        if size > LARGE {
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
        let Prepared { media, size, shape, glimpse, .. } = prepared;
        Ok(Attachment { id, key, name, media, size, shape, glimpse: glimpse.map(Into::into), preview })
    }
}

/// Opens a picture and turns it the way it was taken.
pub fn open_picture(bytes: &[u8]) -> Option<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    let turned = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(turned) = turned {
        picture.apply_orientation(turned);
    }
    Some(picture)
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
