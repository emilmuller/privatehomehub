//! The assistant's icon, which is alive: three lights of liquid glass that listen, think and speak.
//!
//! The renderer draws it anew for every frame, in its place among everything else, as it does with glass. So no part of
//! the page is built again while it moves, and at rest it costs nothing. To gpui it is a texture that somebody else draws
//! (`DynamicTexture::new_live`), and [`wants`] tells it whether the window needs another frame. `hub_ui::AssistantIcon`
//! puts all of this together.

mod moves;

#[cfg(windows)]
mod in_pixels;
#[cfg(windows)]
mod on_direct3d;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_family = "wasm"))]
mod on_wgpu;

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use web_time::Instant;

use bytemuck::{Pod, Zeroable};

pub use moves::{AT_REST, Mood, PICTURE};
use moves::{Light, Pose, Rest, SETTLES, voice};

#[cfg(windows)]
pub use in_pixels::Pixels;
#[cfg(windows)]
pub use on_direct3d::Painter;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_family = "wasm"))]
pub use on_wgpu::Painter;

/// How far what is drawn reaches from the middle, in halves of the icon. The rest is room for its glow.
pub const REACH: f32 = 1.7;

/// After so many seconds without a word the icon listens without moving, and moves again with the next one.
const PATIENCE: f32 = 4.;
const DOZES_OFF: f32 = 2.;

/// How the icon looks, whatever it does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The colours of each light, at the upper left and at the lower right. The first is the big one.
    pub colors: [[[f32; 3]; 2]; 3],
    /// Whether it is on something dark, where its glow is stronger.
    pub is_dark: bool,
    /// Whether a picture of somebody is there instead of the big light. The small ones rest behind it.
    pub has_picture: bool,
    /// For people who don't want things to move. Its form says what it does, and it stands still.
    pub is_still: bool,
}

/// The icon in one place.
#[derive(Clone, Debug)]
pub struct Spark {
    look: Look,
    mood: Mood,
    /// When its mood changed, if it ever did.
    since: Option<Instant>,
    /// Whether it came to rest because something is done, which it shows with a glint.
    is_done: bool,
    /// What is left of the way it went before.
    rest: Option<Rest>,
    /// When it was last moved, and how many seconds it had moved until then.
    moved: Instant,
    t: f32,
    /// When there was last something to hear.
    heard: Instant,
    /// How much of the words is still in it, how loud it is right now, and how loud it is on the way to be.
    words: f32,
    voice: f32,
    loud: f32,
    /// Whether each small light is behind the picture.
    is_behind: [bool; 2],
}

impl Spark {
    pub fn new(look: Look) -> Self {
        let now = Instant::now();
        Self {
            look,
            mood: Mood::Resting,
            since: None,
            is_done: false,
            rest: None,
            moved: now,
            t: 0.,
            heard: now,
            words: 0.,
            voice: 0.,
            loud: 0.,
            is_behind: [true; 2],
        }
    }

    /// Changes how it looks. Says whether that is something new.
    pub fn look(&mut self, look: Look) -> bool {
        std::mem::replace(&mut self.look, look) != look
    }

    /// Changes what it does. Says whether that is something new.
    pub fn turn_to(&mut self, mood: Mood) -> bool {
        self.turn_at(mood, Instant::now())
    }

    fn turn_at(&mut self, mood: Mood, now: Instant) -> bool {
        const MOMENT: f32 = 0.004;
        if self.mood == mood {
            return false;
        }
        self.go(now);
        let next = Pose::of(mood, self.t, self.loud, self.look.has_picture);
        let before = self.pose(self.t - MOMENT, self.seconds_since(now) - MOMENT);
        self.rest = Some(Rest::new(self.pose(self.t, self.seconds_since(now)), before, MOMENT, next, mood));
        self.is_done = mood == Mood::Resting && self.mood != Mood::Listening;
        self.mood = mood;
        self.since = Some(now);
        self.heard = now;
        true
    }

    /// So many more letters have been written, by a person while it listens or by the assistant while it speaks.
    pub fn hear_letters(&mut self, letters: usize) {
        let now = Instant::now();
        self.go(now);
        let much = match self.mood {
            Mood::Listening => 0.35 + 0.1 * letters as f32,
            _ => letters as f32 / 12.,
        };
        self.words = (self.words + much.min(0.6)).min(1.);
        self.heard = now;
    }

    /// Somebody talks this loud right now, from 0 to 1. It stays like this until it is told something else.
    pub fn hear_voice(&mut self, loud: f32) {
        let now = Instant::now();
        self.go(now);
        self.voice = loud.clamp(0., 1.);
        if loud > 0.02 {
            self.heard = now;
        }
    }

    /// Whether there is anything to see in the next frame that isn't in this one.
    pub fn is_moving(&self) -> bool {
        self.is_moving_at(Instant::now())
    }

    fn is_moving_at(&self, now: Instant) -> bool {
        let is_settling = self.since.is_some() && self.seconds_since(now) < SETTLES;
        !self.look.is_still
            && match self.mood {
                Mood::Resting => is_settling,
                Mood::Listening => is_settling || self.wakefulness(now) > 0. || self.loud > 0.004,
                Mood::Thinking | Mood::Speaking => true,
            }
    }

    fn seconds_since(&self, now: Instant) -> f32 {
        self.since.map_or(SETTLES, |since| (now - since).as_secs_f32())
    }

    fn wakefulness(&self, now: Instant) -> f32 {
        if self.mood != Mood::Listening || self.voice > 0.02 {
            return 1.;
        }
        let asleep = ((now - self.heard).as_secs_f32() - PATIENCE) / DOZES_OFF;
        let asleep = asleep.clamp(0., 1.);
        1. - asleep * asleep * (3. - 2. * asleep)
    }

    /// Moves it on to this moment.
    fn go(&mut self, now: Instant) {
        let passed = (now - self.moved).as_secs_f32();
        self.moved = now;
        self.t += passed * self.wakefulness(now);
        self.words *= (-passed * if self.mood == Mood::Listening { 5. } else { 3. }).exp();
        let words = match self.mood {
            Mood::Resting | Mood::Thinking => 0.,
            Mood::Listening => self.words,
            Mood::Speaking => self.words * (0.25 + 0.9 * voice(self.t)),
        };
        let goal = words.max(self.voice).min(1.);
        let pace = if goal > self.loud { 32. } else { 9. };
        self.loud += (goal - self.loud) * (1. - (-passed * pace).exp());
    }

    fn pose(&self, t: f32, since: f32) -> Pose {
        if self.look.is_still {
            return Pose::of(self.mood, 0.7, 0., self.look.has_picture);
        }
        let pose = Pose::of(self.mood, t, self.loud, self.look.has_picture);
        match &self.rest {
            Some(rest) if since < SETTLES => rest.on(pose, since),
            _ => pose,
        }
    }

    /// What the shader needs to draw it now. `place` is that of the icon and its glow, [`REACH`] times as large as the icon,
    /// and `clip` what of the window may be drawn on, both as left, top, right and bottom in pixels. `opacity` is how much
    /// there is of it while it comes or goes.
    fn draw(&mut self, place: [f32; 4], clip: [f32; 4], opacity: f32, now: Instant) -> Drawn {
        self.go(now);
        let since = self.seconds_since(now);
        let pose = self.pose(self.t, since);
        let flash = |at: f32, pace: f32| (-((since - at) * pace).powi(2)).exp();
        let shows_done = self.is_done && !self.look.is_still;
        let flashes = if shows_done { flash(0.17, 8.5) } else { 0. };
        let glint = if shows_done && !self.look.has_picture { 0.95 * flash(0.20, 7.) } else { 0. };

        let belongs_behind = moves::is_behind(self.mood, self.t);
        for (which, is_behind) in self.is_behind.iter_mut().enumerate() {
            let Light { place: [x, y], size, .. } = pose.lights[which + 1];
            // It only goes behind the picture and comes out from there where it's beside it.
            if self.look.is_still || x.hypot(y) - size * 0.74 > pose.picture * 0.98 {
                *is_behind = belongs_behind[which];
            }
        }
        let behind = [false, self.is_behind[0], self.is_behind[1]].map(|is| f32::from(u8::from(is)));

        let width = (place[2] - place[0]).max(1.) / REACH;
        let whole = |[r, g, b]: [f32; 3]| [r, g, b, 1.];
        Drawn {
            place,
            clip,
            room: [1., 1., opacity, 2. / width],
            now: [
                self.t,
                self.loud.max(0.),
                f32::from(u8::from(self.look.is_dark)),
                ((34. - width) / 20.).clamp(0., 1.),
            ],
            melts: [pose.melts.max(0.005), pose.flow.clamp(0., 1.), pose.picture.max(0.), 0.],
            waves: [pose.way, pose.ripple.max(0.), pose.halo.max(0.) + 1.2 * flashes, glint],
            lights: pose.lights.map(|it| [it.place[0], it.place[1], it.size.max(0.), it.pointed.clamp(0., 1.)]),
            turns: std::array::from_fn(|which| {
                let light = pose.lights[which];
                let flash = flashes * if which == 0 { 0.9 } else { 0.7 };
                [light.turn, light.stretch.clamp(-0.4, 0.4), light.shine.max(0.) + flash, behind[which]]
            }),
            deep: self.look.colors.map(|[_, deep]| whole(deep)),
            pale: self.look.colors.map(|[pale, _]| whole(pale)),
        }
    }
}

/// The icon in one frame, as the shader wants it. Goes with `Spark` in `spark.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Drawn {
    place: [f32; 4],
    clip: [f32; 4],
    room: [f32; 4],
    now: [f32; 4],
    melts: [f32; 4],
    waves: [f32; 4],
    lights: [[f32; 4]; 3],
    turns: [[f32; 4]; 3],
    deep: [[f32; 4]; 3],
    pale: [[f32; 4]; 3],
}

impl Drawn {
    /// The same in a window of this size.
    fn within(mut self, (width, height): (f32, f32)) -> Self {
        self.room[0] = width;
        self.room[1] = height;
        self
    }

    fn is_seen(&self) -> bool {
        let ([left, top, right, bottom], clip) = (self.place, self.clip);
        left.max(clip[0]) < right.min(clip[2]) && top.max(clip[1]) < bottom.min(clip[3])
    }
}

/// The icon in every place where it is, by the number of its texture. gpui draws all windows on one thread, so nobody ever
/// waits for this.
static SPARKS: Mutex<Option<HashMap<u32, Spark>>> = Mutex::new(None);

fn sparks() -> MutexGuard<'static, Option<HashMap<u32, Spark>>> {
    SPARKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes the texture with this number an icon.
pub fn put(texture: u32, spark: Spark) {
    sparks().get_or_insert_default().insert(texture, spark);
}

/// The texture is gone.
pub fn take(texture: u32) {
    if let Some(sparks) = sparks().as_mut() {
        sparks.remove(&texture);
    }
}

/// Does something with the icon that this texture is.
pub fn with<T>(texture: u32, change: impl FnOnce(&mut Spark) -> T) -> Option<T> {
    sparks().as_mut()?.get_mut(&texture).map(change)
}

pub fn is_spark(texture: u32) -> bool {
    sparks().as_ref().is_some_and(|sparks| sparks.contains_key(&texture))
}

/// How long the window may wait before it shows this icon again, or `None` if it doesn't move.
pub fn wants(texture: u32) -> Option<Duration> {
    with(texture, |spark| spark.is_moving())?.then_some(Duration::ZERO)
}

/// What the painter needs to draw this texture now, if it is an icon. For `place`, `clip` and `opacity` see
/// `Spark::draw`.
pub fn drawn(texture: u32, place: [f32; 4], clip: [f32; 4], opacity: f32) -> Option<Drawn> {
    with(texture, |spark| spark.draw(place, clip, opacity, Instant::now()))
}

#[cfg(test)]
mod tests;
