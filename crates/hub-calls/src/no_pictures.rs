//! Stands in for `pictures` where this app cannot film or show anything yet. Calls have sound only. Made-up pictures are
//! only as large as real ones, which is enough to see how much of them gets through.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use hub_call::{keys::Kind, talk::Picture};
use hub_video::Coding;
use uuid::Uuid;

use crate::{Place, Trouble, Views, engine::Input};

/// So many made-up pictures there are in a second.
const PACE: u32 = 60;

#[derive(Default)]
pub struct Showing;

impl Showing {
    pub fn set(&self, _: Place, _: u32, _: u32) {}
}

pub fn screens() -> Vec<hub_video::Choice> {
    Vec::new()
}

pub fn cameras() -> Vec<hub_video::Choice> {
    Vec::new()
}

pub fn warm_up() {}

pub fn opens() -> Vec<Coding> {
    Vec::new()
}

#[expect(dead_code, reason = "used where there are cameras")]
pub enum Source {
    Camera(Option<String>),
    Screen(String),
    Pretend,
}

pub struct Sending(Arc<AtomicU32>);

impl Sending {
    pub fn start(
        call: Uuid,
        kind: Kind,
        source: Source,
        joined: Instant,
        _: &[Coding],
        inputs: &mpsc::Sender<Input>,
        _: &Views,
    ) -> Self {
        let bits = Arc::new(AtomicU32::new(0));
        let trouble = match source {
            Source::Screen(_) => Some(Trouble::NoScreen),
            Source::Camera(_) => Some(Trouble::NoCamera),
            Source::Pretend => None,
        };
        match trouble {
            Some(trouble) => _ = inputs.send(Input::NoPictures(call, kind, trouble)),
            None => {
                let (bits, inputs) = (Arc::downgrade(&bits), inputs.clone());
                thread::spawn(move || {
                    // As long as a graphics card takes to get ready.
                    thread::sleep(Duration::from_millis(300));
                    _ = inputs.send(Input::Wants(call, kind, 12_000_000));
                    // Ends with the call, or when nobody films any more.
                    while let Some(bits) = bits.upgrade().map(|bits| bits.load(Relaxed)) {
                        thread::sleep(Duration::from_secs(1) / PACE);
                        let picture =
                            Picture { at: joined.elapsed(), back: 0, data: vec![7; (bits / 8 / PACE) as usize] };
                        if bits > 0 && inputs.send(Input::Shown(call, kind, picture)).is_err() {
                            return;
                        }
                    }
                });
            }
        }
        Self(bits)
    }

    pub fn tune(&self, bits: u32, _: bool) {
        self.0.store(bits, Relaxed);
    }

    pub fn want_whole(&self) {}
}

pub struct Opening;

impl Opening {
    pub fn start(_: Uuid, _: &mpsc::Sender<Input>, _: &Views) -> Self {
        Self
    }

    pub fn open(&self, _: Kind, _: Picture, _: Duration) {}
}
