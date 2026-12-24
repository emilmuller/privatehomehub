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

use crate::{Trouble, Views, engine::Input};

/// So many made-up pictures there are in a second.
const PACE: u32 = 60;

pub fn screens() -> Vec<hub_video::Choice> {
    Vec::new()
}

pub fn cameras() -> Vec<hub_video::Choice> {
    Vec::new()
}

pub fn warm_up() {}

pub fn opens() -> Vec<Coding> {
    // Nothing is shown, so anything will do.
    Coding::ALL.into()
}

#[expect(dead_code, reason = "used where there are cameras")]
pub enum Source {
    Camera(Option<String>),
    Screen(String),
    Pretend,
}

/// How many bits a second the large and the small picture may use.
pub struct Sending(Arc<[AtomicU32; 2]>);

impl Sending {
    pub fn start(
        call: Uuid,
        kind: Kind,
        source: Source,
        joined: Instant,
        inputs: &mpsc::Sender<Input>,
        _: &Views,
    ) -> Self {
        let bits = Arc::new([AtomicU32::new(0), AtomicU32::new(0)]);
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
                    while let Some(bits) = bits.upgrade().map(|bits| [bits[0].load(Relaxed), bits[1].load(Relaxed)]) {
                        thread::sleep(Duration::from_secs(1) / PACE);
                        for (kind, bits) in [(kind, bits[0]), (Kind::Small, bits[1])] {
                            let data = vec![7; (bits / 8 / PACE) as usize];
                            let picture = Picture { at: joined.elapsed(), back: 0, data };
                            if bits > 0 && inputs.send(Input::Shown(call, kind, picture)).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
        }
        Self(bits)
    }

    pub fn tune(&self, kind: Kind, bits: u32, _: bool, _: Option<u32>) {
        self.0[usize::from(kind == Kind::Small)].store(bits, Relaxed);
    }

    pub fn show_to(&self, _: &[Coding]) {}

    pub fn want_whole(&self, _: Kind) {}

    pub fn begin(&self, _: Kind) {}
}

pub struct Opening;

impl Opening {
    pub fn start(_: Uuid, _: u16, _: &mpsc::Sender<Input>, _: &Views) -> Self {
        Self
    }

    pub fn open(&self, _: Kind, _: Picture, _: Duration) {}
}
