//! Photos that move a little. iPhones write the movement as a video of its own and give both the same name inside.
//! Other phones put a whole video inside of the photo, each maker with another note about where. The video itself is the
//! same everywhere, so it is found by looking for it.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

use memchr::memmem;
use nom_exif::{EntryValue, Exif, ExifTag};

use crate::{frame::Video, picture::MAX_PICTURE};

/// Longer ones are not a photo that moves.
const MAX_SECONDS: f64 = 30.;
const MAX_INDEX: u64 = 64 << 20;

/// Where the video in a photo is, if there is one.
pub fn hidden_video(path: &Path) -> Option<Range<u64>> {
    if path.metadata().ok()?.len() > MAX_PICTURE {
        return None;
    }
    let photo = std::fs::read(path).ok()?;
    // Photos that begin this way themselves have it at the start.
    memmem::find_iter(&photo[8.min(photo.len())..], b"ftyp").find_map(|at| {
        let start = at + 4;
        let len = mp4_len(&photo[start..])?;
        let video = Video::open(io::Cursor::new(&photo[start..start + len])).ok()?;
        (video.seconds() > 0. && video.seconds() < MAX_SECONDS).then(|| start as u64..(start + len) as u64)
    })
}

/// How long the MP4 at the start of some bytes is. After it, some phones write notes of their own.
pub(crate) fn mp4_len(bytes: &[u8]) -> Option<usize> {
    let (mut at, mut has_index, mut has_pictures) = (0, false, false);
    while let Some(head) = bytes.get(at..at + 8) {
        let kind: &[u8] = &head[4..];
        let known = [&b"ftyp"[..], b"moov", b"mdat", b"free", b"skip", b"wide", b"uuid", b"meta", b"moof", b"mfra"];
        if !known.contains(&kind) {
            break;
        }
        let size = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => bytes.len() - at,
            1 => usize::try_from(u64::from_be_bytes(bytes.get(at + 8..at + 16)?.try_into().ok()?)).ok()?,
            size => size as usize,
        };
        if size < 8 || size > bytes.len() - at {
            break;
        }
        has_index |= kind == b"moov";
        has_pictures |= kind == b"mdat";
        at += size;
    }
    (has_index && has_pictures).then_some(at)
}

/// The name that an iPhone gave a photo and its video.
pub fn name_in_photo(exif: &Exif) -> Option<String> {
    let notes = match exif.get(ExifTag::MakerNote)? {
        EntryValue::Undefined(notes) | EntryValue::U8Array(notes) => notes,
        _ => return None,
    };
    // A list of fields as in TIFF, measured from where the notes begin.
    if !notes.starts_with(b"Apple iOS\0") || notes.get(12..14)? != b"MM" {
        return None;
    }
    let count = u16::from_be_bytes(notes.get(14..16)?.try_into().ok()?);
    let field = notes.get(16..)?.chunks_exact(12).take(count.into()).find(|field| field[..4] == [0, 0x11, 0, 2])?;
    let part = |range: Range<usize>| Some(u32::from_be_bytes(field[range].try_into().ok()?) as usize);
    let (len, at) = (part(4..8)?, part(8..12)?);
    clean(notes.get(at..at.checked_add(len)?)?)
}

/// The same name, in the video.
pub fn name_in_video(path: &Path) -> Option<String> {
    let index = read_index(File::open(path).ok()?).ok()??;
    // Tracks have lists of fields too, which look a little different and do not have it.
    memmem::find_iter(&index, b"keys").find_map(|at| name_in_fields(&index[at..]))
}

/// First come the names of all fields, then the values by number.
fn name_in_fields(fields: &[u8]) -> Option<String> {
    const FIELD: &[u8] = b"com.apple.quicktime.content.identifier";
    let size = |bytes: &[u8]| Some(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?) as usize);
    let count = size(fields.get(8..)?)?;
    let mut rest = fields.get(12..)?;
    let mut number = None;
    for n in 1..=count.min(1000) {
        let size = size(rest)?;
        if rest.get(8..size)? == FIELD {
            number = Some(n as u32);
        }
        rest = &rest[size..];
    }
    let number = number?;
    let mut values = rest.get(memmem::find(rest, b"ilst")? + 4..)?;
    loop {
        let size = size(values)?;
        let value = values.get(..size).filter(|value| value.len() >= 24)?;
        if value[4..8] == number.to_be_bytes() {
            return clean(&value[24..]);
        }
        values = &values[size..];
    }
}

fn clean(name: &[u8]) -> Option<String> {
    let name = str::from_utf8(name).ok()?.trim_end_matches('\0').trim();
    let fine = (8..=100).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_graphic());
    fine.then(|| name.to_ascii_uppercase())
}

/// The index of a video, without what is before and after it.
fn read_index(mut file: File) -> io::Result<Option<Vec<u8>>> {
    let end = file.metadata()?.len();
    let mut at = 0;
    while at + 16 <= end {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        file.read_exact(&mut head)?;
        let size = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => end - at,
            1 => u64::from_be_bytes(head[8..].try_into().expect("eight bytes")),
            size => size.into(),
        };
        if &head[4..8] == b"moov" {
            let mut index = Vec::new();
            file.seek(SeekFrom::Start(at))?;
            file.take(size.min(MAX_INDEX)).read_to_end(&mut index)?;
            return Ok(Some(index));
        }
        if size < 8 {
            break;
        }
        at = at.saturating_add(size);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "5A3C1F0E-0000-4000-8000-1234567890AB";

    /// A photo as an iPhone writes it, with a name for its video.
    fn iphone_photo() -> Vec<u8> {
        let field = |tag: u16, kind: u16, count: u32, value: u32| {
            [&tag.to_be_bytes()[..], &kind.to_be_bytes(), &count.to_be_bytes(), &value.to_be_bytes()].concat()
        };
        let list = |field: Vec<u8>| [&1_u16.to_be_bytes()[..], &field, &[0; 4]].concat();
        let name = format!("{NAME}\0");
        let notes =
            [b"Apple iOS\0\0\x01MM", &list(field(0x11, 2, name.len() as u32, 32))[..], name.as_bytes()].concat();
        let exif = [
            &b"Exif\0\0MM\0\x2a\0\0\0\x08"[..],
            &list(field(0x8769, 4, 1, 26)),
            &list(field(0x927c, 7, notes.len() as u32, 44)),
            &notes,
        ]
        .concat();
        let mut jpeg = Vec::new();
        image::RgbImage::new(16, 16).write_to(&mut io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        [&jpeg[..2], &[0xff, 0xe1], &(exif.len() as u16 + 2).to_be_bytes(), &exif, &jpeg[2..]].concat()
    }

    fn facts_of(name: &str, content: &[u8]) -> crate::Facts {
        let path = std::env::temp_dir().join(format!("{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        let facts = crate::facts(&path);
        std::fs::remove_file(path).unwrap();
        facts
    }

    #[test]
    fn both_halves_of_a_live_photo_have_the_same_name() {
        assert_eq!(facts_of("live.jpg", &iphone_photo()).live_name.as_deref(), Some(NAME));
        assert_eq!(crate::facts(Path::new("tests/samples/live.mov")).live_name.as_deref(), Some(NAME));
        assert_eq!(crate::facts(Path::new("tests/samples/hevc.mov")).live_name, None);
    }

    #[test]
    fn a_video_inside_of_a_photo_is_found() {
        let video = std::fs::read("tests/samples/h264.mp4").unwrap();
        let photo = iphone_photo();
        for end in [&b""[..], b"\0\0SEFHsomething that a phone wrote"] {
            let facts = facts_of("motion.jpg", &[&photo, &video, end].concat());
            let start = photo.len() as u64;
            assert_eq!(facts.motion, Some(start..start + video.len() as u64));
            assert_eq!(facts.width, Some(16));
        }
        // A photo that only talks about videos, and one that was cut off.
        assert_eq!(facts_of("words.jpg", &[&photo, &b"\0\0\0\x18ftypmp42 and nothing else"[..]].concat()).motion, None);
        assert_eq!(facts_of("cut.jpg", &[&photo, &video[..video.len() / 2]].concat()).motion, None);
        assert_eq!(crate::facts(Path::new("tests/samples/phone.heic")).motion, None);
    }
}
