//! What can be learned from a photo or video, and the previews made from it.

use std::{io::Cursor, path::Path};

use futures::{StreamExt, TryStreamExt};
use hub_blobs::BlobId;
use hub_protocol::{FileKind, PreviewSize};
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageEncoder, ImageReader, codecs::jpeg::JpegEncoder,
    metadata::Orientation,
};
use jiff::{Timestamp, tz::TimeZone};
use nom_exif::{EntryValue, ExifDateTime, ExifTag, GPSInfo, Metadata, TrackInfoTag};
use uuid::Uuid;

use crate::{
    Files, Result,
    items::{blob_id, preview_name},
};

/// Larger pictures are kept but not decoded, so that one file cannot use up the memory of a small computer.
const MAX_PICTURE: i64 = 200 << 20;
const MAX_DECODED: u64 = 1 << 30;
const TRIES: i32 = 3;

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Facts {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub taken_at: Option<Timestamp>,
    pub place: Option<(f64, f64)>,
}

/// Reads the facts stored inside a file. Files without any are fine.
pub(crate) fn facts(path: &Path) -> Facts {
    let mut facts = Facts::default();
    let place = |gps: &GPSInfo| {
        gps.latitude_decimal().zip(gps.longitude_decimal()).filter(|(lat, lon)| {
            // Cameras without a signal like to write zeros.
            lat.abs() <= 90.0 && lon.abs() <= 180.0 && (*lat, *lon) != (0.0, 0.0)
        })
    };
    match nom_exif::read_metadata(path) {
        Ok(Metadata::Exif(exif)) => {
            let time = exif.get(ExifTag::DateTimeOriginal).or_else(|| exif.get(ExifTag::CreateDate));
            facts.taken_at = time.and_then(timestamp);
            facts.place = exif.gps_info().and_then(place);
            facts.width = exif.get(ExifTag::ExifImageWidth).and_then(number);
            facts.height = exif.get(ExifTag::ExifImageHeight).and_then(number);
        }
        Ok(Metadata::Track(track)) => {
            facts.taken_at = track.get(TrackInfoTag::CreateDate).and_then(timestamp);
            facts.place = track.gps_info().and_then(place);
            facts.width = track.get(TrackInfoTag::Width).and_then(number);
            facts.height = track.get(TrackInfoTag::Height).and_then(number);
        }
        Err(_) => {}
    }
    // The picture itself knows its size best, and which way up it is.
    let decoder =
        ImageReader::open(path).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_decoder().ok());
    if let Some(mut decoder) = decoder {
        let (width, height) = decoder.dimensions();
        let turned = matches!(
            decoder.orientation(),
            Ok(Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH)
        );
        (facts.width, facts.height) = if turned { (Some(height), Some(width)) } else { (Some(width), Some(height)) };
    }
    facts
}

fn number(value: &EntryValue) -> Option<u32> {
    value.try_as_integer()?.try_into().ok()
}

fn timestamp(value: &EntryValue) -> Option<Timestamp> {
    let time = match value.as_datetime()? {
        ExifDateTime::Aware(time) => Timestamp::from_second(time.timestamp()).ok()?,
        // Most cameras write the local time without saying where. Home is the best guess.
        ExifDateTime::Naive(time) => {
            let clock = Timestamp::from_second(time.and_utc().timestamp()).ok()?;
            TimeZone::system().to_timestamp(TimeZone::UTC.to_datetime(clock)).ok()?
        }
    };
    // Videos without a date claim to be from 1904, and cameras with an empty battery from 1970.
    (time.as_second() > 24 * 60 * 60).then_some(time)
}

/// Apps do not always know what they send, so the ending of the name counts as well.
pub(crate) fn kind(mime: &str, name: &str) -> (FileKind, String) {
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).unwrap_or_default();
    let guess = match ending.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "avif" => "image/avif",
        "dng" => "image/x-adobe-dng",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "3gp" => "video/3gpp",
        "avi" => "video/x-msvideo",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        _ => "",
    };
    let sane = mime.len() < 100 && mime.contains('/') && mime.bytes().all(|b| b.is_ascii_graphic());
    let mime = match (sane && mime != "application/octet-stream", guess) {
        (true, _) => mime.to_ascii_lowercase(),
        (false, "") => "application/octet-stream".into(),
        (false, guess) => guess.into(),
    };
    let kind = match mime.split_once('/') {
        // Drawings are documents rather than photos.
        Some(("image", "svg+xml")) => FileKind::File,
        Some(("image", _)) => FileKind::Photo,
        Some(("video", _)) => FileKind::Video,
        _ => FileKind::File,
    };
    (kind, mime)
}

struct Previews {
    sizes: Vec<(PreviewSize, Vec<u8>)>,
    /// A ThumbHash.
    glimpse: Vec<u8>,
}

/// Decodes a picture once and makes a JPEG for each size.
fn previews(picture: Vec<u8>) -> image::ImageResult<Previews> {
    let mut reader = ImageReader::new(Cursor::new(picture)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODED);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let colours = decoder.icc_profile()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;

    let mut sizes = Vec::new();
    // The small one is made from the large one, which is much quicker than starting over.
    for (size, side, quality) in [(PreviewSize::Large, 1600, 82), (PreviewSize::Small, 560, 78)] {
        let (width, height) = picture.dimensions();
        if width.max(height) > side {
            picture = picture.thumbnail(side, side);
        }
        if size == PreviewSize::Large {
            picture.apply_orientation(orientation);
            picture = on_white(picture);
        }
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, quality);
        if let Some(colours) = &colours {
            // Without its profile, a photo from a modern phone looks pale. Not every encoder can store one.
            let _ = encoder.set_icc_profile(colours.clone());
        }
        picture.write_with_encoder(encoder)?;
        sizes.push((size, jpeg));
    }
    let tiny = picture.thumbnail(100, 100).to_rgba8();
    let glimpse = thumbhash::rgba_to_thumb_hash(tiny.width() as usize, tiny.height() as usize, &tiny);
    Ok(Previews { sizes, glimpse })
}

/// JPEG has no transparency.
fn on_white(picture: DynamicImage) -> DynamicImage {
    if !picture.color().has_alpha() {
        return if picture.color().has_color() { picture.to_rgb8().into() } else { picture.to_luma8().into() };
    }
    let mut flat = picture.to_rgba8();
    for pixel in flat.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in 0..3 {
            pixel[channel] = ((u32::from(pixel[channel]) * alpha + 255 * (255 - alpha)) / 255) as u8;
        }
    }
    DynamicImage::from(flat).to_rgb8().into()
}

impl Files {
    /// Makes all previews that are missing, one picture at a time to leave the computer usable.
    pub(crate) async fn make_previews(&self) -> Result<()> {
        loop {
            // Counted before trying, so that a picture that crashes the hub is not tried forever.
            let job: Option<(Vec<u8>, Uuid, i64)> = sqlx::query_as(
                "with job as (
                     update preview_jobs set tries = tries + 1
                     where blob = (select j.blob from preview_jobs j where j.tries < $1 order by j.tries, j.blob limit 1)
                     returning blob
                 ) select b.id, b.audience, b.len from job join blobs b on b.id = job.blob",
            )
            .bind(TRIES)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some((blob, audience, len)) = job else { return Ok(()) };
            if len > MAX_PICTURE {
                continue;
            }
            let source = blob_id(&blob)?;
            let key = self.key(audience).await?;
            let content = self.0.store.read(&source, &key, 0..u64::MAX).await?;
            let picture = content.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
            let made = match tokio::task::spawn_blocking(move || previews(picture)).await {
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
            let mut stored = Vec::new();
            for (size, jpeg) in made.sizes {
                let put = self.0.store.put(&key, futures::stream::iter([Ok(jpeg.into())]).boxed()).await?;
                stored.push((size, put.id));
            }
            let saved = self.save_previews(&blob, &stored, &made.glimpse).await;
            for (_, id) in stored.iter().filter(|(_, id)| !saved.as_ref().is_ok_and(|saved| saved.contains(id))) {
                self.0.store.delete(id).await?;
            }
            saved?;
        }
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
        let mut saved = Vec::new();
        for (size, id) in previews {
            let done = sqlx::query(
                "insert into previews (source, size, blob, glimpse)
                 select $1, $2, $3, $4 where exists (select from blobs where id = $1)
                 on conflict do nothing",
            )
            .bind(source)
            .bind(preview_name(*size))
            .bind(id.as_bytes())
            .bind((*size == PreviewSize::Small).then_some(glimpse))
            .execute(&mut *tx)
            .await?;
            if done.rows_affected() == 1 {
                saved.push(*id);
            }
        }
        sqlx::query("delete from preview_jobs where blob = $1").bind(source).execute(&mut *tx).await?;
        tx.commit().await?;
        self.0.new_previews.notify_one();
        Ok(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        let of = |mime, name| kind(mime, name);
        assert_eq!(of("", "IMG_1.HEIC"), (FileKind::Photo, "image/heic".into()));
        assert_eq!(of("application/octet-stream", "a.mov"), (FileKind::Video, "video/quicktime".into()));
        assert_eq!(of("image/svg+xml", "a.svg").0, FileKind::File);
        assert_eq!(of("text/html\r\nX: y", "noending"), (FileKind::File, "application/octet-stream".into()));
    }

    #[test]
    fn previews_fit_and_have_no_transparency() {
        let picture = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3000, 1000, image::Rgba([255, 0, 0, 0])));
        let mut png = Vec::new();
        picture.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let made = previews(png).unwrap();
        assert!(made.glimpse.len() < 30);
        let made = made.sizes;
        let open = |i: usize| image::load_from_memory(&made[i].1).unwrap();
        assert_eq!((made[0].0, open(0).dimensions()), (PreviewSize::Large, (1600, 533)));
        assert_eq!((made[1].0, open(1).dimensions()), (PreviewSize::Small, (560, 187)));
        assert!(open(1).to_rgb8().get_pixel(5, 5).0.iter().all(|c| *c > 250));
    }
}
