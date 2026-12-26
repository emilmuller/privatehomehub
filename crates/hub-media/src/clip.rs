//! Short videos that are decoded as a whole, such as the seconds around a photo that moves.
//!
//! All processors work at the same time, each on another part of it. The pictures stay small, in the colours of the
//! video, until they are shown.

use std::{
    io::Cursor,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{Film, MediaError, Result, Shot, film::Part};

/// Longer videos would fill the memory. `hub-player` is for them.
const MAX_SECONDS: f64 = 30.;

/// Decodes in the background from the moment it is opened until it is dropped.
pub struct Clip(Arc<Work>);

struct Work {
    video: Vec<u8>,
    film: Film,
    /// The longest side of the pictures, about.
    most: u32,
    pictures: usize,
    done: Vec<Mutex<Done>>,
    next: AtomicUsize,
    stopped: AtomicBool,
    began: Instant,
    /// When the last picture was done.
    ended: Mutex<Option<Duration>>,
}

/// What is decoded of one part.
#[derive(Default)]
struct Done {
    /// In the order in which they are shown.
    pictures: Vec<Arc<Shot>>,
    /// Everything before this moment is there.
    until: f64,
    all: bool,
}

impl Clip {
    /// `most` is about how long the longer side needs to be.
    pub fn open(video: Vec<u8>, most: u32) -> Result<Self> {
        let work = Arc::new(Work::new(video, most)?);
        let threads = thread::available_parallelism().map_or(2, |count| count.get()).min(work.done.len());
        for _ in 0..threads {
            let work = work.clone();
            thread::Builder::new().name("clip".into()).spawn(move || work.run())?;
        }
        Ok(Self(work))
    }

    pub fn seconds(&self) -> f64 {
        self.0.film.seconds()
    }

    /// Whether it can be played from the start without a stop.
    pub fn is_ready(&self) -> bool {
        let done: usize = self.0.done.iter().map(|part| lock(part).pictures.len()).sum();
        let left = self.0.pictures.saturating_sub(done);
        if left == 0 || self.0.is_over() {
            return true;
        }
        let each = self.0.began.elapsed().as_secs_f64() / done.max(1) as f64;
        self.reaches(0.2) && left as f64 * each < self.seconds() * 0.9
    }

    /// Whether everything until some moment is decoded.
    fn reaches(&self, at: f64) -> bool {
        for part in &self.0.done {
            let done = lock(part);
            if !done.all {
                return done.until > at;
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
        for part in &self.0.done {
            let done = lock(part);
            match done.pictures.partition_point(|shot| shot.at <= at) {
                0 => break,
                count => found = Some(done.pictures[count - 1].clone()),
            }
        }
        found.or_else(|| self.0.done.iter().find_map(|part| lock(part).pictures.first().cloned()))
    }

    /// The size, the right way up, and four bytes for each point: blue, green, red and one that is always full.
    pub fn paint(&self, shot: &Shot) -> (u32, u32, Vec<u8>) {
        self.0.film.paint(shot)
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        self.0.stopped.store(true, Relaxed);
    }
}

impl Work {
    fn new(video: Vec<u8>, most: u32) -> Result<Self> {
        let film = Film::open(Cursor::new(&video))?;
        if film.seconds() > MAX_SECONDS {
            return Err(MediaError::Video("it is too long".into()));
        }
        // Tells early if its format cannot be decoded.
        film.decoder(most)?;
        Ok(Self {
            most,
            pictures: film.parts().iter().map(|part| part.samples.len()).sum(),
            done: film.parts().iter().map(|_| Mutex::default()).collect(),
            film,
            video,
            next: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            began: Instant::now(),
            ended: Mutex::default(),
        })
    }

    fn run(&self) {
        /// Also tells when something goes wrong, or those who wait would do so forever.
        struct Ends<'a>(&'a Mutex<Done>);
        impl Drop for Ends<'_> {
            fn drop(&mut self) {
                lock(self.0).all = true;
            }
        }
        loop {
            let next = self.next.fetch_add(1, Relaxed);
            let Some((part, done)) = self.film.parts().get(next).zip(self.done.get(next)) else { break };
            let _ends = Ends(done);
            self.decode(part, done);
        }
        // The others may still be at it.
        if self.is_over() {
            *lock(&self.ended) = Some(self.began.elapsed());
        }
    }

    fn is_over(&self) -> bool {
        self.done.iter().all(|part| lock(part).all)
    }

    fn decode(&self, part: &Part, done: &Mutex<Done>) {
        let Ok(mut decoder) = self.film.decoder(self.most) else { return };
        decoder.begin(0.);
        for sample in part.samples.iter().take_while(|_| !self.stopped.load(Relaxed)) {
            // The film has looked whether they are inside.
            let from = sample.from as usize;
            let shot = decoder.put(&self.video[from..from + sample.size], sample.at, false);
            let mut done = lock(done);
            if let Some(shot) = shot {
                let place = done.pictures.partition_point(|before| before.at <= shot.at);
                done.pictures.insert(place, Arc::new(shot));
            }
            done.until = sample.until;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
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
            let count: usize = clip.0.done.iter().map(|part| lock(part).pictures.len()).sum();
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
