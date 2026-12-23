//! Plays videos of any length, from anywhere, without having them as a whole.
//!
//! - [`Source`] is where a video comes from. `Lines` reads it in chunks, a little ahead of what is needed.
//! - Threads decode the parts that come next, each another one. Where the graphics card can do that, one is enough.
//! - The sound is the clock, because ears notice what eyes do not. Without a sound it is the clock of the computer.
//!
//! [`Player`] is all that others see. Everything stops when it is dropped.

mod decoding;
#[cfg(windows)]
mod graphics;
mod lines;
mod sound;
mod stage;

use std::{
    sync::{Arc, Mutex, MutexGuard},
    thread,
};

use tokio::sync::watch;

pub use lines::Source;

use lines::Lines;
use stage::Stage;

/// One picture for the screen, the right way up.
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Four bytes for each point: blue, green, red, and one that is always full.
    pub data: Vec<u8>,
    /// Its place in the video, in seconds.
    pub at: f64,
}

/// How it goes at the moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// Where it is, in seconds.
    pub at: f64,
    /// How long it is. 0 until that is known.
    pub seconds: f64,
    /// Up to where it can be played without the hub.
    pub loaded: f64,
    /// Somebody wants it to play. It may still have to wait for something.
    pub playing: bool,
    pub waiting: bool,
    pub ended: bool,
    /// The graphics card decodes it.
    pub graphics: bool,
    /// It cannot be played here. Another program may be able to.
    pub refused: bool,
    /// It does not arrive at the moment.
    pub trouble: Option<String>,
}

pub struct Player {
    stage: Arc<Stage>,
    lines: Arc<Lines>,
    images: watch::Receiver<Option<Arc<Image>>>,
}

impl Player {
    /// Begins to read at once and shows the first picture. `most` is about how many points the longer side of the
    /// pictures needs.
    pub fn open(source: impl Source, most: u32) -> Self {
        let lines = Arc::new(Lines::new(Box::new(source)));
        let stage = Arc::new(Stage::default());
        let (sender, images) = watch::channel(None);
        for _ in 0..2 {
            let lines = lines.clone();
            begin("video-reads", move || lines.read_ahead());
        }
        let (there, from) = (stage.clone(), lines.clone());
        begin("video", move || decoding::run(&there, &from, most, sender));
        let (there, from) = (stage.clone(), lines.clone());
        begin("video-sound", move || sound::run(&there, &from));
        Self { stage, lines, images }
    }

    pub fn play(&self) {
        self.stage.play();
    }

    pub fn pause(&self) {
        self.stage.pause();
    }

    /// Goes to another moment, in seconds. It goes on playing if it did.
    pub fn go_to(&self, at: f64) {
        self.stage.go_to(at);
    }

    /// From 0 to 1.
    pub fn set_loudness(&self, loudness: f32) {
        self.stage.change(|state| state.loudness = loudness);
    }

    pub fn status(&self) -> Status {
        self.stage.status(&self.lines)
    }

    /// The picture to be seen now. Others come as time goes by.
    pub fn images(&self) -> watch::Receiver<Option<Arc<Image>>> {
        self.images.clone()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stage.stop();
        self.lines.stop();
    }
}

fn begin(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(error) = thread::Builder::new().name(name.into()).spawn(work) {
        tracing::error!(%error, "a video cannot be played");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}
