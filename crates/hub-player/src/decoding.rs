//! From the bytes of a video to pictures for the screen.

use std::{sync::Arc, thread};

use hub_media::{Decoder, Film, Part, Sample, Shot};
use tokio::sync::watch;

use crate::{
    Image,
    lines::{Lines, Reader},
    stage::Stage,
};

/// Each thread keeps some pictures that others build on, and large ones take a lot of memory.
const MOST_THREADS: usize = 8;
const ROOM: usize = 900 << 20;
const KEPT: usize = 8;

/// Pictures that are ready, and up to which moment there are no others any more.
pub type Ready = (Vec<Shot>, f64);

/// Something that decodes parts of a video, one after the other.
pub trait Decodes {
    /// Comes before the first picture of a part. Nothing before `from` is needed.
    fn begin(&mut self, from: f64);
    fn put(&mut self, data: &[u8], sample: &Sample, hurry: bool) -> Result<Ready, String>;
    /// The last ones of a part.
    fn end(&mut self) -> Result<Vec<Shot>, String>;
}

impl Decodes for Decoder<'_> {
    fn begin(&mut self, from: f64) {
        self.begin(from);
    }

    fn put(&mut self, data: &[u8], sample: &Sample, hurry: bool) -> Result<Ready, String> {
        Ok((self.put(data, sample.at, hurry).into_iter().collect(), sample.until))
    }

    fn end(&mut self) -> Result<Vec<Shot>, String> {
        Ok(Vec::new())
    }
}

/// Opens the video and goes on until everything stops.
pub fn run(stage: &Stage, lines: &Arc<Lines>, most: u32, images: watch::Sender<Option<Arc<Image>>>) {
    let film = match Film::open(Reader::new(lines.clone())) {
        Ok(film) => stage.opened(film),
        Err(error) => {
            tracing::info!(%error, "a video cannot be played here");
            return stage.change(|state| state.refused = true);
        }
    };
    thread::scope(|scope| {
        scope.spawn(move || paint(stage, lines, film, &images));
        #[cfg(windows)]
        match crate::graphics::Graphics::open(film, most) {
            Ok(mut graphics) => {
                stage.change(|state| state.graphics = true);
                match work(stage, lines, film, &mut graphics) {
                    Ok(()) => return,
                    Err(error) => tracing::warn!(%error, "the graphics card gave up on a video"),
                }
                stage.change(|state| state.graphics = false);
            }
            Err(error) => tracing::info!(%error, "the processor has to decode a video"),
        }
        let (width, height) = film.size();
        let room = ROOM / (width as usize * height as usize * 3 * KEPT).max(1);
        let threads = thread::available_parallelism().map_or(2, |count| count.get()).min(MOST_THREADS).min(room.max(1));
        for _ in 0..threads {
            match film.decoder(most) {
                Ok(mut decoder) => {
                    scope.spawn(move || work(stage, lines, film, &mut decoder));
                }
                Err(error) => {
                    tracing::info!(%error, "a video cannot be played here");
                    return stage.change(|state| state.refused = true);
                }
            }
        }
    });
}

fn work(stage: &Stage, lines: &Lines, film: &Film, decoder: &mut dyn Decodes) -> Result<(), String> {
    'jobs: while let Some(job) = stage.job() {
        let part = &film.parts()[job.part];
        if film.part_at(job.from) == job.part {
            play_from(lines, part);
        }
        decoder.begin(part.shown_at(job.from));
        for sample in &part.samples {
            let Some(hurry) = stage.goes_on(&job) else { continue 'jobs };
            let Ok(data) = lines.read(sample.from..sample.from + sample.size as u64) else { return Ok(()) };
            let (shots, until) = decoder.put(&data, sample, hurry).inspect_err(|_| stage.give_back(&job))?;
            if !stage.take(&job, shots, until) {
                continue 'jobs;
            }
        }
        let shots = decoder.end().inspect_err(|_| stage.give_back(&job))?;
        if stage.take(&job, shots, f64::MAX) {
            stage.done(&job);
        }
    }
    Ok(())
}

/// Has everything from this part on read ahead.
fn play_from(lines: &Lines, part: &Part) {
    if let Some(first) = part.samples.first() {
        lines.play_from(first.from);
    }
}

/// Gives every picture its colours when its time has come.
fn paint(stage: &Stage, lines: &Lines, film: &Film, images: &watch::Sender<Option<Arc<Image>>>) {
    let mut last = None;
    while let Some((which, shot)) = stage.shot(last) {
        last = Some(which);
        play_from(lines, &film.parts()[film.part_at(shot.at)]);
        let (width, height, data) = film.paint(&shot);
        images.send_replace(Some(Arc::new(Image { width, height, data, at: shot.at })));
    }
}
