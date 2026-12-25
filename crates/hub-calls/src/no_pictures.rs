//! Stands in for `pictures` where this app cannot film or show anything yet. Calls have sound only. Made-up pictures are
//! only as large as real ones, which is enough to see how much of them gets through.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use hub_call::{keys::Kind, talk::Picture};
use hub_video::{Coding, Image, Offer};
use uuid::Uuid;

use crate::{Trouble, Views, engine::Input};

/// So many made-up pictures there are in a second.
const PACE: u32 = 60;

pub fn offers(_: Option<isize>) -> Vec<Offer> {
    Vec::new()
}

pub fn glimpse(_: &str, _: u32, _: u32) -> Option<Image> {
    None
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
    Pretend(Option<std::path::PathBuf>),
}

/// A whole picture is so many times as large as one that builds on others.
const WHOLE: u32 = 8;

/// One size of the picture.
#[derive(Default)]
struct Size {
    /// How many bits a second it may use.
    bits: AtomicU32,
    /// Whether the next one has to build on no other.
    whole: AtomicBool,
}

/// The large and the small picture.
pub struct Sending(Arc<[Size; 2]>);

impl Sending {
    pub fn start(
        call: Uuid,
        kind: Kind,
        source: Source,
        joined: Instant,
        inputs: &mpsc::Sender<Input>,
        _: &Views,
    ) -> Self {
        let sizes = Arc::<[Size; 2]>::default();
        let trouble = match source {
            Source::Screen(_) => Some(Trouble::NoScreen),
            Source::Camera(_) => Some(Trouble::NoCamera),
            Source::Pretend(_) => None,
        };
        match trouble {
            Some(_) => _ = inputs.send(Input::NoPictures(call, kind, trouble)),
            None => {
                let (sizes, inputs) = (Arc::downgrade(&sizes), inputs.clone());
                thread::spawn(move || {
                    // As long as a graphics card takes to get ready.
                    thread::sleep(Duration::from_millis(300));
                    _ = inputs.send(Input::Wants(call, kind, 12_000_000));
                    // Ends with the call, or when nobody films any more.
                    while let Some([large, small]) = sizes.upgrade().as_deref() {
                        thread::sleep(Duration::from_secs(1) / PACE);
                        for (kind, size) in [(kind, large), (Kind::Small, small)] {
                            let bits = size.bits.load(Relaxed);
                            let is_whole = bits > 0 && size.whole.swap(false, Relaxed);
                            let times = if is_whole { WHOLE } else { 1 };
                            let data = vec![7; (bits / 8 / PACE * times) as usize];
                            let back = u8::from(!is_whole);
                            let picture = Picture { at: joined.elapsed(), back, coding: Coding::H264, data };
                            if bits > 0 && inputs.send(Input::Shown(call, kind, picture)).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
        }
        Self(sizes)
    }

    pub fn tune(&self, kind: Kind, bits: u32, _: bool, _: Option<u32>) {
        self.size(kind).bits.store(bits, Relaxed);
    }

    pub fn show_to(&self, _: &[Coding]) {}

    fn size(&self, kind: Kind) -> &Size {
        &self.0[usize::from(kind == Kind::Small)]
    }

    pub fn want_whole(&self, kind: Kind) {
        self.size(kind).whole.store(true, Relaxed);
    }

    pub fn begin(&self, kind: Kind) {
        self.want_whole(kind);
    }
}

pub struct Opening;

impl Opening {
    pub fn start(_: Uuid, _: u16, _: &mpsc::Sender<Input>, _: &Views) -> Self {
        Self
    }

    pub fn open(&self, _: Kind, _: Picture, _: Instant) {}
}
