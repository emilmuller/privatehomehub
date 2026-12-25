//! The sky behind everything else. It moves while somebody looks at it, and costs nothing when nobody does.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use futures::{FutureExt, StreamExt, channel::mpsc, select_biased};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, Bounds, Context, DevicePixels, DynamicTexture, Pixels, Point, Rgba, Size, Task, Window,
    canvas, div, linear_color_stop, linear_gradient, px,
};
use hub_dates::sun_height;
use hub_sky::{Glass, Picture, Shot, Sky, Weather};

use crate::track::timestamp;

/// Rain, snow and whoever goes through time need every picture that the screen can show.
const FAST: Duration = Duration::from_millis(16);
/// Clouds and stars do not.
const DRIFTING: Duration = Duration::from_millis(50);
/// While another window is in front.
const ASIDE: Duration = Duration::from_millis(120);
/// While it stands still, for the sun.
const STILL: Duration = Duration::from_secs(60);
/// Nobody sees it.
const HIDDEN: Duration = Duration::from_secs(3600);
/// How long the graphics card keeps everything after that.
const KEEP: Duration = Duration::from_secs(30);
/// Seconds after which nobody looks at it any longer, in the window in use and in one behind it.
const PATIENCE: f32 = 600.;
const PATIENCE_ASIDE: f32 = 60.;
/// A graphics card that needs longer than this for a picture gets one with fewer pixels.
const AT_EASE: Duration = Duration::from_millis(9);
const FEWEST: f32 = 0.6;
/// A computer that needs longer even so shows a still picture.
const SLOW: Duration = Duration::from_millis(45);
const TOO_MANY: u32 = 12;
/// More pixels than this nobody sees while everything moves.
const LARGEST: f32 = 3_700_000.;
/// So many pictures one after the other make the clouds of a still one fine.
const TO_SETTLE: u32 = 10;
/// How many times faster than real ones clouds move, because nobody has the patience for real ones.
const HURRY: f32 = 4.;
/// How far they come while somebody goes through an hour, in kilometres for each metre in a second of wind.
const IN_AN_HOUR: f32 = 0.11;

/// What to show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub place: (f64, f64),
    /// In seconds since 1970.
    pub moment: f64,
    pub weather: Weather,
    /// Somebody goes through time.
    pub moves: bool,
    /// The height of the glass at the bottom, its distance from the sides, and how round it is.
    pub glass: Option<(Pixels, Pixels, Pixels)>,
    /// How far down the horizon is, from 0 to 1.
    pub horizon: f32,
    /// The glass holds the table, and takes nearly all of the window.
    pub has_table: bool,
    /// How wide the list of places is, which lies on the left side of the sky. Nothing else is in front of that part.
    pub list: Pixels,
}

pub struct LivingSky {
    look: Look,
    /// The weather in the last picture, which follows the wanted one.
    weather: Weather,
    moment: f64,
    texture: Option<(DynamicTexture, Size<DevicePixels>)>,
    began: Option<Instant>,
    /// Where it was drawn last, and when.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    seen: Instant,
    touched: Instant,
    life: f32,
    drift: [f32; 2],
    last: Instant,
    to_settle: u32,
    slow: u32,
    detail: f32,
    /// How high the glass was when the table came or went, and when that was.
    folds: Option<(f32, Instant)>,
    wake: mpsc::UnboundedSender<()>,
    _drawing: Task<()>,
}

impl LivingSky {
    pub fn new(look: Look, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (wake, mut woken) = mpsc::unbounded();
        let drawing = cx.spawn_in(window, async move |this, cx| {
            let mut kept: Option<Sky> = None;
            // The first picture takes longer everywhere, and the third one tells how fast this computer is.
            let mut rehearsals = 3;
            loop {
                let next = this.update_in(cx, |this, window, cx| this.next(window, cx));
                let Ok((shot, wait)) = next else { break };
                let started = Instant::now();
                if let Some(shot) = shot {
                    let mut sky = match kept.take() {
                        Some(sky) => sky,
                        None => {
                            let Ok(card) = this.update_in(cx, |_, window, _| window.gpu_specs()) else { break };
                            let card = card.map(|card| card.device_name);
                            let ready = cx.background_executor().spawn(async move { Sky::new(card.as_deref()) });
                            match ready.await {
                                Ok(sky) => sky,
                                Err(error) => {
                                    tracing::warn!(%error, "the sky cannot be drawn here");
                                    break;
                                }
                            }
                        }
                    };
                    let started = Instant::now();
                    let drawn = cx.background_executor().spawn(async move { (sky.draw(&shot), sky) });
                    let (picture, sky) = drawn.await;
                    let picture = match picture {
                        Ok(picture) => picture,
                        Err(error) => {
                            // Such as after the driver was updated. The last picture stays.
                            tracing::warn!(%error, "the sky could not be drawn");
                            break;
                        }
                    };
                    let took = started.elapsed();
                    let is_light_work = sky.is_light_work();
                    let shown = this.update_in(cx, |this, window, cx| {
                        if rehearsals == 1 {
                            this.learn(took, is_light_work);
                        } else if rehearsals == 0 && !this.is_slow() {
                            this.slow = if took > SLOW { this.slow + 1 } else { 0 };
                        }
                        this.show(picture, window);
                        cx.notify();
                    });
                    if shown.is_err() {
                        break;
                    }
                    kept = Some(sky);
                    if rehearsals > 0 {
                        rehearsals -= 1;
                        continue;
                    }
                }
                while woken.try_recv().is_ok() {}
                let mut is_woken = async |after| {
                    let mut timer = cx.background_executor().timer(after).fuse();
                    select_biased! { () = timer => false, _ = woken.next() => true }
                };
                if wait == HIDDEN && kept.is_some() {
                    if is_woken(KEEP).await {
                        continue;
                    }
                    let unused = kept.take();
                    cx.background_executor().spawn(async move { drop(unused) }).detach();
                }
                is_woken(wait.saturating_sub(started.elapsed())).await;
            }
        });
        let now = Instant::now();
        Self {
            look,
            weather: look.weather,
            moment: look.moment,
            texture: None,
            began: None,
            bounds: Rc::default(),
            seen: now,
            touched: now,
            life: 0.,
            drift: [0.; 2],
            last: now,
            to_settle: TO_SETTLE,
            slow: 0,
            detail: 1.,
            folds: None,
            wake,
            _drawing: drawing,
        }
    }

    /// Shows something else from now on.
    pub fn look(&mut self, look: Look) {
        if self.look == look {
            return;
        }
        // Another place is no journey.
        if self.look.place != look.place {
            (self.weather, self.moment) = (look.weather, look.moment);
        }
        if self.look.has_table != look.has_table && self.look.place == look.place {
            self.folds = self.look.glass.map(|(high, ..)| (high.as_f32(), Instant::now()));
        }
        let is_only_later = Look { moment: self.look.moment, ..look } == self.look;
        if !(is_only_later && (look.moment - self.look.moment).abs() < 90.) {
            self.to_settle = TO_SETTLE;
            self.touched = Instant::now();
            self.wake();
        }
        self.look = look;
    }

    /// Somebody is here.
    pub fn touch(&mut self) {
        let was_calm = self.touched.elapsed().as_secs_f32() > PATIENCE_ASIDE;
        self.touched = Instant::now();
        if was_calm {
            self.wake();
        }
    }

    fn wake(&self) {
        // Without anybody at the other end there is nothing to draw.
        drop(self.wake.unbounded_send(()));
    }

    fn is_slow(&self) -> bool {
        self.slow >= TOO_MANY
    }

    /// Finds out what this computer can do, from how long a picture with every pixel took.
    fn learn(&mut self, took: Duration, is_light_work: bool) {
        self.detail = (AT_EASE.as_secs_f32() / took.as_secs_f32()).sqrt().clamp(FEWEST, 1.);
        if !is_light_work || took.mul_f32(self.detail * self.detail) > SLOW {
            self.slow = TOO_MANY;
        }
    }

    /// What to draw now, if anything, and how long that is good for.
    fn next(&mut self, window: &Window, cx: &Context<Self>) -> (Option<Shot>, Duration) {
        let now = Instant::now();
        let passed = (now - self.last).as_secs_f32().min(0.25);
        self.last = now;
        let bounds = self.bounds.get();
        let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
        if width < 1. || height < 1. {
            return (None, FAST);
        }
        // Every picture that is shown makes the window draw this again, unless something else is in its place.
        if (now - self.seen).as_secs_f32() > 1.5 {
            return (None, HIDDEN);
        }
        let is_active = window.is_window_active();
        let untouched = (now - self.touched).as_secs_f32();
        let is_watched = untouched < if is_active { PATIENCE } else { PATIENCE_ASIDE };
        let moves = !cx.reduce_motion() && !self.is_slow() && is_watched;

        // Going to another day is one change of the weather, and not all that is in between.
        let follow = if moves { 1. - (-passed * 6.).exp() } else { 1. };
        let way = self.look.moment - self.moment;
        let way = if moves && way.abs() < 7200. { way * f64::from(1. - (-passed * 16.).exp()) } else { way };
        self.moment += way;
        let hours = (way / 3600.) as f32;
        self.weather = self.weather.towards(self.look.weather, follow);
        let mut shot = Shot {
            size: (1, 1),
            scale: 1.,
            place: self.look.place,
            moment: timestamp(self.moment),
            weather: self.weather,
            life: self.life,
            drift: self.drift,
            horizon: self.look.horizon,
            glass: Glass::default(),
            words: Some([0.6, 0.55]),
            list: 0.,
        };
        if moves {
            self.life += passed;
            let wind = shot.wind();
            let far = passed * 0.001 * HURRY + hours.clamp(-3., 3.) * IN_AN_HOUR;
            self.drift = [self.drift[0] + wind[0] * far, self.drift[1] + wind[1] * far];
            (shot.life, shot.drift) = (self.life, self.drift);
        }

        let wait = if !moves {
            self.to_settle = self.to_settle.saturating_sub(1);
            if self.to_settle > 0 { FAST } else { STILL }
        } else if !is_active {
            ASIDE
        } else if self.look.moves || self.folds.is_some() || self.weather.falls() || self.weather.thunder > 0. {
            FAST
        } else {
            DRIFTING
        };
        let most = window.scale_factor().min((LARGEST / (width * height)).sqrt());
        let scale = if moves { most * self.detail } else { most };
        shot.size = ((width * scale).round() as u32, (height * scale).round() as u32);
        shot.scale = scale;
        let list = self.look.list.as_f32();
        shot.list = list * scale;
        shot.words = Some([(list + (width - list) * 0.6) / width, 0.55]);
        if let Some((high, aside, round)) = self.look.glass {
            let (mut high, aside) = (high.as_f32(), aside.as_f32());
            if let Some((before, since)) = self.folds.filter(|_| moves) {
                let far = (since.elapsed().as_secs_f32() / UNFOLDS.as_secs_f32()).min(1.);
                high = before + (high - before) * (1. - (1. - far).powi(3));
                self.folds = self.folds.filter(|_| far < 1.);
            } else {
                self.folds = None;
            }
            let top = height - aside - high;
            shot.glass = Glass {
                left: (list + aside) * scale,
                top: top * scale,
                right: (width - aside) * scale,
                bottom: (height - aside) * scale,
                round: round.as_f32() * scale,
            };
        }
        (Some(shot), wait)
    }

    fn show(&mut self, picture: Picture, window: &mut Window) {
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
        match updated {
            Ok(()) => {
                self.began.get_or_insert_with(Instant::now);
            }
            Err(error) => tracing::warn!(%error, "the picture of the sky could not be shown"),
        }
    }

    /// About what the sky looks like, for the moment before there is a picture and for computers that cannot draw one.
    fn air(&self) -> [Rgba; 2] {
        // The height of the sun, the top of the sky and its lower end.
        const AIR: [(f64, u32, u32); 6] = [
            (-14., 0x0a1024, 0x1d2742),
            (-6., 0x24366b, 0x55618f),
            (-1., 0x4a5b98, 0xd9a08e),
            (6., 0x4d72b0, 0xdcc3a6),
            (20., 0x4a78b8, 0xa9c8e2),
            (60., 0x4376b8, 0x9cc4e6),
        ];
        let height = sun_height(timestamp(self.look.moment), self.look.place.0, self.look.place.1);
        let at = AIR.partition_point(|(from, ..)| *from < height).clamp(1, AIR.len() - 1);
        let ((from, top, low), (to, next_top, next_low)) = (AIR[at - 1], AIR[at]);
        let far = ((height - from) / (to - from)).clamp(0., 1.) as f32;
        let closed = self.look.weather.low.max(self.look.weather.fog);
        [(top, next_top), (low, next_low)].map(|(a, b)| {
            let clear = mix(gpui_kit::rgb(a), gpui_kit::rgb(b), far);
            let light = (clear.r + clear.g + clear.b) / 3. * 0.85;
            let grey = Rgba { r: light * 0.94, g: light, b: light * 1.07, a: 1. };
            mix(clear, grey, closed.powi(2))
        })
    }
}

fn mix(a: Rgba, b: Rgba, far: f32) -> Rgba {
    let mix = |a: f32, b: f32| a + (b - a) * far;
    Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: 1. }
}

impl Render for LivingSky {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let is_back = self.seen.elapsed().as_secs_f32() > 1.4;
        self.seen = Instant::now();
        if is_back {
            self.touched = self.seen;
            self.wake();
        }
        let (texture, seen) = (self.texture.map(|(texture, _)| texture), self.bounds.clone());
        let view = canvas(
            move |bounds, _, _| seen.set(bounds),
            move |bounds, (), window, _| {
                let Some(texture) = texture else { return };
                if let Err(error) = window.paint_dynamic_texture(bounds, texture) {
                    tracing::debug!(%error, "the sky is gone");
                }
            },
        );
        let is_new = self.began.is_none_or(|then| then.elapsed() < Duration::from_secs(1));
        let has_begun = self.began.is_some();
        let before = is_new.then(|| {
            let [top, low] = self.air();
            let air = div()
                .absolute()
                .inset_0()
                .bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(low, 0.9)))
                .children(self.look.glass.map(|(high, aside, round)| {
                    let glass =
                        div().absolute().left(self.look.list + aside).right(aside).bottom(aside).h(high).rounded(round);
                    glass.bg(gpui_kit::black().opacity(0.5))
                }));
            match has_begun {
                false => air.into_any_element(),
                true => air
                    .with_animation("sky", Animation::new(Duration::from_millis(450)), |this, t| this.opacity(1. - t))
                    .into_any_element(),
            }
        });
        div().relative().size_full().child(view.absolute().inset_0().size_full()).children(before)
    }
}

impl Drop for LivingSky {
    fn drop(&mut self) {
        if let Some((texture, _)) = self.texture {
            texture.remove();
        }
    }
}

/// How long the glass takes to make room for the table.
pub const UNFOLDS: Duration = Duration::from_millis(220);
/// The distance of the glass from the sides of the sky.
pub const ASIDE_GLASS: Pixels = px(12.);
