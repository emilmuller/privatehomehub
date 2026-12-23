//! Photos and videos for people who shall not learn where they were taken. Phones write that into every one.
//!
//! What gives it away is overwritten, so nothing moves and any part of a file can still be sent on its own.

use std::io::{Cursor, Read, Seek, SeekFrom};

use memchr::memmem;
use re_mp4::Mp4;

use crate::{MAX_PICTURE, MediaError, Result, frame::check_index, moving::mp4_len};

/// Something to overwrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blot {
    pub from: u64,
    pub len: u64,
    pub with: Ink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Nothing,
    /// Where text is expected.
    Spaces,
    /// Turns a part of a video into one that everybody skips.
    Free,
}

/// What to overwrite in a photo or video, sorted. `None` if nobody can tell for this format.
pub fn blots(mut file: impl Read + Seek) -> Result<Option<Vec<Blot>>> {
    let len = file.seek(SeekFrom::End(0))?;
    file.rewind()?;
    let mut start = Vec::new();
    file.by_ref().take(12).read_to_end(&mut start)?;
    file.rewind()?;
    let is_still = matches!(
        start.get(8..12),
        Some(b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"avif" | b"avis")
    );
    let mut blots = match &start[..] {
        [_, _, _, _, b'f', b't', b'y', b'p', ..] if !is_still => in_video(&mut file, 0, len)?,
        // Old ones from QuickTime begin right away.
        [_, _, _, _, b'm', b'o', b'o', b'v', ..] | [_, _, _, _, b'w', b'i', b'd', b'e', ..] => {
            in_video(&mut file, 0, len)?
        }
        _ if len > MAX_PICTURE => return Ok(None),
        [0xff, 0xd8, ..] | [b'R', b'I', b'F', b'F', ..] | [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => {
            in_picture(&whole(&mut file)?)?
        }
        _ if is_still => in_picture(&whole(&mut file)?)?,
        // Its parts have sums that would not be right any more.
        [0x89, b'P', b'N', b'G', ..] => {
            let blots = in_picture(&whole(&mut file)?)?;
            return Ok(blots.is_empty().then_some(blots));
        }
        [b'G', b'I', b'F', ..] => Vec::new(),
        _ => return Ok(None),
    };
    blots.sort_by_key(|blot| blot.from);
    Ok(Some(blots))
}

/// Overwrites what is in a piece of the file that begins at `at`.
pub fn blot(piece: &mut [u8], at: u64, blots: &[Blot]) {
    let end = at + piece.len() as u64;
    for blot in blots.iter().take_while(|blot| blot.from < end) {
        let (from, to) = (blot.from.max(at), (blot.from + blot.len).min(end));
        for place in from..to {
            piece[(place - at) as usize] = match blot.with {
                Ink::Nothing => 0,
                Ink::Spaces => b' ',
                Ink::Free => b"free"[(place - blot.from) as usize % 4],
            };
        }
    }
}

fn whole(file: &mut impl Read) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    file.read_to_end(&mut all)?;
    Ok(all)
}

fn in_picture(all: &[u8]) -> Result<Vec<Blot>> {
    let mut blots = Vec::new();
    for at in memmem::find_iter(all, b"II*\0") {
        in_exif(all, at, u16::from_le_bytes, u32::from_le_bytes, &mut blots);
    }
    for at in memmem::find_iter(all, b"MM\0*") {
        in_exif(all, at, u16::from_be_bytes, u32::from_be_bytes, &mut blots);
    }
    for at in memmem::find_iter(all, b":GPS") {
        blots.extend(in_text(all, at + 1));
    }
    // Names of towns that programs for photographers have written down.
    const PROGRAM: &[u8] = b"Photoshop 3.0\0";
    for at in memmem::find_iter(all, PROGRAM).filter(|at| *at >= 4 && all[at - 4..at - 2] == [0xff, 0xed]) {
        let len = usize::from(u16::from_be_bytes([all[at - 2], all[at - 1]])).saturating_sub(2);
        let end = (at + len).min(all.len());
        let from = at + PROGRAM.len();
        blots.push(Blot { from: from as u64, len: end.saturating_sub(from) as u64, with: Ink::Nothing });
    }
    // Photos that move have a video inside.
    for from in memmem::find_iter(all, b"ftyp").filter(|at| *at >= 12).map(|at| at - 4) {
        if let Some(len) = mp4_len(&all[from..]) {
            blots.extend(in_video(Cursor::new(&all[from..from + len]), from as u64, len as u64)?);
        }
    }
    Ok(blots)
}

/// The part about satellites, wherever it is in what the camera has noted.
fn in_exif(all: &[u8], base: usize, two: fn([u8; 2]) -> u16, four: fn([u8; 4]) -> u32, blots: &mut Vec<Blot>) {
    const SATELLITES: u16 = 0x8825;
    const MOST_ENTRIES: usize = 512;
    let number = |at: usize| Some(usize::from(two(all.get(base + at..)?.first_chunk().copied()?)));
    let long = |at: usize| Some(four(all.get(base + at..)?.first_chunk().copied()?) as usize);
    let entries = |list: usize| {
        let count = number(list).filter(|count| *count <= MOST_ENTRIES).unwrap_or(0);
        (0..count).map(move |entry| list + 2 + entry * 12)
    };
    let Some(first) = long(4) else { return };
    for entry in entries(first).filter(|entry| number(*entry) == Some(usize::from(SATELLITES))) {
        let Some(list) = long(entry + 8) else { continue };
        for entry in entries(list) {
            let (Some(kind), Some(count), Some(at)) = (number(entry + 2), long(entry + 4), long(entry + 8)) else {
                continue;
            };
            let len = count.saturating_mul([0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8][if kind <= 12 { kind } else { 0 }]);
            if len > 4 && base + at < all.len() {
                let len = len.min(all.len() - base - at);
                blots.push(Blot { from: (base + at) as u64, len: len as u64, with: Ink::Nothing });
            }
        }
        let len = 2 + entries(list).count() * 12;
        if base + list + len <= all.len() {
            blots.push(Blot { from: (base + list) as u64, len: len as u64, with: Ink::Nothing });
        }
    }
}

/// `GPSLatitude="59,54.8N"` or `GPSLatitude>59,54.8N<`.
fn in_text(all: &[u8], name: usize) -> Option<Blot> {
    const LONGEST: usize = 256;
    let rest = &all[name..all.len().min(name + LONGEST)];
    let end = rest.iter().position(|byte| !byte.is_ascii_alphanumeric())?;
    let (from, until) = match &rest[end..] {
        [b'=', quote @ (b'"' | b'\''), ..] => (end + 2, *quote),
        [b'>', ..] => (end + 1, b'<'),
        _ => return None,
    };
    let len = rest[from..].iter().position(|byte| *byte == until)?;
    Some(Blot { from: (name + from) as u64, len: len as u64, with: Ink::Spaces })
}

/// Only pictures, sound and what is needed to play them stay. Everything else could be a track of where somebody went,
/// and every maker has another way to write it down. `base` is where the video begins in its file.
fn in_video(mut file: impl Read + Seek, base: u64, len: u64) -> Result<Vec<Blot>> {
    check_index(&mut file, len)?;
    file.rewind()?;
    let mp4 = Mp4::read(&mut file, len).map_err(|error| MediaError::Video(error.to_string()))?;
    let mut keep: Vec<(u64, u64)> = Vec::new();
    for track in mp4.tracks().values() {
        if matches!(&track.trak(&mp4).mdia.hdlr.handler_type.value, b"vide" | b"soun") {
            keep.extend(track.samples.iter().map(|sample| (sample.offset, sample.offset.saturating_add(sample.size))));
        }
    }
    keep.sort_unstable();

    let mut blots = Vec::new();
    let mut add = |from: u64, to: u64, with| {
        if from < to {
            blots.push(Blot { from: base + from, len: to - from, with });
        }
    };
    let mut at = 0;
    // The insides of some parts come after them, so what is around them is walked through as well.
    let mut ends = vec![len];
    while let Some(end) = ends.last().copied() {
        let Some(part) = Part::read(&mut file, at, end)? else {
            at = end;
            ends.pop();
            continue;
        };
        let is_inside = ends.len() > 1;
        match &part.kind {
            b"moov" | b"trak" | b"mdia" | b"minf" => {
                ends.push(part.end);
                at = part.inside;
                continue;
            }
            b"udta" | b"meta" | b"uuid" => {
                add(part.from + 4, part.from + 8, Ink::Free);
                add(part.inside, part.end, Ink::Nothing);
            }
            b"mdat" => {
                let mut from = part.inside;
                let first = keep.partition_point(|(_, stop)| *stop <= part.inside);
                for (start, stop) in keep[first..].iter().take_while(|(start, _)| *start < part.end) {
                    add(from, *start, Ink::Nothing);
                    from = from.max(*stop);
                }
                add(from, part.end, Ink::Nothing);
            }
            b"ftyp" | b"moof" | b"sidx" | b"mfra" | b"styp" => {}
            _ if !is_inside => add(part.inside, part.end, Ink::Nothing),
            _ => {}
        }
        at = part.end;
    }
    Ok(blots)
}

/// Videos are made of parts with a length and a name.
struct Part {
    from: u64,
    kind: [u8; 4],
    inside: u64,
    end: u64,
}

impl Part {
    fn read(file: &mut (impl Read + Seek), from: u64, end: u64) -> Result<Option<Self>> {
        if from + 8 > end {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(from))?;
        let mut head = [0; 8];
        file.read_exact(&mut head)?;
        let [a, b, c, d, kind @ ..] = head;
        let (len, inside) = match u32::from_be_bytes([a, b, c, d]) {
            0 => (end - from, from + 8),
            1 if from + 16 <= end => {
                let mut long = [0; 8];
                file.read_exact(&mut long)?;
                (u64::from_be_bytes(long), from + 16)
            }
            len => (u64::from(len), from + 8),
        };
        let stop = from.saturating_add(len);
        Ok((stop >= inside && stop <= end).then_some(Self { from, kind, inside, end: stop }))
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::*;
    use crate::{Film, facts, moving::hidden_video, sounds};

    fn cleaned(name: &str) -> (Vec<u8>, Vec<u8>) {
        let before = fs::read(Path::new("tests/samples").join(name)).unwrap();
        let blots = blots(Cursor::new(&before)).unwrap().unwrap();
        let mut after = before.clone();
        blot(&mut after, 0, &blots);
        // In small pieces it has to come out the same.
        let mut pieces = before.clone();
        for (n, piece) in pieces.chunks_mut(7).enumerate() {
            blot(piece, n as u64 * 7, &blots);
        }
        assert!(pieces == after);
        (before, after)
    }

    fn says(all: &[u8], word: &str) -> bool {
        memmem::find(all, word.as_bytes()).is_some()
    }

    #[test]
    fn nobody_learns_where_it_was() {
        let folder = std::env::temp_dir().join(format!("unplaced-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for name in ["placed.jpg", "placed.mov"] {
            let (before, after) = cleaned(name);
            let place = facts(&Path::new("tests/samples").join(name)).place.expect(name);
            assert!((place.0 - 59.91).abs() < 0.01 && (place.1 - 10.75).abs() < 0.01);
            assert!(says(&before, "59.9139"));
            for word in ["59.9139", "10.7522", "59,54", "10,45", "Oslo"] {
                assert!(!says(&after, word), "{word} in {name}");
            }
            let file = folder.join(name);
            fs::write(&file, &after).unwrap();
            let (now, was) = (facts(&file), facts(&Path::new("tests/samples").join(name)));
            assert_eq!(now, crate::Facts { place: None, ..was }, "{name}");
        }
        assert!(hidden_video(&folder.join("placed.jpg")).is_some());
        assert!(image::open(folder.join("placed.jpg")).is_ok());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn everything_else_stays() {
        for name in ["h264.mp4", "hevc.mov", "hlg.mov", "turned.mov", "live.mov", "placed.mov"] {
            let (before, after) = cleaned(name);
            let (was, now) = (Film::open(Cursor::new(&before)).unwrap(), Film::open(Cursor::new(&after)).unwrap());
            assert_eq!((was.size(), was.seconds()), (now.size(), now.seconds()));
            let films = was.parts().iter().flat_map(|part| &part.samples).copied();
            let heard = sounds(Cursor::new(&after)).unwrap().into_iter().flat_map(|(_, samples)| samples);
            for sample in films.chain(heard) {
                let place = sample.from as usize..sample.from as usize + sample.size;
                assert!(before[place.clone()] == after[place], "{name}");
            }
        }
        let (before, after) = cleaned("phone.heic");
        assert!(before == after);
    }
}
