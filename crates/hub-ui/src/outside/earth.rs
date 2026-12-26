//! The earth from space, as it is right now: what stands behind the sign-in, and behind Home as long as there is no
//! photo.

use std::{
    cell::Cell,
    f32::consts::TAU,
    rc::Rc,
    sync::{Mutex, PoisonError},
    thread,
    time::Duration,
};

use futures::{FutureExt, channel::oneshot, future::BoxFuture};
use gpui_kit::{App, AppContext, Entity, Window};
use hub_earth::{Camera, Earth, Shot, Spot};
use hub_gpu::Picture;
use image::ImageFormat;
use jiff::Timestamp;
use web_time::Instant;

use crate::{
    home_place,
    live::{Beat, Good, KEEP, Live, Scene as _, TURNING},
    outside::Place,
};

/// Seconds that it takes to arrive when the window opens.
const ARRIVE: f32 = 2.6;
/// Seconds that it takes from there to come close, when somebody signs in.
const DOWN: f32 = 1.1;

/// When somebody came in. Shared between the earth and whoever shows it.
#[derive(Clone, Default)]
pub struct Down(Rc<Cell<Option<Instant>>>);

impl Down {
    /// Close from the first moment.
    pub fn already() -> Self {
        Self(Rc::new(Cell::new(Instant::now().checked_sub(Duration::from_secs_f32(DOWN)))))
    }

    pub fn is_down(&self) -> bool {
        self.0.get().is_some()
    }

    pub fn begin(&self) {
        if !self.is_down() {
            self.0.set(Some(Instant::now()));
        }
    }

    /// How long until it is close enough for something else to take over.
    pub fn until_close(&self) -> Duration {
        let passed = self.0.get().map_or(Duration::ZERO, |then| then.elapsed());
        Duration::from_secs_f32(DOWN * 0.45).saturating_sub(passed)
    }
}

/// Shows it. Look at [`Down`] for when it comes closer.
pub fn show(down: Down, window: &mut Window, cx: &mut App) -> Entity<Live<Earth>> {
    let direct = move |beat: Beat, _: &mut Window, cx: &mut App| {
        let part = |since: f32, takes: f32| if beat.moves { (since / takes).min(1.) } else { 1. };
        let arrived = comes_to_rest(part(beat.shown_for, ARRIVE));
        let down = down.0.get().map_or(0., |then| ease(part(then.elapsed().as_secs_f32(), DOWN)));
        let Place { latitude, longitude } = home_place(cx).unwrap_or_else(Place::of_this_computer);
        let seen = Seen {
            is_wide: beat.size.0 as f32 > beat.size.1 as f32 * 1.05,
            home: Spot { latitude, longitude },
            life: beat.life,
            lean: [beat.lean.x, beat.lean.y],
            arrived,
        };
        let camera = seen.far().towards(seen.near(), down);
        let shot = Shot { size: beat.size, moment: Timestamp::now(), camera, life: beat.life };
        let flies = arrived < 1. || (down > 0. && down < 1.);
        (shot, if flies { Good::Never } else { Good::Moving(TURNING) })
    };
    cx.new(|cx| Live::new(set_up, direct, window, cx).or_show(still).with_stills())
}

/// How somebody sees it. It arrives when a window opens, and moves a little with the pointer.
struct Seen {
    /// Whether there is room beside the words, and not only above them.
    is_wide: bool,
    home: Spot,
    /// Seconds, for whatever moves by itself.
    life: f32,
    /// Where the pointer pulls it, from -1 to 1.
    lean: [f32; 2],
    /// From 0 when it appears to 1.
    arrived: f32,
}

impl Seen {
    /// From where the whole earth is a ball: beside what people fill in, or above it in a narrow window.
    fn far(&self) -> Camera {
        const LENS: f32 = 0.2126;
        let Self { is_wide, home, life, arrived, lean: [right, up] } = *self;
        let (radius, middle) = if is_wide { (1.12, [0.50, -0.30]) } else { (0.95, [0.1, 0.55]) };
        // Back and forth once in nine minutes, and at first from the side.
        let sway = 11. * (life / 540. * TAU).sin() - 38. * (1. - arrived) - 3. * right;
        Camera {
            over: Spot {
                // The home is a little above the middle, where the ball does not bend away yet.
                latitude: (home.latitude * 0.82).clamp(-62., 62.) + f64::from(1.6 * up),
                longitude: home.longitude + f64::from(sway),
            },
            distance: Camera::distance_for(radius * (0.86 + 0.14 * arrived), LENS),
            middle,
            lens: LENS,
            tilt: 0.,
            roll: 14.,
        }
    }

    /// From where the lights of the home are close, and the edge of the earth is an arc.
    fn near(&self) -> Camera {
        let Self { home, life, lean: [right, up], .. } = *self;
        let sway = 5. * (life / 420. * TAU).sin() - 1.2 * right;
        Camera {
            over: Spot {
                latitude: (home.latitude - 23.).clamp(-78., 60.) + f64::from(0.6 * up),
                longitude: home.longitude + f64::from(sway),
            },
            distance: 1.38,
            middle: [0., 0.],
            lens: 0.36,
            tilt: 34.,
            roll: -5.,
        }
    }
}

/// One that was begun before there was a window for it.
static EXPECTED: Mutex<Option<oneshot::Receiver<Earth>>> = Mutex::new(None);

/// Begins to get it ready while there is no window yet, for when it is the first thing that somebody sees.
pub fn expect_earth() {
    let (give, take) = oneshot::channel();
    *EXPECTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(take);
    thread::spawn(move || {
        // If it does not work, whoever wants to see it finds that out as well.
        let Ok(earth) = ready(None) else { return };
        if give.send(earth).is_ok() {
            thread::sleep(KEEP);
            drop(expected());
        }
    });
}

fn expected() -> Option<oneshot::Receiver<Earth>> {
    EXPECTED.lock().unwrap_or_else(PoisonError::into_inner).take()
}

fn set_up(card: Option<String>) -> BoxFuture<'static, anyhow::Result<Earth>> {
    async move {
        if let Some(expected) = expected()
            && let Ok(earth) = expected.await
            && card.as_ref().is_none_or(|card| earth.gpu().name == *card)
        {
            return Ok(earth);
        }
        ready(card.as_deref())
    }
    .boxed()
}

fn ready(card: Option<&str>) -> anyhow::Result<Earth> {
    let earth = Earth::new(Timestamp::now(), card)?;
    earth.gpu().finish()?;
    Ok(earth)
}

/// A picture of it for a computer that cannot draw it, or not yet. This drew it, twice as large:
///
/// ```sh
/// cargo run -p hub-earth --example look -- earth.png 36.1 17 2026-09-21T17:10:00Z 1280x720 1.12 0.5 -0.3 14
/// ```
fn still() -> Option<Picture> {
    let file = include_bytes!("../../pictures/earth.jpg");
    let mut picture = image::load_from_memory_with_format(file, ImageFormat::Jpeg).ok()?.into_rgba8();
    // Blue comes first in a window.
    picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    let size = picture.dimensions();
    Some(Picture { size, bytes: picture.into_raw(), stride: size.0 * 4 })
}

/// Fast at first, then gently to a stop.
fn comes_to_rest(t: f32) -> f32 {
    1. - (1. - t).powi(4)
}

/// Slow at both ends, like everything that is heavy.
fn ease(t: f32) -> f32 {
    if t < 0.5 { 4. * t * t * t } else { 1. - (2. - 2. * t).powi(3) / 2. }
}

#[cfg(test)]
mod tests {
    #[test]
    fn there_is_a_picture_without_a_graphics_card() {
        assert_eq!(super::still().unwrap().size, (640, 360));
    }
}
