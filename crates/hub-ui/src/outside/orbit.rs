//! The earth from space, for as long as there is no photo to show. It moves slowly while somebody looks at it, stands
//! still when nobody does, and comes down to the home when somebody comes in.

use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use futures::{
    FutureExt, StreamExt,
    channel::{mpsc, oneshot},
    select_biased,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Bounds, ContentMask, Context, DevicePixels, DynamicTexture, Pixels, Point, RenderImage, Size, Task, Window, canvas,
    point, px,
};
use hub_earth::{Camera, Earth, Picture, Shot, Spot};
use image::{Frame, RgbaImage};
use jiff::Timestamp;

use super::{Backdrop, sky::Place};
use crate::{motion::settle, style::Outside, system::wants_motion};

/// While it only drifts, so little changes that more would be a waste.
const DRIFTING: Duration = Duration::from_millis(50);
/// While it follows the pointer or flies.
const FLYING: Duration = Duration::from_millis(16);
/// While it stands still, for the sun.
const STILL: Duration = Duration::from_secs(60);
/// The same while another window is in front.
const BEHIND: Duration = Duration::from_secs(600);
/// How long the graphics card keeps the maps of the earth when nobody sees it. They are large, and other programs may
/// need the room.
const KEEP: Duration = Duration::from_secs(20);
/// How long it takes to come closer when the window opens.
const ARRIVE: f32 = 2.6;
/// How long it takes from there down to the home.
const DOWN: f32 = 1.1;
/// Seconds after which it calms down, if nothing happens in the window, and how fast it moves from then on.
const CALM: f32 = 6.;
const CALMLY: f32 = 0.25;
/// Seconds after which nobody looks any more.
const PATIENCE: f32 = 120.;
/// A graphics card that needs longer than this for a picture gets one with fewer pixels while everything moves, so that
/// it does not have to work hard for something this quiet.
const AT_EASE: Duration = Duration::from_millis(12);
/// But no fewer than this part of the width, because the clouds would look out of focus.
const FEWEST: f32 = 0.6;
/// A computer that needs longer even so has no graphics card worth the name, and shows a still picture.
const SLOW: Duration = Duration::from_millis(45);
/// How many pictures in a row have to be that slow, because every computer is busy with something else now and then.
const TOO_MANY: u32 = 12;
/// More pixels than this nobody sees while everything moves.
const LARGEST: f32 = 3_700_000.;

/// See [`expect_earth`].
static EXPECTED: Mutex<Option<oneshot::Receiver<Earth>>> = Mutex::new(None);

/// Begins to get the earth ready while there is no window yet, for when it is the first thing that somebody sees.
pub fn expect_earth() {
    let (give, take) = oneshot::channel();
    *EXPECTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(take);
    thread::spawn(move || {
        // If it does not work, whoever wants to see it finds that out as well.
        let Ok(earth) = Earth::new(Timestamp::now(), None) else { return };
        if give.send(earth).is_ok() {
            thread::sleep(KEEP);
            drop(expected());
        }
    });
}

fn expected() -> Option<oneshot::Receiver<Earth>> {
    EXPECTED.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// The earth, drawn by the graphics card that draws the window.
async fn get_ready(card: Option<String>) -> Option<Earth> {
    if let Some(expected) = expected()
        && let Ok(earth) = expected.await
        && card.as_ref().is_none_or(|card| earth.card() == card)
    {
        return Some(earth);
    }
    Earth::new(Timestamp::now(), card.as_deref())
        .inspect_err(|error| tracing::warn!(%error, "the earth cannot be drawn here"))
        .ok()
}

pub(super) struct Orbit {
    texture: Option<(DynamicTexture, Size<DevicePixels>)>,
    /// What the window looks like out of focus is made from this from time to time.
    pub still: Option<Arc<RenderImage>>,
    still_at: Option<Instant>,
    /// Since when it is there.
    began: Option<Instant>,
    /// Since when it comes down.
    down: Option<Instant>,
    /// Seconds that it has moved for, and how fast it does now, from 0 to 1.
    life: f32,
    pace: f32,
    last: Instant,
    /// Where the pointer pulls it, from -1 to 1, and where it is by now.
    pull: Point<f32>,
    lean: Point<f32>,
    touched: Instant,
    /// Pictures in a row that took too long.
    slow: u32,
    /// How many of the pixels in a line it draws while it moves, from 0 to 1.
    detail: f32,
    wake: mpsc::UnboundedSender<()>,
    _drawing: Task<()>,
}

impl Orbit {
    pub fn new(window: &mut Window, cx: &mut Context<Backdrop>) -> Self {
        let (wake, mut woken) = mpsc::unbounded();
        let drawing = cx.spawn_in(window, async move |this, cx| {
            let mut kept = None;
            // The first picture takes longer everywhere, and the second one tells how fast this computer is.
            let mut rehearsals = 2;
            loop {
                let mut earth: Earth = match kept.take() {
                    Some(earth) => earth,
                    None => {
                        let Ok(card) = this.update_in(cx, |_, window, _| window.gpu_specs()) else { break };
                        let ready = get_ready(card.map(|card| card.device_name));
                        let Some(earth) = cx.background_executor().spawn(ready).await else { break };
                        earth
                    }
                };
                let next = this.update_in(cx, |this, window, cx| {
                    let outside = Outside::get(cx).place;
                    this.orbit.as_mut().map(|orbit| orbit.next(outside, window))
                });
                let Ok(Some((shot, wait))) = next else { break };
                let started = Instant::now();
                let drawn = cx.background_executor().spawn(async move { (earth.draw(&shot), earth) });
                let (picture, earth) = drawn.await;
                let picture = match picture {
                    Ok(picture) => picture,
                    Err(error) => {
                        // Such as after the driver was updated. The last picture stays.
                        tracing::warn!(%error, "the earth could not be drawn");
                        break;
                    }
                };
                let took = started.elapsed();
                let shown = this.update_in(cx, |this, window, cx| {
                    let Some(orbit) = &mut this.orbit else { return };
                    match rehearsals {
                        0 => {}
                        1 => return orbit.learn(took, earth.is_light_work()),
                        _ => return,
                    }
                    if !orbit.is_slow() {
                        orbit.slow = if took > SLOW { orbit.slow + 1 } else { 0 };
                    }
                    if orbit.show(picture, window) {
                        this.refocus(Duration::ZERO, window, cx);
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
                kept = Some(earth);
                if rehearsals > 0 {
                    rehearsals -= 1;
                    continue;
                }
                while woken.try_recv().is_ok() {}
                let mut is_woken = async |after| {
                    let mut timer = cx.background_executor().timer(after).fuse();
                    select_biased! { () = timer => false, _ = woken.next() => true }
                };
                if wait == BEHIND && !is_woken(KEEP).await {
                    let unused = kept.take();
                    cx.background_executor().spawn(async move { drop(unused) }).detach();
                }
                if wait != BEHIND || kept.is_none() {
                    is_woken(wait.saturating_sub(started.elapsed())).await;
                }
            }
        });
        let now = Instant::now();
        Self {
            texture: None,
            still: None,
            still_at: None,
            began: None,
            down: None,
            life: 0.,
            pace: 1.,
            last: now,
            pull: Point::default(),
            lean: Point::default(),
            touched: now,
            slow: 0,
            detail: 1.,
            wake,
            _drawing: drawing,
        }
    }

    /// Somebody is here, with the pointer at this place in the window.
    pub fn touch(&mut self, at: Point<Pixels>, window: &Window) {
        let size = window.viewport_size();
        self.pull = point(at.x / size.width * 2. - 1., at.y / size.height * 2. - 1.);
        self.touched = Instant::now();
        // The next picture may be far away.
        if self.pace < 0.9 && self.last.elapsed() > FLYING {
            self.wake();
        }
    }

    /// Something else changed, such as the size of the window.
    pub fn wake(&self) {
        // Without anybody at the other end there is nothing to draw.
        drop(self.wake.unbounded_send(()));
    }

    /// Finds out what this computer can do, from how long a picture with every pixel took.
    fn learn(&mut self, took: Duration, is_light_work: bool) {
        self.detail = (AT_EASE.as_secs_f32() / took.as_secs_f32()).sqrt().clamp(FEWEST, 1.);
        if !is_light_work || took.mul_f32(self.detail * self.detail) > SLOW {
            self.slow = TOO_MANY;
            self.pace = 0.;
        }
    }

    fn is_slow(&self) -> bool {
        self.slow >= TOO_MANY
    }

    pub fn is_close(&self) -> bool {
        self.down.is_some()
    }

    /// Comes down to the home.
    pub fn come_down(&mut self) {
        if self.down.is_none() {
            self.down = Some(Instant::now());
            self.touched = Instant::now();
            self.wake();
        }
    }

    /// How long until it is close enough to the ground for something else to take over.
    pub fn until_close(&self) -> Duration {
        let passed = self.down.map_or(Duration::ZERO, |then| then.elapsed());
        let is_seen = self.texture.is_some() && wants_motion() && !self.is_slow();
        if is_seen { Duration::from_secs_f32(DOWN * 0.45).saturating_sub(passed) } else { Duration::ZERO }
    }

    /// What to draw now, and how long that is good for.
    fn next(&mut self, home: Option<Place>, window: &Window) -> (Shot, Duration) {
        let now = Instant::now();
        let passed = (now - self.last).as_secs_f32().min(0.25);
        self.last = now;
        let since = |then: Instant| (now - then).as_secs_f32();

        let moves = wants_motion() && !self.is_slow();
        let is_watched = window.is_window_active() && since(self.touched) < PATIENCE;
        // It never stops at once, as nothing that heavy does.
        let pace = match since(self.touched) {
            _ if !moves || !is_watched => 0.,
            passed if passed > CALM => CALMLY,
            _ => 1.,
        };
        self.pace += (pace - self.pace) * (1. - (-passed * 1.6).exp());
        self.life += passed * self.pace;
        let follow = 1. - (-passed * 2.4).exp();
        let away = point(self.pull.x - self.lean.x, self.pull.y - self.lean.y);
        self.lean = point(self.lean.x + away.x * follow, self.lean.y + away.y * follow);

        let whole = |since: f32, takes: f32| if moves { settle((since / takes).min(1.)) } else { 1. };
        let arrived = whole(self.began.map_or(0., since), ARRIVE);
        let down = self.down.map_or(0., |then| if moves { ease((since(then) / DOWN).min(1.)) } else { 1. });
        let view = window.viewport_size();
        let home = home.unwrap_or_else(Place::of_this_computer);
        let camera = far(home, view, self.life, arrived, self.lean).towards(near(home, self.life, self.lean), down);

        let flies = moves
            && (arrived < 1.
                || (self.down.is_some() && down < 1.)
                || (away.x.abs() + away.y.abs() > 0.02 && is_watched));
        let wait = if flies {
            FLYING
        } else if self.pace > 0.02 {
            // The slower it moves, the longer a picture is good for.
            DRIFTING.div_f32(self.pace.clamp(CALMLY, 1.))
        } else if window.is_window_active() {
            STILL
        } else {
            BEHIND
        };
        let (width, height) = (view.width.as_f32().max(1.), view.height.as_f32().max(1.));
        let most = window.scale_factor().min((LARGEST / (width * height)).sqrt());
        let detail = if wait < STILL { most * self.detail } else { most };
        let size = ((width * detail).round() as u32, (height * detail).round() as u32);
        (Shot { size, moment: Timestamp::now(), camera, life: self.life }, wait)
    }

    /// Whether what is made of glass needs a new look at it as well.
    fn show(&mut self, picture: Picture, window: &mut Window) -> bool {
        let size = Size { width: DevicePixels(picture.size.0 as i32), height: DevicePixels(picture.size.1 as i32) };
        let whole = Bounds { origin: Point::default(), size };
        let updated = match self.texture {
            Some((texture, was)) if was == size => {
                window.update_dynamic_texture(texture, whole, &picture.bytes, picture.stride)
            }
            before => window.create_dynamic_texture(size, &picture.bytes, picture.stride).map(|texture| {
                self.texture = Some((texture, size));
                if let Some((old, _)) = before {
                    window.remove_dynamic_texture(old);
                }
            }),
        };
        if let Err(error) = updated {
            tracing::warn!(%error, "the picture of the earth could not be shown");
            return false;
        }
        self.began.get_or_insert_with(Instant::now);
        let is_old = self.still_at.is_none_or(|then| then.elapsed() > Duration::from_millis(700));
        if is_old {
            self.still = picture_of(picture);
            self.still_at = Some(Instant::now());
        }
        is_old
    }

    /// Fills its parent, however large the last picture was.
    pub fn view(&self) -> Option<impl IntoElement + use<>> {
        let (texture, size) = self.texture?;
        let view = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let (wide, high) = (size.width.0 as f32, size.height.0 as f32);
                let zoom = (bounds.size.width.as_f32() / wide).max(bounds.size.height.as_f32() / high);
                let whole = Bounds::centered_at(bounds.center(), gpui_kit::size(px(wide * zoom), px(high * zoom)));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if let Err(error) = window.paint_dynamic_texture(whole, texture) {
                        tracing::debug!(%error, "the earth is gone");
                    }
                });
            },
        );
        Some(view.absolute().inset_0())
    }
}

impl Drop for Orbit {
    fn drop(&mut self) {
        if let Some((texture, _)) = self.texture {
            texture.remove();
        }
    }
}

/// From where the whole earth is a ball: beside what people fill in, or above it in a narrow window.
fn far(home: Place, view: Size<Pixels>, life: f32, arrived: f32, lean: Point<f32>) -> Camera {
    const LENS: f32 = 0.2126;
    let is_wide = view.width > view.height * 1.05;
    let (radius, middle, roll) = if is_wide { (1.12, [0.50, -0.30], 14.) } else { (0.95, [0.1, 0.55], 14.) };
    // Back and forth once in nine minutes, and at first from the side.
    let sway = 11. * (life / 540. * TAU).sin() - 38. * (1. - arrived) - 3. * lean.x;
    Camera {
        over: Spot {
            // The home is a little above the middle, where the ball does not bend away yet.
            latitude: (home.latitude * 0.82).clamp(-62., 62.) + f64::from(1.6 * lean.y),
            longitude: home.longitude + f64::from(sway),
        },
        distance: Camera::distance_for(radius * (0.86 + 0.14 * arrived), LENS),
        middle,
        lens: LENS,
        tilt: 0.,
        roll,
    }
}

/// From where the lights of the home are close, and the edge of the earth is an arc.
fn near(home: Place, life: f32, lean: Point<f32>) -> Camera {
    let sway = 5. * (life / 420. * TAU).sin() - 1.2 * lean.x;
    Camera {
        over: Spot {
            latitude: (home.latitude - 23.).clamp(-78., 60.) + f64::from(0.6 * lean.y),
            longitude: home.longitude + f64::from(sway),
        },
        distance: 1.38,
        middle: [0., 0.],
        lens: 0.36,
        tilt: 34.,
        roll: -5.,
    }
}

/// Slow at both ends, like everything that is heavy.
fn ease(t: f32) -> f32 {
    if t < 0.5 { 4. * t * t * t } else { 1. - (2. - 2. * t).powi(3) / 2. }
}

fn picture_of(Picture { size: (width, height), bytes, stride }: Picture) -> Option<Arc<RenderImage>> {
    let row = width as usize * 4;
    let tight = if stride as usize == row {
        bytes
    } else {
        bytes.chunks_exact(stride as usize).flat_map(|line| &line[..row]).copied().collect()
    };
    Some(Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::from_raw(width, height, tight)?)])))
}
