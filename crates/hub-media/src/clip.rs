//! Short videos as pictures for the screen, such as the seconds around a photo that moves.
//!
//! Every part of a video that begins with a whole picture can be decoded without the others, so all processors work at
//! the same time. The pictures stay small, in the colours of the video, until they are shown.

use std::{
    io::Cursor,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use heifer_hevc_dec::SequenceDecoder;
use image::metadata::Orientation;
use memchr::memmem;
use re_mp4::StsdBoxContent;
use rust_h264::{decoder::OrderedDecoder, nal};

use crate::{MediaError, Result, frame::Video};

/// Longer videos would fill the memory. They need a player.
const MAX_SECONDS: f64 = 30.;

/// Decodes in the background from the moment it is opened until it is dropped.
pub struct Clip(Arc<Work>);

struct Work {
    video: Vec<u8>,
    format: Format,
    light: Light,
    turn: Orientation,
    /// The longest side of the pictures, about.
    most: u32,
    seconds: f64,
    pictures: usize,
    parts: Vec<Part>,
    next: AtomicUsize,
    stopped: AtomicBool,
    began: Instant,
    /// When the last picture was done.
    ended: Mutex<Option<Duration>>,
}

/// From one whole picture to the next.
struct Part {
    /// Where the pictures are in the file, in the order in which they are decoded.
    data: Vec<(usize, usize)>,
    /// When they are shown, in order.
    times: Vec<f64>,
    done: Mutex<Done>,
}

#[derive(Default)]
struct Done {
    pictures: Vec<Arc<Shot>>,
    all: bool,
}

enum Format {
    H264 { setup: Vec<u8> },
    Hevc { setup: Vec<u8>, length: usize },
}

/// One picture of a clip.
pub struct Shot {
    pub at: f64,
    width: usize,
    height: usize,
    /// Brightness, and twice colour at half the size.
    planes: [Vec<u8>; 3],
}

impl Clip {
    /// `most` is about how long the longer side needs to be.
    pub fn open(video: Vec<u8>, most: u32) -> Result<Self> {
        let work = Arc::new(Work::new(video, most)?);
        let threads = thread::available_parallelism().map_or(2, |count| count.get()).min(work.parts.len());
        for _ in 0..threads {
            let work = work.clone();
            thread::Builder::new().name("clip".into()).spawn(move || work.run())?;
        }
        Ok(Self(work))
    }

    pub fn seconds(&self) -> f64 {
        self.0.seconds
    }

    /// Whether it can be played from the start without a stop.
    pub fn is_ready(&self) -> bool {
        let done: usize = self.0.parts.iter().map(|part| part.done().pictures.len()).sum();
        let left = self.0.pictures.saturating_sub(done);
        if left == 0 || self.0.is_over() {
            return true;
        }
        let each = self.0.began.elapsed().as_secs_f64() / done.max(1) as f64;
        self.reaches(0.2) && left as f64 * each < self.0.seconds * 0.9
    }

    /// Whether everything until some moment is decoded.
    fn reaches(&self, at: f64) -> bool {
        for part in &self.0.parts {
            let done = part.done();
            if !done.all {
                return done.pictures.last().is_some_and(|last| last.at >= at);
            }
        }
        true
    }

    /// How long it took to decode everything, once it is done.
    pub fn took(&self) -> Option<Duration> {
        *lock(&self.0.ended)
    }

    /// What is to be seen at some moment. `None` if that is not decoded yet.
    pub fn at(&self, at: f64) -> Option<Arc<Shot>> {
        if !self.reaches(at) {
            return None;
        }
        let mut found = None;
        for part in &self.0.parts {
            let done = part.done();
            match done.pictures.partition_point(|shot| shot.at <= at) {
                0 => break,
                count => found = Some(done.pictures[count - 1].clone()),
            }
        }
        found.or_else(|| self.0.parts.iter().find_map(|part| part.done().pictures.first().cloned()))
    }

    /// The size, the right way up, and four bytes for each point: blue, green, red and one that is always full.
    pub fn paint(&self, shot: &Shot) -> (u32, u32, Vec<u8>) {
        let light = &self.0.light;
        let (width, height) = (shot.width, shot.height);
        let place: Box<dyn Fn(usize, usize) -> usize> = match self.0.turn {
            Orientation::Rotate90 => Box::new(move |x, y| x * height + height - 1 - y),
            Orientation::Rotate180 => Box::new(move |x, y| (height - 1 - y) * width + width - 1 - x),
            Orientation::Rotate270 => Box::new(move |x, y| (width - 1 - x) * height + y),
            _ => Box::new(move |x, y| y * width + x),
        };
        let mut all = vec![255; width * height * 4];
        let half = width.div_ceil(2);
        for y in 0..height {
            let bright = &shot.planes[0][y * width..][..width];
            let (u, v) = (&shot.planes[1][y / 2 * half..][..half], &shot.planes[2][y / 2 * half..][..half]);
            for (x, &bright) in bright.iter().enumerate() {
                let color = light.color(bright, u[x / 2], v[x / 2]);
                let at = place(x, y) * 4;
                all[at..at + 3].copy_from_slice(&color);
            }
        }
        let (width, height) = (width as u32, height as u32);
        match self.0.turn {
            Orientation::Rotate90 | Orientation::Rotate270 => (height, width, all),
            _ => (width, height, all),
        }
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        self.0.stopped.store(true, Relaxed);
    }
}

impl Work {
    fn new(data: Vec<u8>, most: u32) -> Result<Self> {
        let video = Video::open(Cursor::new(&data))?;
        let seconds = video.seconds();
        if seconds > MAX_SECONDS {
            return Err(MediaError::Video("it is too long".into()));
        }
        let (track, mp4, turn) = (video.track(), video.index(), video.turn());
        let setup = track.raw_codec_config(mp4).unwrap_or_default();
        let broken = || MediaError::Video("its beginning is missing".into());
        let format = match &track.trak(mp4).mdia.minf.stbl.stsd.contents {
            StsdBoxContent::Avc1(_) => {
                nal::parse_avcc_config(&setup).map_err(|error| MediaError::Video(error.to_string()))?;
                Format::H264 { setup }
            }
            StsdBoxContent::Hvc1(_) | StsdBoxContent::Hev1(_) => hevc(&setup).ok_or_else(broken)?,
            _ => return Err(MediaError::Video("its format is not known".into())),
        };
        let mut parts: Vec<Part> = Vec::new();
        for sample in &track.samples {
            let place = usize::try_from(sample.offset).ok().zip(usize::try_from(sample.size).ok());
            let place = place.and_then(|(at, size)| Some((at, at.checked_add(size)?)));
            let (from, to) = place.filter(|(_, to)| *to <= data.len()).ok_or_else(broken)?;
            if sample.is_sync || parts.is_empty() {
                parts.push(Part { data: Vec::new(), times: Vec::new(), done: Mutex::default() });
            }
            let part = parts.last_mut().ok_or_else(broken)?;
            part.data.push((from, to));
            part.times.push(sample.composition_timestamp as f64 / sample.timescale.max(1) as f64);
        }
        for part in &mut parts {
            part.times.sort_by(f64::total_cmp);
        }
        let (pictures, light) = (track.samples.len(), Light::of(&data, video.size()));
        Ok(Self {
            format,
            light,
            turn,
            most,
            seconds,
            pictures,
            parts,
            video: data,
            next: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            began: Instant::now(),
            ended: Mutex::default(),
        })
    }

    fn run(&self) {
        /// Also tells when something goes wrong, or those who wait would do so forever.
        struct Ends<'a>(&'a Part);
        impl Drop for Ends<'_> {
            fn drop(&mut self) {
                self.0.done().all = true;
            }
        }
        while let Some(part) = self.parts.get(self.next.fetch_add(1, Relaxed)) {
            let _ends = Ends(part);
            match &self.format {
                Format::H264 { setup } => self.h264(part, setup),
                Format::Hevc { setup, length } => self.hevc(part, setup, *length),
            }
        }
        // The others may still be at it.
        if self.is_over() {
            *lock(&self.ended) = Some(self.began.elapsed());
        }
    }

    fn is_over(&self) -> bool {
        self.parts.iter().all(|part| part.done().all)
    }

    fn samples<'a>(&'a self, part: &'a Part) -> impl Iterator<Item = &'a [u8]> {
        part.data.iter().take_while(|_| !self.stopped.load(Relaxed)).map(|(from, to)| &self.video[*from..*to])
    }

    fn h264(&self, part: &Part, setup: &[u8]) {
        let Ok(setup) = nal::parse_avcc_config(setup) else { return };
        let mut decoder = OrderedDecoder::new();
        for unit in setup.sps_nals.iter().chain(&setup.pps_nals) {
            let _ = decoder.decode_nal(unit);
        }
        let keep = |frames: Vec<rust_h264::decoder::Frame>| {
            for frame in frames {
                let (width, height) = (frame.width as usize, frame.height as usize);
                let (half, low) = (frame.chroma_width() as usize, frame.chroma_height() as usize);
                let deep = frame.bit_depth > 8;
                // The upper eight bits of ten.
                let small = |plane: &[u8], at: usize| match deep {
                    true => (u16::from_le_bytes([plane[2 * at], plane[2 * at + 1]]) >> 2) as u8,
                    false => plane[at],
                };
                let sizes = [(width, height), (half, low), (half, low)];
                let planes = [&frame.y, &frame.u, &frame.v];
                self.keep(part, sizes, |plane, at| small(planes[plane], at));
            }
        };
        for sample in self.samples(part) {
            for unit in nal::parse_avcc(sample, setup.length_size) {
                keep(decoder.decode_nal(&unit).unwrap_or_default());
            }
        }
        keep(decoder.flush());
    }

    fn hevc(&self, part: &Part, setup: &[u8], length: usize) {
        let mut decoder = SequenceDecoder::new(Default::default());
        if decoder.add_parameter_sets(setup).is_err() {
            return;
        }
        let keep = |frames: Vec<heifer_hevc_dec::Frame>| {
            for frame in frames {
                let size = |plane: usize| (frame.widths[plane] as usize, frame.heights[plane] as usize);
                let shift = [0, 1, 1].map(|plane: usize| frame.bit_depth[plane] - 8);
                self.keep(part, [size(0), size(1), size(2)], |plane, at| {
                    (frame.planes[plane][at] >> shift[plane]) as u8
                });
            }
        };
        for sample in self.samples(part) {
            // Pictures that need some from before the part are left out.
            keep(decoder.decode_in_display_order(&with_starts(sample, length)).unwrap_or_default());
        }
        keep(decoder.flush());
    }

    /// Makes a picture smaller and keeps it.
    fn keep(&self, part: &Part, sizes: [(usize, usize); 3], point: impl Fn(usize, usize) -> u8) {
        let (width, height) = sizes[0];
        let by = (width.max(height) / self.most.max(1) as usize).max(1);
        let to = ((width / by).max(1), (height / by).max(1));
        let half = (to.0.div_ceil(2), to.1.div_ceil(2));
        let plane = |plane: usize, (width, height): (usize, usize)| {
            let from = sizes[plane];
            if from.0 == 0 || from.1 == 0 {
                return vec![128; width * height];
            }
            // Colours may be there at the full size as well.
            let (across, down) = ((from.0 / width).max(1), (from.1 / height).max(1));
            let count = (across * down) as u32;
            let mut all = Vec::with_capacity(width * height);
            for y in 0..height {
                for x in 0..width {
                    let mut sum = count / 2;
                    for row in 0..down {
                        let row = (y * down + row).min(from.1 - 1) * from.0;
                        for column in 0..across {
                            sum += u32::from(point(plane, row + (x * across + column).min(from.0 - 1)));
                        }
                    }
                    all.push((sum / count) as u8);
                }
            }
            all
        };
        let planes = [plane(0, to), plane(1, half), plane(2, half)];
        let mut done = part.done();
        let Some(&at) = part.times.get(done.pictures.len()) else { return };
        done.pictures.push(Arc::new(Shot { at, width: to.0, height: to.1, planes }));
    }
}

impl Part {
    fn done(&self) -> MutexGuard<'_, Done> {
        lock(&self.done)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// The decoder wants a mark before every unit where videos have a length.
fn with_starts(mut units: &[u8], length: usize) -> Vec<u8> {
    let mut all = Vec::with_capacity(units.len() + 16);
    while let Some((size, rest)) = units.split_at_checked(length) {
        let size = size.iter().fold(0, |size, byte| (size << 8) | usize::from(*byte));
        let Some((unit, rest)) = rest.split_at_checked(size) else { break };
        all.extend([0, 0, 0, 1]);
        all.extend(unit);
        units = rest;
    }
    all
}

fn hevc(setup: &[u8]) -> Option<Format> {
    let length = usize::from(setup.get(21)? & 3) + 1;
    let two = |at: usize| Some(usize::from(u16::from_be_bytes(setup.get(at..at + 2)?.try_into().ok()?)));
    let mut all = Vec::new();
    let mut at = 23;
    for _ in 0..*setup.get(22)? {
        let count = two(at + 1)?;
        at += 3;
        for _ in 0..count {
            let size = two(at)?;
            all.extend([0, 0, 0, 1]);
            all.extend(setup.get(at + 2..at + 2 + size)?);
            at += 2 + size;
        }
    }
    Some(Format::Hevc { setup: all, length })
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

    /// Blue, green and red.
    fn color(&self, bright: u8, u: u8, v: u8) -> [u8; 3] {
        let bright = (f32::from(bright) - self.black) * self.scale;
        let (u, v) = (f32::from(u) - 128., f32::from(v) - 128.);
        let [red, green_u, green_v, blue] = self.parts;
        let color = [bright + blue * u, bright - green_u * u - green_v * v, bright + red * v];
        // Turning into a byte also keeps it between 0 and 255.
        let color = color.map(|part| (part + 0.5) as u8);
        self.vivid.as_ref().map_or(color, |vivid| vivid.fit(color))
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

#[cfg(test)]
mod tests {
    use image::{DynamicImage, RgbImage};

    use super::*;
    use crate::video_still;

    fn clip(name: &str, most: u32) -> Clip {
        let clip = Clip::open(std::fs::read(format!("tests/samples/{name}")).unwrap(), most).unwrap();
        while clip.took().is_none() {
            thread::sleep(Duration::from_millis(5));
        }
        clip
    }

    fn picture(clip: &Clip, at: f64) -> RgbImage {
        let (width, height, color) = clip.paint(&clip.at(at).unwrap());
        let color = color.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0]]).collect();
        RgbImage::from_raw(width, height, color).unwrap()
    }

    #[test]
    fn plays_from_the_first_to_the_last_picture() {
        for (name, limit) in [("h264.mp4", 4.), ("hevc.mov", 4.), ("turned.mov", 4.), ("hlg.mov", 24.)] {
            let clip = clip(name, 1000);
            assert!(clip.is_ready());
            let count: usize = clip.0.parts.iter().map(|part| part.done().pictures.len()).sum();
            assert_eq!(count, clip.0.pictures, "{name}");
            // The same as what is shown while it does not move, at one of the moments.
            let still = std::fs::File::open(format!("tests/samples/{name}")).unwrap();
            let still = video_still(still).unwrap().0.to_rgb8();
            let closest = (0..10)
                .map(|n| {
                    let moving = picture(&clip, clip.seconds() * f64::from(n) / 10.);
                    assert_eq!(moving.dimensions(), still.dimensions(), "{name}");
                    let sum: u32 = moving.iter().zip(still.iter()).map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
                    sum as f32 / still.len() as f32
                })
                .fold(f32::MAX, f32::min);
            assert!(closest < limit, "{name}: {closest}");
        }
    }

    #[test]
    fn small_pictures_for_small_places() {
        let clip = clip("h264.mp4", 64);
        let small = picture(&clip, 0.5);
        assert_eq!(small.dimensions(), (64, 48));
        assert!(DynamicImage::from(small).to_luma8().iter().any(|light| *light > 100));
    }

    #[test]
    fn broken_clips_end() {
        let whole = std::fs::read("tests/samples/hevc.mov").unwrap();
        for at in (0..whole.len()).step_by(61) {
            let mut broken = whole.clone();
            broken[at] ^= 0xff;
            if let Ok(clip) = Clip::open(broken, 1000) {
                let began = Instant::now();
                while !clip.0.is_over() {
                    assert!(began.elapsed() < Duration::from_secs(10), "{at}");
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
        assert!(Clip::open(b"hello".repeat(100), 10).is_err());
    }
}
