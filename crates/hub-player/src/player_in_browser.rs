//! Videos don't play in a browser yet: there are no threads to decode them on. Whoever wants to see one downloads it.

use std::sync::Arc;

use tokio::sync::watch;

use crate::{Image, Status};

pub struct Player(watch::Sender<Option<Arc<Image>>>);

impl Player {
    /// Refuses every video.
    pub fn refusing() -> Self {
        Self(watch::Sender::new(None))
    }

    pub fn play(&self) {}

    pub fn pause(&self) {}

    pub fn go_to(&self, _: f64) {}

    pub fn set_loudness(&self, _: f32) {}

    pub fn status(&self) -> Status {
        Status { refused: true, ..Status::default() }
    }

    pub fn images(&self) -> watch::Receiver<Option<Arc<Image>>> {
        self.0.subscribe()
    }
}
