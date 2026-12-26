//! Gives the pictures of the camera the look that the person chose, before anything else happens to them.

use std::{sync::mpsc, thread, time::Duration};

use hub_extras::{Needed, needed};
use hub_looks::{Borrowed, Look, Studio, wgpu};
use hub_video::{Gpu, Handles, Lent, Texture, VideoError};

/// So often effects may fail before they are given up.
const MOST_FAILURES: u32 = 3;

#[derive(Default)]
pub struct Dressing {
    state: State,
    failures: u32,
}

#[derive(Default)]
enum State {
    #[default]
    None,
    /// Takes a second or two, in which the camera goes on. The first time, what finds people has to be downloaded.
    Opening {
        opened: mpsc::Receiver<Result<Studio, String>>,
        _needed: Needed,
    },
    Open {
        studio: Box<Studio>,
        lent: Option<(Lent, Borrowed)>,
    },
}

impl Dressing {
    /// Whether this computer cannot do it.
    pub fn is_given_up(&self) -> bool {
        self.failures >= MOST_FAILURES
    }

    /// Starts everything, so that the first effect somebody chooses is there at once.
    pub fn prepare(&mut self, gpu: &Gpu) {
        if !matches!(self.state, State::None) || self.is_given_up() {
            return;
        }
        let (open, opened) = mpsc::channel();
        let (needed, need) = needed();
        let card = gpu.card_number();
        thread::spawn(move || {
            let studio = || -> Result<Studio, String> {
                let in_words = |error| format!("{error:#}");
                let number = card.map_err(|error| error.to_string())?;
                let gpu = hub_looks::Gpu::with_number(number).map_err(in_words)?;
                Studio::extra(&gpu).wait(need).ok_or("nobody needs it any more")?;
                Studio::open(gpu, wgpu::TextureFormat::Bgra8Unorm).map_err(in_words)
            };
            _ = open.send(studio());
        });
        self.state = State::Opening { opened, _needed: needed };
    }

    /// The picture as others should see it. `None` as long as it can't be shown yet, because it would show the room.
    pub fn dress(
        &mut self,
        gpu: &Gpu,
        picture: Texture,
        look: &Look,
        at: Duration,
    ) -> Result<Option<Texture>, VideoError> {
        if look.is_plain() {
            return Ok(Some(picture));
        }
        let without = |picture| if look.hides() { None } else { Some(picture) };
        if self.is_given_up() {
            return without(picture).map(Some).ok_or(VideoError::None);
        }
        self.prepare(gpu);
        if let State::Opening { opened, .. } = &self.state {
            match opened.try_recv() {
                Ok(Ok(studio)) => {
                    tracing::info!("Effects run on {}", studio.gpu().name);
                    self.state = State::Open { studio: Box::new(studio), lent: None };
                }
                Ok(Err(error)) => self.failed(&error),
                Err(mpsc::TryRecvError::Disconnected) => self.failed("it crashed"),
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let State::Open { studio, lent } = &mut self.state else { return Ok(without(picture)) };
        let dressed = dressed(gpu, studio, lent, &picture, look, at);
        Ok(dressed.map_err(|error| self.failed(&error)).ok().or_else(|| without(picture)))
    }

    /// Begins anew with the next picture, unless it has failed too often.
    fn failed(&mut self, error: &str) {
        tracing::warn!("An effect failed: {error}");
        self.state = State::None;
        self.failures += 1;
    }
}

fn dressed(
    gpu: &Gpu,
    studio: &mut Studio,
    lent: &mut Option<(Lent, Borrowed)>,
    picture: &Texture,
    look: &Look,
    at: Duration,
) -> Result<Texture, String> {
    let size = (picture.width, picture.height);
    if lent.as_ref().is_none_or(|(lent, _)| lent.size() != size) {
        let (new, Handles { given, made, fence }) =
            Lent::new(gpu, size.0, size.1).map_err(|error| format!("nothing can be lent: {error}"))?;
        let borrowed = Borrowed::open(studio.gpu(), size, [&given, &made, &fence]);
        *lent = Some((new, borrowed.map_err(|error| format!("nothing can be borrowed: {error:#}"))?));
    }
    let Some((lent, borrowed)) = lent else { return Err("nothing was lent".into()) };
    let turn = lent.give(picture).map_err(|error| error.to_string())?;
    borrowed.take_turn(studio.gpu(), turn.begin, turn.done).map_err(|error| format!("{error:#}"))?;
    studio.dress(&borrowed.picture, &borrowed.onto, look, at).map_err(|error| format!("{error:#}"))?;
    lent.take(turn).map_err(|error| error.to_string())
}
