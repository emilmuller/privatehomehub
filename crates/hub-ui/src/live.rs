//! Pictures that the graphics card draws beside the app, as often as they change and somebody sees them. Nothing in the
//! window waits for them.

use std::{
    cell::Cell,
    marker::PhantomData,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{FutureExt, StreamExt, channel::mpsc, future::BoxFuture, select_biased};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ContentMask, Context, DevicePixels, DynamicTexture, EventEmitter, MouseMoveEvent, Pixels, Point,
    RenderImage, Size, Subscription, Task, Window, canvas, div, point, px,
};
use hub_scenes::{Picture, Stage};
use image::{Frame, RgbaImage};

use crate::system::wants_motion;

/// Something that a graphics card can draw. It lives in the background and only comes out as pictures.
pub trait Scene: Sized + Send + 'static {
    /// All that has to be known for one picture.
    type Shot: Send + 'static;

    fn draw(&mut self, shot: &Self::Shot) -> anyhow::Result<Picture>;

    /// Whether a graphics card draws it, and not the processor that pretends to be one.
    fn is_light_work(&self) -> bool;
}

impl Scene for Stage {
    type Shot = hub_scenes::Shot;

    fn draw(&mut self, shot: &Self::Shot) -> anyhow::Result<Picture> {
        Self::draw(self, shot)
    }

    fn is_light_work(&self) -> bool {
        Self::is_light_work(self)
    }
}

/// What there is to know when somebody asks for the next picture.
#[derive(Debug, Clone, Copy)]
pub struct Beat {
    /// The size of the picture, in pixels.
    pub size: (u32, u32),
    /// Seconds that the scene has moved for. They pass slowly when nothing happens in the window, and stop when nobody
    /// looks.
    pub life: f32,
    /// Where the pointer pulls the scene, from -1 to 1. It follows softly.
    pub lean: Point<f32>,
    /// Seconds since the first picture was there.
    pub shown_for: f32,
    /// Whether this computer shows movement. Otherwise everything has to be where it goes in the end.
    pub moves: bool,
}

/// How long a picture is good for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Good {
    /// Until the screen can show the next one, for as long as something flies or falls.
    Never,
    /// As long as its tempo says, for as long as the scene moves.
    Moving(Tempo),
    /// Until this much has passed, for what stands still.
    For(Duration),
}

/// How long a picture of something that moves is good for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tempo {
    /// While the scene moves at its full pace.
    lively: Duration,
    /// When it has calmed down. It moves slower then, so fewer pictures are as smooth: nothing goes further than about a
    /// pixel from one to the next.
    calm: Duration,
}

impl Tempo {
    const fn new(lively: u64, calm: u64) -> Self {
        Self { lively: Duration::from_millis(lively), calm: Duration::from_millis(calm) }
    }

    fn at(self, pace: f32) -> Duration {
        let calm = ((1. - pace) / (1. - CALMLY)).clamp(0., 1.);
        self.lively + self.calm.saturating_sub(self.lively).mul_f32(calm)
    }
}

/// A scene in a view. It fills its parent.
pub struct Live<S: Scene> {
    texture: Option<(DynamicTexture, Size<DevicePixels>)>,
    still: Option<Arc<RenderImage>>,
    still_at: Option<Instant>,
    began: Option<Instant>,
    life: f32,
    /// How fast the scene lives, from 0 to 1.
    pace: f32,
    last: Instant,
    pull: Point<f32>,
    lean: Point<f32>,
    touched: Instant,
    /// Pictures in a row that took too long.
    slow: u32,
    /// How many of the pixels in a line it draws while it moves, from 0 to 1.
    detail: f32,
    place: Rc<Cell<Place>>,
    wake: mpsc::UnboundedSender<()>,
    _drawing: Task<()>,
    _subscription: Subscription,
    scene: PhantomData<fn() -> S>,
}

/// Where the scene was painted last, and when.
#[derive(Clone, Copy)]
struct Place {
    bounds: Bounds<Pixels>,
    seen: Instant,
    /// Whether something else was in its place when the last picture was drawn. No other one comes until it is back.
    is_hidden: bool,
}

/// There is a new still picture, for whatever looks at the scene out of focus.
pub struct NewStill;

impl<S: Scene> EventEmitter<NewStill> for Live<S> {}

/// When a scene only turns, such as a planet. So little changes that more would be a waste.
pub const TURNING: Tempo = Tempo::new(80, 200);
/// With wind and waves in it.
pub const DRIFTING: Tempo = Tempo::new(50, 100);
/// When something falls or flies.
pub const FALLING: Tempo = Tempo::new(16, 60);
const FLYING: Duration = Duration::from_millis(16);
/// What was painted this short a time ago is still there.
const JUST_NOW: Duration = Duration::from_millis(50);
/// While it stands still, for the time of day.
const STILL: Duration = Duration::from_secs(60);
/// While another window is in front, or something else is in its place.
const UNSEEN: Duration = Duration::from_secs(600);
/// How long the graphics card keeps a scene that nobody sees. Some are large, and other programs may need the room.
pub(crate) const KEEP: Duration = Duration::from_secs(20);
/// How often whatever shows the scene out of focus gets a new picture, at its full pace. That takes some work, and
/// nobody sees the difference.
const REFOCUS: Duration = Duration::from_millis(700);
/// Seconds after which it calms down, if nothing happens in the window, and how fast it moves from then on.
const CALM: f32 = 6.;
const CALMLY: f32 = 0.25;
/// Seconds after which nobody looks any more.
const PATIENCE: f32 = 120.;
/// A graphics card that needs longer than this for a picture gets one with fewer pixels while everything moves, so that
/// it does not have to work hard for something this quiet.
const AT_EASE: Duration = Duration::from_millis(12);
/// But no fewer than this part of the width, because it would look out of focus.
const FEWEST: f32 = 0.6;
/// A computer that needs longer even so has no graphics card worth the name, and shows a still picture.
const SLOW: Duration = Duration::from_millis(45);
/// How many pictures in a row have to be that slow, because every computer is busy with something else now and then.
const TOO_MANY: u32 = 12;
/// More pixels than this nobody sees while everything moves.
const LARGEST: f32 = 3_700_000.;

impl<S: Scene> Live<S> {
    /// `set_up` gets the scene ready on the graphics card with this name, in the background and again whenever nobody saw
    /// it for a while. `direct` says what to draw next, and how long that is good for.
    pub fn new(
        set_up: impl Fn(Option<String>) -> BoxFuture<'static, anyhow::Result<S>> + 'static,
        mut direct: impl FnMut(Beat, &mut Window, &mut App) -> (S::Shot, Good) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (wake, mut woken) = mpsc::unbounded();
        let drawing = cx.spawn_in(window, async move |this, cx| {
            let mut kept: Option<S> = None;
            // The first picture takes longer everywhere, and the second one tells how fast this computer is.
            let mut rehearsals = 2;
            loop {
                let mut scene = match kept.take() {
                    Some(scene) => scene,
                    None => {
                        let Ok(card) = this.update_in(cx, |_, window, _| window.gpu_specs()) else { break };
                        let ready = set_up(card.map(|card| card.device_name));
                        match cx.background_executor().spawn(ready).await {
                            Ok(scene) => scene,
                            Err(error) => {
                                tracing::warn!(%error, "this computer cannot draw the scene");
                                break;
                            }
                        }
                    }
                };
                // Whatever happens from here on is not in this picture, so it has to bring the next one.
                while woken.try_recv().is_ok() {}
                let next = this.update_in(cx, |this, window, cx| {
                    let (beat, is_seen) = this.beat(window);
                    let (shot, good) = direct(beat, window, cx);
                    (shot, this.wait(good, is_seen))
                });
                let Ok((shot, wait)) = next else { break };
                let started = Instant::now();
                let drawn = cx.background_executor().spawn(async move { (scene.draw(&shot), scene) });
                let (picture, scene) = drawn.await;
                let picture = match picture {
                    Ok(picture) => picture,
                    Err(error) => {
                        // Such as after the driver was updated. The last picture stays.
                        tracing::warn!(%error, "the scene could not be drawn");
                        break;
                    }
                };
                let took = started.elapsed();
                let shown = this.update_in(cx, |this, window, cx| {
                    match rehearsals {
                        0 => {}
                        1 => return this.learn(took, scene.is_light_work()),
                        _ => return,
                    }
                    if !this.is_slow() {
                        this.slow = if took > SLOW { this.slow + 1 } else { 0 };
                    }
                    this.show(picture, window, cx);
                });
                if shown.is_err() {
                    break;
                }
                kept = Some(scene);
                if rehearsals > 0 {
                    rehearsals -= 1;
                    continue;
                }
                let mut is_woken = async |after| {
                    let mut timer = cx.background_executor().timer(after).fuse();
                    select_biased! { () = timer => false, _ = woken.next() => true }
                };
                if wait == UNSEEN && !is_woken(KEEP).await {
                    let unused = kept.take();
                    cx.background_executor().spawn(async move { drop(unused) }).detach();
                }
                if wait != UNSEEN || kept.is_none() {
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
            life: 0.,
            pace: 1.,
            last: now,
            pull: Point::default(),
            lean: Point::default(),
            touched: now,
            slow: 0,
            detail: 1.,
            place: Rc::new(Cell::new(Place { bounds: Bounds::default(), seen: now, is_hidden: false })),
            wake,
            _drawing: drawing,
            _subscription: cx.observe_window_activation(window, |this, _, _| this.wake()),
            scene: PhantomData,
        }
    }

    /// Something changed that the next picture should show, or somebody did something.
    pub fn wake(&self) {
        // Without anybody at the other end there is nothing to draw.
        drop(self.wake.unbounded_send(()));
    }

    /// The scene is all that somebody looks at right now, so it moves at its full pace for a while.
    pub fn liven(&mut self) {
        self.touched = Instant::now();
        self.wake();
    }

    /// The scene as it was a moment ago.
    pub fn still(&self) -> Option<Arc<RenderImage>> {
        self.still.clone()
    }

    /// Whether there is a picture that moves.
    pub fn is_moving(&self) -> bool {
        self.texture.is_some() && wants_motion() && !self.is_slow()
    }

    fn touch(&mut self, at: Point<Pixels>, bounds: Bounds<Pixels>) {
        let part =
            |at: Pixels, from: Pixels, length: Pixels| ((at - from) / length.max(px(1.)) * 2. - 1.).clamp(-1., 1.);
        self.pull =
            point(part(at.x, bounds.origin.x, bounds.size.width), part(at.y, bounds.origin.y, bounds.size.height));
        self.touched = Instant::now();
        // The next picture may be far away.
        if self.pace < 0.9 && self.last.elapsed() > FLYING {
            self.wake();
        }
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

    fn beat(&mut self, window: &Window) -> (Beat, bool) {
        let now = Instant::now();
        let passed = (now - self.last).as_secs_f32().min(0.25);
        let since = |then: Instant| now.saturating_duration_since(then).as_secs_f32();
        let place = self.place.get();
        // It is painted with every new picture. When it was not, something else is in its place.
        let is_shown = self.began.is_none() || place.seen + JUST_NOW >= self.last;
        self.last = now;
        self.place.set(Place { is_hidden: !is_shown, ..place });

        let moves = wants_motion() && !self.is_slow();
        let is_seen = window.is_window_active() && is_shown;
        // It never stops at once, as nothing that heavy does.
        let pace = match since(self.touched) {
            _ if !moves || !is_seen => 0.,
            passed if passed > PATIENCE => 0.,
            passed if passed > CALM => CALMLY,
            _ => 1.,
        };
        self.pace += (pace - self.pace) * (1. - (-passed * 1.6).exp());
        self.life += passed * self.pace;
        let follow = 1. - (-passed * 2.4).exp();
        self.lean += (self.pull - self.lean) * follow;

        let view = if place.bounds.size.width > px(0.) { place.bounds.size } else { window.viewport_size() };
        let (width, height) = (view.width.as_f32().max(1.), view.height.as_f32().max(1.));
        let most = window.scale_factor().min((LARGEST / (width * height)).sqrt());
        let detail = if self.pace > 0.02 { most * self.detail } else { most };
        let size = ((width * detail).round().max(1.) as u32, (height * detail).round().max(1.) as u32);
        let shown_for = self.began.map_or(0., since);
        (Beat { size, life: self.life, lean: self.lean, shown_for, moves }, is_seen)
    }

    fn wait(&self, good: Good, is_seen: bool) -> Duration {
        let away = self.pull - self.lean;
        let follows = self.pace > 0.02 && away.x.abs() + away.y.abs() > 0.02;
        match good {
            _ if !is_seen => UNSEEN,
            Good::Never => FLYING,
            Good::Moving(_) if follows => FLYING,
            Good::Moving(tempo) if self.pace > 0.02 => tempo.at(self.pace),
            Good::Moving(_) => STILL,
            Good::For(time) => time,
        }
    }

    fn show(&mut self, picture: Picture, window: &mut Window, cx: &mut Context<Self>) {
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
            tracing::warn!(%error, "the picture of a scene could not be shown");
            return;
        }
        self.began.get_or_insert_with(Instant::now);
        if self.still_at.is_none_or(|then| then.elapsed() > REFOCUS.div_f32(self.pace.clamp(CALMLY, 1.))) {
            self.still = picture_of(picture);
            self.still_at = Some(Instant::now());
            cx.emit(NewStill);
        }
        cx.notify();
    }
}

impl<S: Scene> Render for Live<S> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (texture, place, entity) = (self.texture, self.place.clone(), cx.entity().downgrade());
        let view = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let before = place.replace(Place { bounds, seen: Instant::now(), is_hidden: false });
                if before.bounds.size != bounds.size || before.is_hidden {
                    entity.update(cx, |this, _| this.wake()).ok();
                }
                window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                    entity.update(cx, |this, _| this.touch(event.position, bounds)).ok();
                });
                let Some((texture, size)) = texture else { return };
                let (wide, high) = (size.width.0 as f32, size.height.0 as f32);
                let zoom = (bounds.size.width.as_f32() / wide).max(bounds.size.height.as_f32() / high);
                let whole = Bounds::centered_at(bounds.center(), gpui_kit::size(px(wide * zoom), px(high * zoom)));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if let Err(error) = window.paint_dynamic_texture(whole, texture) {
                        tracing::debug!(%error, "the picture of a scene is gone");
                    }
                });
            },
        );
        div().absolute().inset_0().child(view.absolute().inset_0())
    }
}

impl<S: Scene> Drop for Live<S> {
    fn drop(&mut self) {
        if let Some((texture, _)) = self.texture {
            texture.remove();
        }
    }
}

pub(crate) fn picture_of(Picture { size: (width, height), bytes, stride }: Picture) -> Option<Arc<RenderImage>> {
    let row = width as usize * 4;
    let tight = if stride as usize == row {
        bytes
    } else {
        bytes.chunks_exact(stride as usize).flat_map(|line| &line[..row]).copied().collect()
    };
    Some(Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::from_raw(width, height, tight)?)])))
}
