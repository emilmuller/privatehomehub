//! Plays with threads of its own, which end when the player is dropped.

use std::{
    sync::{Arc, Mutex, MutexGuard},
    thread,
};

use tokio::sync::watch;

use crate::{
    Image, Status, decoding,
    lines::{Lines, Source},
    sound,
    stage::Stage,
};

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

pub(crate) fn begin(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(error) = thread::Builder::new().name(name.into()).spawn(work) {
        tracing::error!(%error, "a video cannot be played");
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}
