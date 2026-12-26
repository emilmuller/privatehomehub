//! What is needed to play a video: where its pictures are, how to decode them, and how to turn them into something a
//! screen can show.
//!
//! A video consists of parts. Each begins with a whole picture and can be decoded without the others.

use std::io::{Read, Seek};

use heifer_hevc_dec::SequenceDecoder;
use image::metadata::Orientation;
use memchr::memmem;
use re_mp4::{StsdBoxContent, TrackKind};
use rust_h264::{decoder::Decoder as H264, nal};

use crate::{MediaError, Result, frame::Video};

/// Pictures with more points than this are made smaller, because painting them takes too long.
const MOST_POINTS: usize = 3_700_000;

/// The index of a video. The video itself can stay where it is.
pub struct Film {
    format: Format,
    light: Light,
    turn: Orientation,
    size: (u32, u32),
    seconds: f64,
    parts: Vec<Part>,
}

/// From one whole picture to the next.
pub struct Part {
    /// In the order in which they are decoded, which is not always the one in which they are shown.
    pub samples: Vec<Sample>,
    /// When its first picture is shown, in seconds.
    pub from: f64,
}

impl Part {
    /// When the picture was first shown that is still there at some moment.
    pub fn shown_at(&self, at: f64) -> f64 {
        self.samples.iter().map(|sample| sample.at).filter(|shown| *shown <= at).fold(self.from, f64::max)
    }
}

/// One picture, as it is in the file.
#[derive(Clone, Copy)]
pub struct Sample {
    pub from: u64,
    pub size: usize,
    /// When it is shown, in seconds.
    pub at: f64,
    /// Once it is decoded, there is a picture for everything in its part before this moment.
    pub until: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    H264,
    Hevc,
    Av1,
}

struct Format {
    kind: Kind,
    /// What decoders need to know before the first picture, with marks between the units.
    marked: Vec<u8>,
    /// How many bytes say how long a unit is.
    length: usize,
}

/// One picture, in the colours of the video, which take less than half of the room.
pub struct Shot {
    pub at: f64,
    width: usize,
    height: usize,
    /// Brightness, and twice colour at half the size.
    planes: [Vec<u8>; 3],
}

/// The sounds of a video, by the number of their track. Phones write the same one down several times.
pub fn sounds(file: impl Read + Seek) -> Result<Vec<(u32, Vec<Sample>)>> {
    /// Sound that is not compressed comes in crumbs. Together they are quicker to read.
    const CRUMB: u64 = 64;
    const TOGETHER: usize = 4096;
    let video = Video::open(file)?;
    let tracks = video.index().tracks().values().filter(|track| track.kind == Some(TrackKind::Audio));
    let sounds = tracks.map(|track| {
        let mut all: Vec<Sample> = Vec::new();
        // Silence is small as well, but not all of it.
        let is_crumbs = track.samples.iter().all(|sample| sample.size <= CRUMB);
        for sample in track.samples.iter().filter(|sample| sample.offset.saturating_add(sample.size) <= video.len()) {
            let (from, size) = (sample.offset, sample.size as usize);
            match all.last_mut() {
                Some(last) if is_crumbs && last.from + last.size as u64 == from && last.size < TOGETHER => {
                    last.size += size;
                }
                _ => {
                    let at = sample.composition_timestamp as f64 / sample.timescale.max(1) as f64;
                    all.push(Sample { from, size, at, until: at });
                }
            }
        }
        (track.track_id, all)
    });
    Ok(sounds.collect())
}

impl Film {
    pub fn open(file: impl Read + Seek) -> Result<Self> {
        let video = Video::open(file)?;
        let (track, mp4, turn) = (video.track(), video.index(), video.turn());
        let format = Format::of(&track.raw_codec_config(mp4).unwrap_or_default(), {
            match &track.trak(mp4).mdia.minf.stbl.stsd.contents {
                StsdBoxContent::Avc1(_) => Kind::H264,
                StsdBoxContent::Hvc1(_) | StsdBoxContent::Hev1(_) => Kind::Hevc,
                StsdBoxContent::Av01(_) => Kind::Av1,
                _ => return Err(MediaError::Video("its format is not known".into())),
            }
        })?;
        let mut parts: Vec<Part> = Vec::new();
        for sample in &track.samples {
            if sample.is_sync || parts.is_empty() {
                parts.push(Part { samples: Vec::new(), from: f64::MAX });
            }
            let part = parts.last_mut().expect("there is one now");
            let is_there = sample.offset.checked_add(sample.size).is_some_and(|end| end <= video.len());
            let size = usize::try_from(sample.size).ok().filter(|_| is_there);
            let size = size.ok_or_else(|| MediaError::Video("a picture is not where it should be".into()))?;
            let at = sample.composition_timestamp as f64 / sample.timescale.max(1) as f64;
            part.samples.push(Sample { from: sample.offset, size, at, until: f64::MAX });
            part.from = part.from.min(at);
        }
        for part in &mut parts {
            let mut first = f64::MAX;
            for sample in part.samples.iter_mut().rev() {
                sample.until = first;
                first = first.min(sample.at);
            }
        }
        let light = Light::of(video.head(), video.size());
        Ok(Self { format, light, turn, size: video.size(), seconds: video.seconds(), parts })
    }

    pub fn seconds(&self) -> f64 {
        self.seconds
    }

    /// The right way up.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The size before it is turned.
    pub fn filmed(&self) -> (u32, u32) {
        match self.turn {
            Orientation::Rotate90 | Orientation::Rotate270 => (self.size.1, self.size.0),
            _ => self.size,
        }
    }

    pub fn kind(&self) -> Kind {
        self.format.kind
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The part to begin with to see what is shown at some moment.
    pub fn part_at(&self, at: f64) -> usize {
        self.parts.partition_point(|part| part.from <= at).saturating_sub(1)
    }

    /// By how much pictures are made smaller, so that their longer side has about `most` points.
    pub fn smaller(&self, most: u32) -> usize {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let mut by = (width.max(height) / most.max(1) as usize).max(1);
        while (width / by) * (height / by) > MOST_POINTS {
            by += 1;
        }
        by
    }

    /// Decodes with the processor.
    pub fn decoder(&self, most: u32) -> Result<Decoder<'_>> {
        let codec = match self.format.kind {
            Kind::H264 => Codec::H264(Box::new(H264::new())),
            Kind::Hevc => Codec::Hevc(Box::new(SequenceDecoder::new(Default::default()))),
            Kind::Av1 => return Err(MediaError::Video("only graphics cards can play its format".into())),
        };
        Ok(Decoder { film: self, codec, by: self.smaller(most), from: 0., layers: 0 })
    }

    /// A picture in the form in which decoders of a system want it. The first of a part brings what they need to know.
    pub fn marked(&self, sample: &[u8], is_first: bool) -> Vec<u8> {
        let mut all = if is_first { self.format.marked.clone() } else { Vec::new() };
        match self.format.kind {
            Kind::Av1 => all.extend(sample),
            Kind::H264 | Kind::Hevc => mark(sample, self.format.length, &mut all),
        }
        all
    }

    /// The size, the right way up, and four bytes for each point: blue, green, red and one that is always full.
    pub fn paint(&self, shot: &Shot) -> (u32, u32, Vec<u8>) {
        let (width, height) = (shot.width, shot.height);
        // Where the first point goes, and how far it is from there to the next one and to the next row.
        let (wide, high) = (width as isize, height as isize);
        let (first, next, down) = match self.turn {
            Orientation::Rotate90 => (high - 1, high, -1),
            Orientation::Rotate180 => (wide * high - 1, -1, -wide),
            Orientation::Rotate270 => ((wide - 1) * high, -high, 1),
            _ => (0, 1, wide),
        };
        let mut all = vec![[255; 4]; width * height];
        let half = width.div_ceil(2);
        for y in 0..height {
            let bright = &shot.planes[0][y * width..][..width];
            let (u, v) = (&shot.planes[1][y / 2 * half..][..half], &shot.planes[2][y / 2 * half..][..half]);
            let start = first + y as isize * down;
            if next == 1 {
                self.light.row(bright, u, v, all[start as usize..][..width].iter_mut());
            } else if next > 0 {
                self.light.row(bright, u, v, all[start as usize..].iter_mut().step_by(next as usize));
            } else {
                self.light.row(bright, u, v, all[..=start as usize].iter_mut().rev().step_by(-next as usize));
            }
        }
        let (width, height) = (width as u32, height as u32);
        match self.turn {
            Orientation::Rotate90 | Orientation::Rotate270 => (height, width, all.into_flattened()),
            _ => (width, height, all.into_flattened()),
        }
    }
}

/// Decodes one part after the other with the processor. Every picture is ready as soon as it went in.
pub struct Decoder<'a> {
    film: &'a Film,
    codec: Codec,
    by: usize,
    /// Pictures from before this are not made, only what others build on.
    from: f64,
    /// The highest layer of pictures so far. Nothing builds on those in it.
    layers: u8,
}

enum Codec {
    H264(Box<H264>),
    Hevc(Box<SequenceDecoder>),
}

impl Decoder<'_> {
    /// Forgets everything. Comes before the first picture of a part. Pictures from before `from` are left out.
    pub fn begin(&mut self, from: f64) {
        self.from = from;
        self.layers = 0;
        // Whatever is broken in it shows with the first picture.
        match &mut self.codec {
            Codec::H264(decoder) => {
                **decoder = H264::new();
                for unit in nal::parse_annex_b(&self.film.format.marked) {
                    let _ = decoder.decode_nal(&unit);
                }
            }
            Codec::Hevc(decoder) => {
                **decoder = SequenceDecoder::new(Default::default());
                let _ = decoder.add_parameter_sets(&self.film.format.marked);
            }
        }
    }

    /// Decodes one picture. In a `hurry`, pictures on which no others build are left out.
    pub fn put(&mut self, data: &[u8], at: f64, hurry: bool) -> Option<Shot> {
        let length = self.film.format.length;
        let hurry = hurry || at < self.from;
        // Broken pictures are left out, and what builds on them looks a little wrong until the next whole one.
        match &mut self.codec {
            Codec::H264(decoder) => {
                let units = nal::parse_avcc(data, length);
                if hurry && units.iter().all(|unit| unit.nal_ref_idc == 0) {
                    return None;
                }
                for unit in &units {
                    let _ = decoder.decode_nal(unit);
                }
                let frame = decoder.flush().filter(|_| at >= self.from)?;
                Some(shot_of_h264(&frame, at, self.by))
            }
            Codec::Hevc(decoder) => {
                let (kind, layer) = hevc_picture(data, length)?;
                // These need pictures from before the part.
                if matches!(kind, 8 | 9) {
                    return None;
                }
                self.layers = self.layers.max(layer);
                if hurry && kind < 15 && kind % 2 == 0 && layer == self.layers {
                    return None;
                }
                let mut marked = Vec::with_capacity(data.len() + 16);
                mark(data, length, &mut marked);
                let frame = decoder.decode_or_skip(&marked).ok()?.filter(|_| at >= self.from)?;
                Some(shot_of_hevc(&frame, at, self.by))
            }
        }
    }
}

fn shot_of_h264(frame: &rust_h264::decoder::Frame, at: f64, by: usize) -> Shot {
    let half = (frame.chroma_width() as usize, frame.chroma_height() as usize);
    let sizes = [(frame.width as usize, frame.height as usize), half, half];
    let planes = [&frame.y, &frame.u, &frame.v];
    let deep = u32::from(frame.bit_depth).saturating_sub(8);
    if deep > 0 {
        Shot::new(at, sizes, by, |plane, x, y| {
            let (at, plane) = (y * sizes[plane].0 + x, planes[plane]);
            (u16::from_le_bytes([plane[2 * at], plane[2 * at + 1]]) >> deep) as u8
        })
    } else {
        Shot::new(at, sizes, by, |plane, x, y| planes[plane][y * sizes[plane].0 + x])
    }
}

fn shot_of_hevc(frame: &heifer_hevc_dec::Frame, at: f64, by: usize) -> Shot {
    let sizes = [0, 1, 2].map(|plane| (frame.widths[plane] as usize, frame.heights[plane] as usize));
    let shift = [0, 1, 1].map(|plane: usize| frame.bit_depth[plane] - 8);
    Shot::new(at, sizes, by, |plane, x, y| (frame.planes[plane][y * sizes[plane].0 + x] >> shift[plane]) as u8)
}

impl Shot {
    /// `point` gives the brightness and the two colours at a place. `by` makes it that much smaller.
    pub fn new(at: f64, sizes: [(usize, usize); 3], by: usize, point: impl Fn(usize, usize, usize) -> u8) -> Self {
        let (width, height) = ((sizes[0].0 / by).max(1), (sizes[0].1 / by).max(1));
        let half = (width.div_ceil(2), height.div_ceil(2));
        let plane = |plane: usize, (width, height): (usize, usize)| {
            let from = sizes[plane];
            if from.0 == 0 || from.1 == 0 {
                return vec![128; width * height];
            }
            // Colours may be there at the full size as well.
            let (across, down) = ((from.0 / width).max(1), (from.1 / height).max(1));
            if (across, down, width, height) == (1, 1, from.0, from.1) {
                return (0..height)
                    .flat_map(|y| (0..width).map(move |x| (x, y)))
                    .map(|(x, y)| point(plane, x, y))
                    .collect();
            }
            let count = (across * down) as u32;
            let mut all = Vec::with_capacity(width * height);
            for y in 0..height {
                for x in 0..width {
                    let mut sum = count / 2;
                    for row in 0..down {
                        let row = (y * down + row).min(from.1 - 1);
                        for column in 0..across {
                            sum += u32::from(point(plane, (x * across + column).min(from.0 - 1), row));
                        }
                    }
                    all.push((sum / count) as u8);
                }
            }
            all
        };
        Self { at, width, height, planes: [plane(0, (width, height)), plane(1, half), plane(2, half)] }
    }

    /// How much memory it takes.
    pub fn bytes(&self) -> usize {
        self.planes.iter().map(Vec::len).sum()
    }
}

impl Format {
    fn of(setup: &[u8], kind: Kind) -> Result<Self> {
        let broken = || MediaError::Video("its beginning is missing".into());
        let (marked, length) = match kind {
            Kind::H264 => {
                let parsed = nal::parse_avcc_config(setup).map_err(|error| MediaError::Video(error.to_string()))?;
                (h264_units(setup).ok_or_else(broken)?, parsed.length_size)
            }
            Kind::Hevc => hevc_units(setup).ok_or_else(broken)?,
            // Four bytes about it come before the units themselves.
            Kind::Av1 => (setup.get(4..).ok_or_else(broken)?.to_vec(), 0),
        };
        Ok(Self { kind, marked, length })
    }
}

/// Puts a mark before every unit, where videos have a length.
fn mark(mut units: &[u8], length: usize, all: &mut Vec<u8>) {
    while let Some((unit, rest)) = next_unit(units, length) {
        all.extend([0, 0, 0, 1]);
        all.extend(unit);
        units = rest;
    }
}

fn next_unit(units: &[u8], length: usize) -> Option<(&[u8], &[u8])> {
    let (size, rest) = units.split_at_checked(length).filter(|_| length > 0)?;
    rest.split_at_checked(size.iter().fold(0, |size, byte| (size << 8) | usize::from(*byte)))
}

/// The kind of the picture in these units, and its layer.
fn hevc_picture(mut units: &[u8], length: usize) -> Option<(u8, u8)> {
    while let Some((unit, rest)) = next_unit(units, length) {
        if let [first, second, ..] = unit
            && (first >> 1) & 63 < 32
        {
            return Some(((first >> 1) & 63, second & 7));
        }
        units = rest;
    }
    None
}

/// Takes `count` units with their length in two bytes and puts marks before them.
fn listed(setup: &[u8], at: &mut usize, count: usize, all: &mut Vec<u8>) -> Option<()> {
    for _ in 0..count {
        let size = usize::from(u16::from_be_bytes(setup.get(*at..*at + 2)?.try_into().ok()?));
        all.extend([0, 0, 0, 1]);
        all.extend(setup.get(*at + 2..*at + 2 + size)?);
        *at += 2 + size;
    }
    Some(())
}

fn h264_units(setup: &[u8]) -> Option<Vec<u8>> {
    let (mut at, mut all) = (6, Vec::new());
    listed(setup, &mut at, usize::from(setup.get(5)? & 31), &mut all)?;
    let count = usize::from(*setup.get(at)?);
    at += 1;
    listed(setup, &mut at, count, &mut all)?;
    Some(all)
}

fn hevc_units(setup: &[u8]) -> Option<(Vec<u8>, usize)> {
    let length = usize::from(setup.get(21)? & 3) + 1;
    let (mut at, mut all) = (23, Vec::new());
    for _ in 0..*setup.get(22)? {
        let count = usize::from(u16::from_be_bytes(setup.get(at + 1..at + 3)?.try_into().ok()?));
        at += 3;
        listed(setup, &mut at, count, &mut all)?;
    }
    Some((all, length))
}

/// How the colours of a video are written down.
struct Light {
    /// How much red comes from V, green from U and from V, and blue from U.
    parts: [f32; 4],
    black: f32,
    scale: f32,
    /// Brighter than ordinary screens and with more colours. They are made to fit.
    vivid: Option<Vivid>,
}

struct Vivid {
    /// From how it is written down to how bright it is.
    light: [f32; 256],
    /// And back, for ordinary screens.
    back: Vec<u8>,
}

impl Light {
    fn of(video: &[u8], (width, height): (u32, u32)) -> Self {
        let note = [&b"colrnclx"[..], b"colrnclc"].into_iter().find_map(|name| memmem::find(video, name));
        let number = |at: usize| Some(u16::from_be_bytes(video.get(at..at + 2)?.try_into().ok()?));
        let note =
            note.and_then(|at| Some((number(at + 8)?, number(at + 10)?, number(at + 12)?, *video.get(at + 14)?)));
        // Without a note, small videos are as on old televisions and all others as on newer ones.
        let old = if width.min(height) >= 720 { 1 } else { 6 };
        let (_, curve, matrix, full) = note.unwrap_or((2, 2, old, 0));
        let is_full = full & 0x80 != 0 && memmem::find(video, b"colrnclx").is_some();
        let (red, blue) = match if matrix == 2 { old } else { matrix } {
            1 => (0.2126, 0.0722),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let green = 1. - red - blue;
        let (black, scale, wide) = if is_full { (0., 1., 1.) } else { (16., 255. / 219., 255. / 224.) };
        let (v, u) = (2. * (1. - red) * wide, 2. * (1. - blue) * wide);
        let parts = [v, u * blue / green, v * red / green, u];
        Self { parts, black, scale, vivid: matches!(curve, 16 | 18).then(|| Vivid::new(curve == 16)) }
    }

    /// Paints a row of points: blue, green and red.
    fn row<'a>(&self, bright: &[u8], u: &[u8], v: &[u8], to: impl Iterator<Item = &'a mut [u8; 4]>) {
        let [red, green_u, green_v, blue] = self.parts;
        let mut to = to;
        for ((bright, u), v) in bright.chunks(2).zip(u).zip(v) {
            let (u, v) = (f32::from(*u) - 128., f32::from(*v) - 128.);
            // The half is for rounding.
            let color = [blue * u, -green_u * u - green_v * v, red * v].map(|part| part + 0.5);
            for (bright, to) in bright.iter().zip(&mut to) {
                let bright = (f32::from(*bright) - self.black) * self.scale;
                // Turning into a byte also keeps it between 0 and 255.
                let color = color.map(|part| (bright + part) as u8);
                let color = self.vivid.as_ref().map_or(color, |vivid| vivid.fit(color));
                to[..3].copy_from_slice(&color);
            }
        }
    }
}

impl Vivid {
    /// The two ways to write down bright videos: one as films do, and one as phones and television do.
    fn new(film: bool) -> Self {
        let light = std::array::from_fn(|n| {
            let written = n as f32 / 255.;
            // 1 is as bright as white paper.
            let bright = if film {
                let root = written.powf(1. / 78.84375);
                10000. / 203. * ((root - 0.8359375).max(0.) / (18.851_562 - 18.6875 * root)).powf(1. / 0.159_301_76)
            } else {
                let scene = if written <= 0.5 {
                    written * written / 3.
                } else {
                    (((written - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.
                };
                scene.powf(1.2) * 1000. / 203.
            };
            // What is brighter than paper gets closer and closer to white.
            if bright <= 0.6 { bright } else { 0.6 + 0.4 * (1. - (-(bright - 0.6) / 0.8).exp()) }
        });
        let back = (0..=4096).map(|n| {
            let bright = n as f32 / 4096.;
            let written = if bright <= 0.003_130_8 { bright * 12.92 } else { 1.055 * bright.powf(1. / 2.4) - 0.055 };
            (written * 255. + 0.5) as u8
        });
        Self { light, back: back.collect() }
    }

    fn fit(&self, color: [u8; 3]) -> [u8; 3] {
        let [blue, green, red] = color.map(|part| self.light[usize::from(part)]);
        // From the colours of new televisions to those of ordinary screens.
        [
            -0.018_151 * red - 0.100_579 * green + 1.118_73 * blue,
            -0.124_55 * red + 1.132_9 * green - 0.008_349 * blue,
            1.660_491 * red - 0.587_641 * green - 0.072_85 * blue,
        ]
        .map(|part| self.back[(part.clamp(0., 1.) * 4096.) as usize])
    }
}
