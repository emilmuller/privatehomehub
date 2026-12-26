//! One picture out of a video.

use std::io::{Read, Seek, SeekFrom};

use image::{DynamicImage, RgbImage, metadata::Orientation};
use re_mp4::{Mp4, Sample, StsdBoxContent, Track, TrackKind};
use rust_h264::{decoder::Decoder, nal};

use crate::{
    MediaError, Previews, Result,
    picture::{heif, shrink},
};

/// Far more than a single picture takes in any video people make.
const MAX_FRAME: u64 = 64 << 20;
const MAX_INDEX: u64 = 64 << 20;

/// Previews of the first picture that shows something. Many videos start in the dark. Only the parts that are needed
/// are read.
pub fn video_previews(video: impl Read + Seek) -> Result<Previews> {
    let mut video = Video::open(video)?;
    let picture = video.still()?;
    shrink(picture, video.turn, None)
}

/// The same picture in full, the right way up, and how many seconds the video takes.
pub fn video_still(video: impl Read + Seek) -> Result<(DynamicImage, f64)> {
    let mut video = Video::open(video)?;
    let mut picture = video.still()?;
    picture.apply_orientation(video.turn);
    Ok((picture, video.seconds()))
}

/// Up to `most` pictures from all over a video, the right way up, each with the second at which it is shown.
pub fn video_stills(video: impl Read + Seek, most: usize) -> Result<Vec<(DynamicImage, f64)>> {
    let mut video = Video::open(video)?;
    let whole: Vec<Sample> = video.track().samples.iter().filter(|sample| sample.is_sync).copied().collect();
    let count = most.min(whole.len());
    let mut trouble = MediaError::Video("there are no pictures in it".into());
    let mut stills = Vec::new();
    // The middle of each part, because many videos begin and end in the dark.
    for sample in (0..count).map(|part| &whole[(2 * part + 1) * whole.len() / (2 * count)]) {
        match video.picture(sample) {
            Ok(mut picture) => {
                picture.apply_orientation(video.turn);
                stills.push((picture, sample.composition_timestamp as f64 / sample.timescale.max(1) as f64));
            }
            Err(error) => trouble = error,
        }
    }
    if stills.is_empty() { Err(trouble) } else { Ok(stills) }
}

/// How much brighter some parts of a picture are than others.
fn contrast(picture: &DynamicImage) -> f32 {
    let small = picture.thumbnail(64, 64).to_luma8();
    let count = small.len() as f32;
    let mean = small.iter().map(|&light| f32::from(light)).sum::<f32>() / count;
    (small.iter().map(|&light| (f32::from(light) - mean).powi(2)).sum::<f32>() / count).sqrt()
}

pub(crate) struct Video<R> {
    file: R,
    len: u64,
    /// The index as it is in the file.
    head: Vec<u8>,
    mp4: Mp4,
    track: u32,
    turn: Orientation,
}

impl<R: Read + Seek> Video<R> {
    pub fn open(mut file: R) -> Result<Self> {
        let len = file.seek(SeekFrom::End(0))?;
        let head = check_index(&mut file, len)?;
        file.rewind()?;
        let mp4 = Mp4::read(&mut file, len).map_err(|error| MediaError::Video(error.to_string()))?;
        let track =
            mp4.tracks().values().find(|track| track.kind == Some(TrackKind::Video) && !track.samples.is_empty());
        let track = track.ok_or_else(|| MediaError::Video("there is no video in it".into()))?;
        // Phones film in one direction and note how they were held.
        let m = &track.trak(&mp4).tkhd.matrix;
        let turn = match (m.a.signum(), m.b.signum(), m.c.signum(), m.d.signum()) {
            (0, 1, -1, 0) => Orientation::Rotate90,
            (-1, 0, 0, -1) => Orientation::Rotate180,
            (0, -1, 1, 0) => Orientation::Rotate270,
            _ => Orientation::NoTransforms,
        };
        let track = track.track_id;
        Ok(Self { file, len, head, mp4, track, turn })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn head(&self) -> &[u8] {
        &self.head
    }

    pub fn index(&self) -> &Mp4 {
        &self.mp4
    }

    pub fn turn(&self) -> Orientation {
        self.turn
    }

    pub fn track(&self) -> &Track {
        &self.mp4.tracks()[&self.track]
    }

    /// The right way up.
    pub fn size(&self) -> (u32, u32) {
        let track = self.track();
        let (width, height) = (u32::from(track.width), u32::from(track.height));
        match self.turn {
            Orientation::Rotate90 | Orientation::Rotate270 => (height, width),
            _ => (width, height),
        }
    }

    pub fn seconds(&self) -> f64 {
        let track = self.track();
        track.duration as f64 / track.timescale.max(1) as f64
    }

    /// A few pictures that can be decoded on their own, from the start and from further on.
    fn candidates(&self) -> Vec<Sample> {
        let whole: Vec<&Sample> = self.track().samples.iter().filter(|sample| sample.is_sync).collect();
        let mut places: Vec<usize> = [0, 1, whole.len() / 10, whole.len() / 3, whole.len() * 2 / 3].into();
        places.retain(|place| *place < whole.len());
        places.sort_unstable();
        places.dedup();
        places.into_iter().map(|place| *whole[place]).collect()
    }

    /// Looks at a few pictures and takes the first that shows something, not turned yet.
    fn still(&mut self) -> Result<DynamicImage> {
        let mut best: Option<(f32, DynamicImage)> = None;
        let mut trouble = MediaError::Video("there are no pictures in it".into());
        for sample in self.candidates() {
            match self.picture(&sample) {
                Ok(picture) => {
                    let contrast = contrast(&picture);
                    if best.as_ref().is_none_or(|(most, _)| contrast > *most) {
                        best = Some((contrast, picture));
                    }
                    if contrast > 40. {
                        break;
                    }
                }
                Err(error) => trouble = error,
            }
        }
        best.map(|(_, picture)| picture).ok_or(trouble)
    }

    fn picture(&mut self, sample: &Sample) -> Result<DynamicImage> {
        if sample.size > MAX_FRAME || sample.offset.saturating_add(sample.size) > self.len {
            return Err(MediaError::Video("a picture is not where it should be".into()));
        }
        let mut data = vec![0; sample.size as usize];
        self.file.seek(SeekFrom::Start(sample.offset))?;
        self.file.read_exact(&mut data)?;

        let track = self.track();
        let setup = track.raw_codec_config(&self.mp4).unwrap_or_default();
        let size = (u32::from(track.width), u32::from(track.height));
        match &track.trak(&self.mp4).mdia.minf.stbl.stsd.contents {
            StsdBoxContent::Avc1(_) => h264(&setup, &data),
            StsdBoxContent::Hvc1(_) | StsdBoxContent::Hev1(_) => heif(&still(Codec::Hevc, &setup, size, &data)),
            StsdBoxContent::Av01(_) => heif(&still(Codec::Av1, &setup, size, &data)),
            _ => Err(MediaError::Video("its format is not known".into())),
        }
    }
}

/// The index of a video is read into memory as a whole, so its size must make sense. Everything else is skipped.
/// Gives the index.
pub(crate) fn check_index(file: &mut (impl Read + Seek), len: u64) -> Result<Vec<u8>> {
    let (mut at, mut index) = (0, Vec::new());
    while at + 8 <= len {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        file.read_exact(&mut head[..8])?;
        let kind: [u8; 4] = [head[4], head[5], head[6], head[7]];
        if at == 0 && ![*b"ftyp", *b"moov", *b"wide", *b"mdat", *b"skip", *b"free"].contains(&kind) {
            return Err(MediaError::Video("it is not MP4 or QuickTime".into()));
        }
        let size = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => len - at,
            1 => {
                file.read_exact(&mut head[8..])?;
                u64::from_be_bytes(head[8..].try_into().expect("eight bytes"))
            }
            size => size.into(),
        };
        if size < 8 || (&kind != b"mdat" && size > MAX_INDEX) {
            return Err(MediaError::Video("its index makes no sense".into()));
        }
        if &kind == b"moov" && index.is_empty() {
            file.seek(SeekFrom::Start(at))?;
            file.take(size).read_to_end(&mut index)?;
        }
        at = at.saturating_add(size);
    }
    Ok(index)
}

fn h264(setup: &[u8], data: &[u8]) -> Result<DynamicImage> {
    let broken = |error: &dyn std::fmt::Display| MediaError::Video(error.to_string());
    let setup = nal::parse_avcc_config(setup).map_err(|error| broken(&error))?;
    let mut decoder = Decoder::new();
    let mut found = None;
    let units = nal::parse_avcc(data, setup.length_size);
    for unit in setup.sps_nals.iter().chain(&setup.pps_nals).chain(&units) {
        found = decoder.decode_nal(unit).map_err(|error| broken(&error))?.or(found);
    }
    let frame = decoder.flush().or(found).ok_or_else(|| broken(&"there is no picture in it"))?;

    // The two ways to write colours down that videos use: one for old small ones, one for all others.
    let [red, green_u, green_v, blue] =
        if frame.height >= 720 { [1.793, 0.213, 0.533, 2.112] } else { [1.596, 0.391, 0.813, 2.018] };
    let depth = f32::from(1_u16 << (frame.bit_depth - 8));
    let (across, down) = (frame.width / frame.chroma_width().max(1), frame.height / frame.chroma_height().max(1));
    let picture = RgbImage::from_fn(frame.width, frame.height, |x, y| {
        let colour = (y / down).min(frame.chroma_height() - 1) * frame.chroma_width()
            + (x / across).min(frame.chroma_width() - 1);
        let light = f32::from(frame.sample(&frame.y, (y * frame.width + x) as usize)) / depth;
        let u = f32::from(frame.sample(&frame.u, colour as usize)) / depth - 128.;
        let v = f32::from(frame.sample(&frame.v, colour as usize)) / depth - 128.;
        let light = 1.164 * (light - 16.);
        // Turning into a byte also keeps it between 0 and 255.
        image::Rgb([light + red * v, light - green_u * u - green_v * v, light + blue * u].map(|it| it.round() as u8))
    });
    Ok(picture.into())
}

#[derive(Clone, Copy)]
enum Codec {
    Hevc,
    Av1,
}

/// A frame of such a video is what a HEIC or AVIF photo is made of, so it becomes one. That way one decoder does all of
/// it, including the colours of videos that are brighter than ordinary ones.
fn still(codec: Codec, setup: &[u8], (width, height): (u32, u32), frame: &[u8]) -> Vec<u8> {
    let (brand, item, setup_name) = match codec {
        Codec::Hevc => (b"heic", b"hvc1", b"hvcC"),
        Codec::Av1 => (b"avif", b"av01", b"av1C"),
    };
    fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let size = 8 + parts.iter().map(|part| part.len()).sum::<usize>();
        [&(size as u32).to_be_bytes()[..], name, &parts.concat()].concat()
    }
    const PLAIN: &[u8] = &[0; 4];
    let start = boxed(b"ftyp", &[brand, &[0; 4], b"mif1", brand]);
    let about = |offset: u32| {
        let handler = boxed(b"hdlr", &[PLAIN, &[0; 4], b"pict", &[0; 13]]);
        let primary = boxed(b"pitm", &[PLAIN, &[0, 1]]);
        let place = boxed(
            b"iloc",
            &[PLAIN, &[0x44, 0, 0, 1, 0, 1, 0, 0, 0, 1], &offset.to_be_bytes(), &(frame.len() as u32).to_be_bytes()],
        );
        let entry = boxed(b"infe", &[&[2, 0, 0, 0], &[0, 1, 0, 0], item, &[0]]);
        let items = boxed(b"iinf", &[PLAIN, &[0, 1], &entry]);
        let size = boxed(b"ispe", &[PLAIN, &width.to_be_bytes(), &height.to_be_bytes()]);
        let properties = boxed(b"ipco", &[&boxed(setup_name, &[setup]), &size]);
        let links = boxed(b"ipma", &[PLAIN, &[0, 0, 0, 1, 0, 1, 2, 0x81, 2]]);
        let properties = boxed(b"iprp", &[&properties, &links]);
        boxed(b"meta", &[PLAIN, &handler, &primary, &place, &items, &properties])
    };
    let offset = start.len() + about(0).len() + 8;
    [start, about(offset as u32), boxed(b"mdat", &[frame])].concat()
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    fn preview(name: &str) -> RgbImage {
        let previews = video_previews(File::open(format!("tests/samples/{name}")).unwrap()).unwrap();
        image::load_from_memory(&previews.sizes[1].1).unwrap().to_rgb8()
    }

    /// How different two pictures are, from 0 to 255.
    fn difference(one: &RgbImage, other: &RgbImage) -> f32 {
        assert_eq!(one.dimensions(), other.dimensions());
        let sum: u32 = one.iter().zip(other.iter()).map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
        sum as f32 / one.len() as f32
    }

    #[test]
    fn all_kinds_of_videos_show_the_same_picture() {
        let hevc = preview("hevc.mov");
        for name in ["h264.mp4", "av1.mp4"] {
            let difference = difference(&hevc, &preview(name));
            assert!(difference < 8., "{name}: {difference}");
        }
        // It is brighter than ordinary ones and made to fit, so it looks a little different.
        let difference = difference(&hevc, &preview("hlg.mov"));
        assert!(difference < 40., "{difference}");
    }

    #[test]
    fn stills_come_from_all_over_a_video() {
        let stills = |most| video_stills(File::open("tests/samples/turned.mov").unwrap(), most).unwrap();
        let (picture, _) = stills(1).pop().unwrap();
        assert!(picture.height() > picture.width(), "it is turned");
        let times: Vec<f64> = stills(4).into_iter().map(|(_, at)| at).collect();
        assert!(!times.is_empty() && times.len() <= 4 && times.is_sorted(), "{times:?}");
    }

    #[test]
    fn videos_are_turned_the_way_they_were_filmed() {
        let turned = image::imageops::rotate270(&preview("turned.mov"));
        assert!(difference(&turned, &preview("h264.mp4")) < 4.);
    }

    #[test]
    fn broken_videos_are_refused() {
        let whole = std::fs::read("tests/samples/hevc.mov").unwrap();
        for end in (0..whole.len()).step_by(97) {
            let _ = video_previews(std::io::Cursor::new(&whole[..end]));
        }
        for at in (0..whole.len()).step_by(23) {
            let mut broken = whole.clone();
            broken[at] ^= 0xff;
            let _ = video_previews(std::io::Cursor::new(broken));
        }
        assert!(video_previews(std::io::Cursor::new(b"hello".repeat(100))).is_err());
    }
}
