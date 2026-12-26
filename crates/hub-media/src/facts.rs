//! What can be learned from a file without looking at the picture.

use std::{fs::File, io::Read, ops::Range, path::Path};

use hub_protocol::FileKind;
use image::{ImageDecoder, ImageReader, metadata::Orientation};
use jiff::{Timestamp, tz::TimeZone};
use nom_exif::{EntryValue, ExifDateTime, ExifTag, GPSInfo, Metadata, TrackInfoTag};

use crate::{
    frame::Video,
    moving::{hidden_video, name_in_photo, name_in_video},
    picture::{MAX_PICTURE, is_heif},
};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Facts {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub taken_at: Option<Timestamp>,
    pub place: Option<(f64, f64)>,
    /// How long a video is.
    pub seconds: Option<f64>,
    /// Photos that move and their videos have this in common, if an iPhone made them.
    pub live_name: Option<String>,
    /// Where in a photo its video is, if another phone made it.
    pub motion: Option<Range<u64>>,
}

/// Reads the facts stored inside a file. Files without any are fine.
pub fn facts(path: &Path) -> Facts {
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
            facts.live_name = name_in_photo(&exif);
        }
        Ok(Metadata::Track(track)) => {
            facts.taken_at = track.get(TrackInfoTag::CreateDate).and_then(timestamp);
            facts.place = track.gps_info().and_then(place);
            facts.width = track.get(TrackInfoTag::Width).and_then(number);
            facts.height = track.get(TrackInfoTag::Height).and_then(number);
        }
        Err(_) => {}
    }
    if let Ok(video) = File::open(path).map_err(Into::into).and_then(Video::open) {
        let (width, height) = video.size();
        (facts.width, facts.height, facts.seconds) = (Some(width), Some(height), Some(video.seconds()));
        facts.live_name = name_in_video(path);
        return facts;
    }
    facts.motion = hidden_video(path);
    if let Some(info) = heif_info(path) {
        (facts.width, facts.height) = (Some(info.width), Some(info.height));
        return facts;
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

fn heif_info(path: &Path) -> Option<heifer::ImageInfo> {
    let mut start = Vec::new();
    File::open(path).ok()?.take(12).read_to_end(&mut start).ok()?;
    if !is_heif(&start) || path.metadata().ok()?.len() > MAX_PICTURE {
        return None;
    }
    heifer::read_info(&std::fs::read(path).ok()?).ok()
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
pub fn kind(mime: &str, name: &str) -> (FileKind, String) {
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
        "svg" => "image/svg+xml",
        // The list has programs and plans of houses among its videos and pictures.
        ending => mime_guess::from_ext(ending)
            .first_raw()
            .filter(|mime| !mime.starts_with("image/") && !mime.starts_with("video/"))
            .unwrap_or_default(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        let of = |mime, name| kind(mime, name);
        assert_eq!(of("", "IMG_1.HEIC"), (FileKind::Photo, "image/heic".into()));
        assert_eq!(of("application/octet-stream", "a.mov"), (FileKind::Video, "video/quicktime".into()));
        assert_eq!(of("", "a.pdf"), (FileKind::File, "application/pdf".into()));
        assert_eq!(of("", "main.ts"), (FileKind::File, "application/octet-stream".into()));
        assert_eq!(of("", "a.what"), (FileKind::File, "application/octet-stream".into()));
        assert_eq!(of("image/svg+xml", "a.svg").0, FileKind::File);
        assert_eq!(of("text/html\r\nX: y", "noending"), (FileKind::File, "application/octet-stream".into()));
    }

    #[test]
    fn videos_know_their_size_and_length() {
        let of = |name: &str| facts(&Path::new("tests/samples").join(name));
        let (upright, turned) = (of("h264.mp4"), of("turned.mov"));
        assert_eq!((upright.width, upright.height, upright.seconds), (Some(128), Some(96), Some(1.0)));
        assert_eq!((turned.width, turned.height), (Some(96), Some(128)));
        assert_eq!(of("hlg.mov").seconds, Some(0.5));
    }
}
