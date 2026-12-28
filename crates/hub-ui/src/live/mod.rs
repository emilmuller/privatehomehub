//! Pictures that the graphics card draws beside the app, one for each that the screen shows, for as long as somebody can
//! see them. Nothing in the window waits for them, and on Windows nothing in it is drawn again for them either.

mod clock;
mod desk;
mod smoothness;
mod trouble;

use std::{cell::Cell, marker::PhantomData, rc::Rc, sync::Arc, time::Duration};

use futures::{
    FutureExt, StreamExt,
    channel::{mpsc, oneshot},
    future::{BoxFuture, LocalBoxFuture},
    select_biased,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, AsyncWindowContext, Bounds, ContentMask, Context, Corners, EventEmitter,
    MouseMoveEvent, Pixels, Point, RenderImage, Size, Subscription, Task, WeakEntity, Window, canvas, div, ease_in_out,
    point, px,
};
use hub_gpu::Picture;
use image::{Frame, RgbaImage};
use web_time::Instant;

use crate::{
    MovingPicture,
    covered::is_covered,
    effects::{Effects, effects, observe_effects},
    moving::ReadPicture,
    number_of,
    system::wants_motion,
    watch::{is_watched, mark},
};
use clock::Clock;
use desk::{Desk, Done, Drawn, Order};
use smoothness::Count;

pub use hub_gpu::Scene;
pub use smoothness::Smoothness;
pub use trouble::Trouble;

/// What there is to know when somebody asks for the next picture.
#[derive(Debug, Clone, Copy)]
pub struct Beat {
    /// The size of the scene in the window.
    pub view: Size<Pixels>,
    /// The size of the picture, in pixels.
    pub size: (u32, u32),
    /// How many of those there are for one pixel of the window.
    pub scale: f32,
    /// Seconds since the last picture.
    pub passed: f32,
    /// Seconds that the scene has moved for. They pass slowly when nothing happens in the window, and stop when nobody
    /// looks.
    pub life: f32,
    /// Where the pointer pulls the scene, from -1 to 1. It follows softly.
    pub lean: Point<f32>,
    /// Seconds since the first picture was there.
    pub shown_for: f32,
    /// Whether this computer shows movement. Otherwise everything has to be where it goes in the end.
    pub moves: bool,
    /// Whether there is a graphics card. Without one, a picture can take half a second and all of the processor.
    pub has_card: bool,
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
    picture: Option<MovingPicture>,
    /// Stands there until there is one that moves.
    at_rest: Option<Arc<RenderImage>>,
    /// Whether the graphics card may draw into the window. If it cannot, the app brings each picture there.
    is_direct: bool,
    still: Option<Arc<RenderImage>>,
    still_at: Option<Instant>,
    wants_stills: bool,
    instead: Option<Instead>,
    sharper: Option<Sharper>,
    /// What that brought, which lies over the picture at rest.
    sharp: Option<Sharp<Rc<MovingPicture>>>,
    /// Whether to show that until the scene is ready, because it takes longer than usual.
    waits: bool,
    began: Option<Instant>,
    clock: Clock,
    life: f32,
    /// How fast the scene lives, from 0 to 1.
    pace: f32,
    calms_down: bool,
    /// When the last picture was asked for.
    last: Instant,
    pull: Point<f32>,
    lean: Point<f32>,
    touched: Instant,
    effort: Effort,
    count: Count,
    /// Whether the system wants to see movement, and when it said so.
    moves: (bool, Instant),
    effects: Effects,
    place: Rc<Cell<Place>>,
    /// How many frames had shown the picture when the last one was asked for, and how many pictures nobody has seen.
    drawn: (u64, u32),
    wake: mpsc::UnboundedSender<()>,
    _drawing: Task<()>,
    _subscriptions: [Subscription; 2],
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

/// Makes a picture for when the graphics card cannot.
type Instead = Arc<dyn Fn() -> Option<Picture> + Send + Sync>;

/// Brings a sharper one, for so many pixels of the screen.
type Sharper = Rc<dyn Fn((u32, u32)) -> LocalBoxFuture<'static, Option<Sharp<ReadPicture>>>>;

/// The part of a picture that can be seen in the window, with a pixel for each one of the screen if it has that many.
#[derive(Clone)]
pub(crate) struct Sharp<P> {
    pub picture: P,
    /// Where it is in the whole: from the left, from the top, and how much of its width and its height that is.
    pub part: [f32; 4],
}

/// There is a picture of the scene now.
pub struct Began;

/// There is a new still picture, for whatever looks at the scene out of focus. See [`Live::with_stills`].
pub struct NewStill;

impl<S: Scene> EventEmitter<Began> for Live<S> {}
impl<S: Scene> EventEmitter<NewStill> for Live<S> {}

/// When a scene only turns, such as a planet: every picture that most screens can show, and half of them when it has
/// calmed down.
pub const TURNING: Tempo = Tempo::new(12, 30);
/// With wind and waves in it: also every picture of a fast screen, and those of most screens when it has calmed down.
pub const DRIFTING: Tempo = Tempo::new(6, 12);
/// What was painted this short a time ago is still there.
const JUST_NOW: Duration = Duration::from_millis(50);
/// So many pictures in a row that no frame has shown mean that something else is in its place. A frame can be late.
const UNSEEN: u32 = 4;
/// While it stands still, for the time of day.
const STILL: Duration = Duration::from_secs(60);
/// How long the graphics card keeps a scene that nobody sees. Some are large, and other programs may need the room.
pub(crate) const KEEP: Duration = Duration::from_secs(20);
/// How often to look whether other windows hide this one, while one of them is in use.
const LOOK: Duration = Duration::from_millis(400);
/// How often whatever shows the scene out of focus gets a new picture, at its full pace. That takes some work, and
/// nobody sees the difference.
const REFOCUS: Duration = Duration::from_millis(700);
/// With [reduced effects](Effects::Reduced) no picture is good for less than this, and each has this part of the pixels
/// in a line.
const REDUCED: (Duration, f32) = (Duration::from_millis(30), 0.75);
/// Seconds after which it calms down, if nothing happens in the window, and how fast it moves from then on.
const CALM: f32 = 6.;
const CALMLY: f32 = 0.25;
/// More pixels than this nobody sees while everything moves. When the app has to bring them, it is fewer.
const LARGEST: f32 = 8_300_000.;
const LARGEST_TO_BRING: f32 = 3_700_000.;

/// How long the picture at rest takes to become sharp.
const SHARPENS: Duration = Duration::from_millis(400);
/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(150);

/// Whether scenes move here. A page does not get at the graphics card in a way that a scene could use yet, so it has
/// their pictures.
pub const MOVES: bool = !cfg!(target_family = "wasm");

impl<S: Scene> Live<S> {
    /// `set_up` gets the scene ready on the graphics card with this name, in the background and again whenever nobody saw
    /// it for a while. `direct` says what to draw next, and how long that is good for.
    pub fn new(
        set_up: impl Fn(Option<String>) -> BoxFuture<'static, anyhow::Result<S>> + 'static,
        direct: impl FnMut(Beat, &mut Window, &mut App) -> (S::Shot, Good) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (wake, woken) = mpsc::unbounded();
        let drawing = cx.spawn_in(window, async move |this, cx| {
            let mut drawing = Drawing { this, woken, desk: None, covered: Instant::now(), failed: 0, has_told: false };
            // Whoever showed it is gone.
            let _: Option<()> = drawing.go_on(set_up, direct, cx).await;
        });
        cx.on_release(|this, cx| {
            if let Some(picture) = this.at_rest.take() {
                cx.drop_image(picture, None);
            }
        })
        .detach();
        let now = Instant::now();
        Self {
            picture: None,
            at_rest: None,
            is_direct: true,
            still: None,
            still_at: None,
            wants_stills: false,
            instead: None,
            sharper: None,
            sharp: None,
            waits: false,
            began: None,
            clock: Clock::new(),
            life: 0.,
            pace: 1.,
            calms_down: true,
            last: now,
            pull: Point::default(),
            lean: Point::default(),
            touched: now,
            effort: Effort::default(),
            count: Count::default(),
            moves: (wants_motion(), now),
            effects: effects(window, cx),
            place: Rc::new(Cell::new(Place { bounds: Bounds::default(), seen: now, is_hidden: false })),
            drawn: (0, 0),
            wake,
            _drawing: drawing,
            _subscriptions: [
                cx.observe_window_activation(window, |this, _, _| this.wake()),
                observe_effects(cx, |this, _| this.wake()),
            ],
            scene: PhantomData,
        }
    }

    /// Brings a [`NewStill`] now and then.
    pub fn with_stills(mut self) -> Self {
        self.wants_stills = true;
        self
    }

    /// Always moves at its full pace, for rain and everything else that has one.
    pub fn at_full_pace(mut self) -> Self {
        self.calms_down = false;
        self
    }

    /// What to show if the graphics card cannot draw the scene. It is made in the background.
    pub fn or_show(mut self, instead: impl Fn() -> Option<Picture> + Send + Sync + 'static) -> Self {
        self.instead = Some(Arc::new(instead));
        self
    }

    /// Where scenes don't move, a picture follows that is as sharp as the screen.
    #[cfg(target_family = "wasm")]
    pub(crate) fn then_sharper(
        mut self,
        sharper: impl Fn((u32, u32)) -> LocalBoxFuture<'static, Option<Sharp<ReadPicture>>> + 'static,
    ) -> Self {
        self.sharper = Some(Rc::new(sharper));
        self
    }

    /// Shows that also until the scene is ready, for one that has to be downloaded first.
    pub fn which_takes_long(mut self, takes_long: bool) -> Self {
        self.waits = takes_long;
        self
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

    /// The scene as it was a moment ago, in small.
    pub fn still(&self) -> Option<Arc<RenderImage>> {
        self.still.clone()
    }

    /// When the first picture was there.
    pub fn began(&self) -> Option<Instant> {
        self.began
    }

    /// Whether there is a picture that moves.
    pub fn is_moving(&self) -> bool {
        self.picture.is_some() && self.can_move()
    }

    /// Whether a graphics card draws the scene, as far as anybody knows.
    pub fn has_card(&self) -> bool {
        !self.effort.is_processor
    }

    /// How smooth it was since somebody asked the last time.
    pub fn smoothness(&mut self) -> Smoothness {
        self.count.take()
    }

    fn can_move(&self) -> bool {
        self.moves.0 && self.effects != Effects::Off && !self.effort.is_too_much()
    }

    fn touch(&mut self, at: Point<Pixels>, bounds: Bounds<Pixels>) {
        let part =
            |at: Pixels, from: Pixels, length: Pixels| ((at - from) / length.max(px(1.)) * 2. - 1.).clamp(-1., 1.);
        self.pull =
            point(part(at.x, bounds.origin.x, bounds.size.width), part(at.y, bounds.origin.y, bounds.size.height));
        self.touched = Instant::now();
    }

    /// What there is to know for the next picture, which belongs to this frame of the screen, and whether anybody sees it.
    fn beat(&mut self, frame: Instant, window: &Window, cx: &App) -> (Beat, bool) {
        self.effects = effects(window, cx);
        let passed = self.clock.tick(frame);
        let is_shown = self.is_shown();
        self.last = Instant::now();
        let place = self.place.get();
        self.place.set(Place { is_hidden: !is_shown, ..place });

        // Asking the system takes longer than everything else here.
        if self.moves.1.elapsed() > Duration::from_secs(2) {
            self.moves = (wants_motion(), Instant::now());
        }
        let moves = self.can_move();
        // It never stops at once, as nothing that heavy does.
        let pace = match self.touched.elapsed().as_secs_f32() {
            _ if !moves || !is_shown => 0.,
            untouched if self.calms_down && untouched > CALM => CALMLY,
            _ => 1.,
        };
        self.pace += (pace - self.pace) * if self.calms_down { 1. - (-passed * 1.6).exp() } else { 1. };
        self.life += passed * self.pace;
        let follow = 1. - (-passed * 2.4).exp();
        self.lean += (self.pull - self.lean) * follow;

        let view = if place.bounds.size.width > px(0.) { place.bounds.size } else { window.viewport_size() };
        let (width, height) = (view.width.as_f32().max(1.), view.height.as_f32().max(1.));
        let largest = if self.is_direct { LARGEST } else { LARGEST_TO_BRING };
        let most = window.scale_factor().min((largest / (width * height)).sqrt());
        let detail = if self.effects == Effects::All { self.effort.detail } else { self.effort.detail.min(REDUCED.1) };
        let scale = if self.pace > 0.02 { most * detail } else { most };
        let size = ((width * scale).round().max(1.) as u32, (height * scale).round().max(1.) as u32);
        let shown_for = self.began.map_or(0., |then| then.elapsed().as_secs_f32());
        let has_card = self.has_card();
        (Beat { view, size, scale, passed, life: self.life, lean: self.lean, shown_for, moves, has_card }, is_shown)
    }

    /// Whether the last pictures were in the window, or something else is in their place.
    fn is_shown(&mut self) -> bool {
        if self.began.is_none() {
            return true;
        }
        let Some(drawn) = self.picture.as_ref().and_then(MovingPicture::drawn) else {
            // It is painted with every new picture.
            return self.place.get().seen + JUST_NOW >= self.last;
        };
        let (before, unseen) = self.drawn;
        self.drawn = (drawn, if drawn == before { unseen + 1 } else { 0 });
        self.drawn.1 < UNSEEN
    }

    /// How long the next picture can wait.
    fn wait(&self, good: Good) -> Duration {
        // After each picture the graphics card has as much time for everything else. A slow one leaves out frames of the
        // screen for that.
        let at_ease = Duration::from_secs_f32(self.effort.takes * 2.).min(Duration::from_millis(90));
        let at_ease = if self.effects == Effects::All { at_ease } else { at_ease.max(REDUCED.0) };
        let away = self.pull - self.lean;
        let follows = self.pace > 0.02 && away.x.abs() + away.y.abs() > 0.02;
        match good {
            Good::Never | Good::Moving(_) if !self.can_move() => STILL,
            Good::Never => at_ease,
            Good::Moving(_) if follows => at_ease,
            Good::Moving(tempo) if self.pace > 0.02 => tempo.at(self.pace).max(at_ease),
            Good::Moving(_) => STILL,
            Good::For(time) => time.max(at_ease),
        }
    }

    fn bring_pictures(&mut self, why: &anyhow::Error) {
        tracing::info!(%why, "the graphics card cannot draw into the window, so the app brings each picture there");
        self.is_direct = false;
    }

    fn show(&mut self, drawn: Drawn, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        match drawn.picture {
            Done::Sheet(sheet) => {
                if let Some(sheets) = drawn.sheets {
                    self.picture = Some(MovingPicture::on(sheets)?);
                    cx.notify();
                }
                if let Some(picture) = &mut self.picture {
                    picture.show(sheet, window)?;
                }
            }
            Done::Picture(picture) => {
                match &mut self.picture {
                    Some(shown) if shown.size() == picture.size => {
                        shown.write(&picture.bytes, picture.stride, window)?;
                    }
                    shown => *shown = Some(MovingPicture::new(picture.size, &picture.bytes, picture.stride, window)?),
                }
                cx.notify();
            }
            Done::NotThere(error) => {
                self.bring_pictures(&error);
                return Ok(());
            }
        }
        if let Some(size) = self.picture.as_ref().map(MovingPicture::size) {
            self.count.add(drawn.took, size, self.is_direct);
        }
        if is_watched()
            && let Some(seen) = self.count.take_now_and_then()
        {
            mark(&format!("scene: {seen:?}"));
        }
        self.at_rest = None;
        self.begins(drawn.still.and_then(picture_of), cx);
        Ok(())
    }

    /// There is something to see, and maybe a new still picture of it.
    fn begins(&mut self, still: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if self.began.is_none() {
            self.began = Some(Instant::now());
            cx.emit(Began);
        }
        if still.is_some() {
            (self.still, self.still_at) = (still, Some(Instant::now()));
            cx.emit(NewStill);
        }
    }

    fn wants_still(&self) -> bool {
        let pause = REFOCUS.div_f32(self.pace.clamp(CALMLY, 1.));
        self.wants_stills && self.still_at.is_none_or(|then| then.elapsed() > pause)
    }
}

/// How hard the graphics card has to work, and what follows from that.
struct Effort {
    /// Pictures that have been drawn. The first ones take longer everywhere.
    pictures: u32,
    /// How many of the pixels in a line it draws while the scene moves, from 0 to 1.
    detail: f32,
    /// How long a picture takes, on average.
    takes: f32,
    /// When `detail` was changed.
    since: Instant,
    /// Pictures in a row that took too long.
    slow: u32,
    /// Until when the scene stands still, because this computer cannot do it now, and how long the next break is.
    rests: Option<Instant>,
    rest: Duration,
    /// There is no graphics card, and the processor has better things to do.
    is_processor: bool,
}

impl Default for Effort {
    fn default() -> Self {
        let (since, rest) = (Instant::now(), Duration::from_secs(30));
        Self { pictures: 0, detail: 1., takes: 0., since, slow: 0, rests: None, rest, is_processor: false }
    }
}

impl Effort {
    /// Pictures that say nothing about how fast a computer is.
    const REHEARSALS: u32 = 2;
    /// A graphics card that needs longer than this for a picture gets one with fewer pixels while everything moves, so
    /// that it has time for other programs as well.
    const AT_EASE: f32 = 0.008;
    /// But no fewer than this part of the width, because it would look out of focus.
    const FEWEST: f32 = 0.6;
    /// A computer that needs longer even so shows a still picture.
    const SLOW: f32 = 0.045;
    /// How many pictures in a row have to be that slow, because every computer is busy with something else now and then.
    const TOO_MANY: u32 = 12;

    fn learn(&mut self, took: Duration, is_real: bool) {
        self.pictures += 1;
        self.is_processor = !is_real;
        let took = took.as_secs_f32();
        if self.pictures <= Self::REHEARSALS {
            self.takes = took;
            if self.pictures == Self::REHEARSALS {
                self.detail = (Self::AT_EASE / took).sqrt().clamp(Self::FEWEST, 1.);
                self.since = Instant::now();
            }
            return;
        }
        self.takes += (took - self.takes) * 0.05;
        self.slow = if took > Self::SLOW { self.slow + 1 } else { 0 };
        if self.slow >= Self::TOO_MANY {
            // Something else needs the graphics card, or it is an old one.
            tracing::info!(took, "the scene stands still for a while, because each picture takes too long");
            self.rests = Some(Instant::now() + self.rest);
            (self.rest, self.slow) = ((self.rest * 4).min(Duration::from_secs(3600)), 0);
        } else if self.since.elapsed() > Duration::from_secs(3) {
            // Each step changes the size of the picture, so there are few of them, and none back and forth.
            let detail = if self.takes > Self::AT_EASE * 1.5 {
                (self.detail * 0.85).max(Self::FEWEST)
            } else if self.takes < Self::AT_EASE * 0.5 {
                (self.detail * 1.15).min(1.)
            } else {
                self.detail
            };
            (self.detail, self.since) = (detail, Instant::now());
        }
    }

    fn is_too_much(&self) -> bool {
        self.is_processor || self.rests.is_some_and(|until| Instant::now() < until)
    }
}

/// What goes on behind a [`Live`].
struct Drawing<S: Scene> {
    this: WeakEntity<Live<S>>,
    woken: mpsc::UnboundedReceiver<()>,
    desk: Option<Desk<S>>,
    /// When somebody looked the last time whether other windows hide this one.
    covered: Instant,
    /// How often in a row it went wrong.
    failed: u32,
    /// Whether people can read that something is the matter.
    has_told: bool,
}

impl<S: Scene> Drawing<S> {
    /// One picture after the other. It ends when nobody has the scene any more.
    async fn go_on(
        &mut self,
        set_up: impl Fn(Option<String>) -> BoxFuture<'static, anyhow::Result<S>>,
        mut direct: impl FnMut(Beat, &mut Window, &mut App) -> (S::Shot, Good),
        cx: &mut AsyncWindowContext,
    ) -> Option<()> {
        if !MOVES {
            return self.stand_still(cx).await;
        }
        let mut frame = Instant::now();
        loop {
            self.until_uncovered(cx).await?;
            let mut desk = match self.desk.take() {
                Some(desk) => desk,
                None => {
                    let card = self.this.update_in(cx, |_, window, _| desk::card(window)).ok()?;
                    let set_up = cx.background_executor().spawn(set_up(card.clone()));
                    if self.this.read_with(cx, |this, _| this.waits && this.began.is_none()).ok()? {
                        self.show_instead(cx).await?;
                    }
                    match set_up.await {
                        Ok(scene) => {
                            let desk = Desk::new(scene);
                            let is_processor = !desk.gpu().is_real;
                            self.this.update(cx, |this, _| this.effort.is_processor = is_processor).ok()?;
                            desk
                        }
                        Err(error) => {
                            self.fail(card, error, cx).await?;
                            continue;
                        }
                    }
                }
            };
            // Whatever happens from here on is not in this picture, so it has to bring the next one.
            while self.woken.try_recv().is_ok() {}
            let (order, wait, next) = self
                .this
                .update_in(cx, |this, window, cx| {
                    let (beat, is_seen) = this.beat(frame, window, cx);
                    let (shot, good) = direct(beat, window, cx);
                    if !is_seen {
                        // If it is still in the window, it is painted again now, and goes on.
                        cx.notify();
                    }
                    let wait = is_seen.then(|| this.wait(good));
                    // The screen goes on while this one is drawn.
                    (Order { shot, is_direct: this.is_direct, still: this.wants_still() }, wait, next_frame(window))
                })
                .ok()?;
            let drawn = cx.background_executor().spawn(async move { (desk.draw(order), desk) });
            let (drawn, desk) = drawn.await;
            let (card, is_real) = (desk.gpu().name.clone(), desk.gpu().is_real);
            let is_there = !matches!(drawn, Ok(Drawn { picture: Done::NotThere(_), .. }));
            let shown = match drawn {
                Ok(drawn) => {
                    let has_told = &mut self.has_told;
                    let show = |this: &mut Live<S>, window: &mut Window, cx: &mut Context<Live<S>>| {
                        if is_there {
                            this.effort.learn(drawn.took, is_real);
                        }
                        let is_slow = this.effort.is_too_much();
                        if std::mem::replace(has_told, is_slow) != is_slow {
                            trouble::tell(is_slow.then(|| Trouble::slow(&card, is_real)), cx);
                        }
                        this.show(drawn, window, cx)
                    };
                    self.this.update_in(cx, show).ok()?
                }
                Err(error) => Err(error),
            };
            if let Err(error) = shown {
                cx.background_executor().spawn(async move { drop(desk) }).detach();
                self.fail(Some(card), error, cx).await?;
                continue;
            }
            self.desk = Some(desk);
            if !is_there {
                // The app brings this one, and there was nothing to see yet.
                continue;
            }
            self.failed = 0;
            frame = self.until_next(frame, wait, next, cx).await?;
        }
    }

    /// Waits for the frame of the screen that the next picture belongs to, and says when that began. Without `wait`,
    /// nobody sees the scene.
    async fn until_next(
        &mut self,
        last: Instant,
        wait: Option<Duration>,
        mut next: oneshot::Receiver<Instant>,
        cx: &mut AsyncWindowContext,
    ) -> Option<Instant> {
        /// Longer than any screen needs from one to the next.
        const LONG: Duration = Duration::from_millis(100);
        match wait {
            None => {
                if !self.is_woken(KEEP, cx).await {
                    self.put_away(cx);
                    self.woken.next().await?;
                }
            }
            Some(wait) if wait > LONG => {
                self.is_woken(wait.saturating_sub(last.elapsed()), cx).await;
            }
            Some(_) => {}
        }
        let wait = wait.filter(|wait| *wait <= LONG).unwrap_or_default();
        let mut before = last;
        loop {
            // Nothing comes while the window is minimized, or on another desktop.
            let mut timer = cx.background_executor().timer(KEEP).fuse();
            let frame = select_biased! { frame = next => frame.ok(), () = timer => None };
            let frame = match frame {
                Some(frame) => frame,
                None => {
                    self.put_away(cx);
                    next = self.this.update_in(cx, |_, window, _| next_frame(window)).ok()?;
                    (&mut next).await.unwrap_or_else(|_| Instant::now())
                }
            };
            // The one that is closest to the time, so that all of them are equally far apart.
            let apart = frame.saturating_duration_since(before).min(wait);
            if frame + apart / 2 >= last + wait {
                return Some(frame);
            }
            before = frame;
            next = self.this.update_in(cx, |_, window, _| next_frame(window)).ok()?;
        }
    }

    /// Waits for as long as nothing of the window can be seen, because other ones lie in front of it.
    async fn until_uncovered(&mut self, cx: &mut AsyncWindowContext) -> Option<()> {
        if self.covered.elapsed() < LOOK {
            return Some(());
        }
        let mut waits = Duration::ZERO;
        loop {
            let behind = |_: &mut Live<S>, window: &mut Window, _: &mut Context<Live<S>>| {
                number_of(window).filter(|_| !window.is_window_active())
            };
            let window = self.this.update_in(cx, behind).ok()?;
            let is_hidden = match window {
                Some(window) => cx.background_executor().spawn(async move { is_covered(window) }).await,
                None => false,
            };
            self.covered = Instant::now();
            if !is_hidden {
                return Some(());
            }
            self.is_woken(LOOK / 2, cx).await;
            waits += LOOK / 2;
            if waits > KEEP {
                self.put_away(cx);
            }
        }
    }

    /// Something does not work. The app says so, and tries again now and then, because it can be over soon: a driver was
    /// updated, or the computer has just been asleep.
    async fn fail(&mut self, card: Option<String>, error: anyhow::Error, cx: &mut AsyncWindowContext) -> Option<()> {
        const PAUSES: [u64; 5] = [1, 3, 15, 60, 300];
        tracing::warn!(%error, ?card, times = self.failed + 1, "a scene cannot be drawn");
        let pause = Duration::from_secs(PAUSES[(self.failed as usize).min(PAUSES.len() - 1)]);
        self.failed += 1;
        let began = self.this.read_with(cx, |this, _| this.began.is_some()).ok()?;
        // Once it can happen to everybody.
        if self.failed > 1 {
            self.has_told = true;
            let trouble = Trouble::failed(card, &error);
            self.this.update(cx, |_, cx| trouble::tell(Some(trouble), cx)).ok()?;
        }
        if !began {
            self.show_instead(cx).await?;
        }
        cx.background_executor().timer(pause).await;
        Some(())
    }

    /// Shows a picture that needs no graphics card, if there is one.
    async fn show_instead(&self, cx: &mut AsyncWindowContext) -> Option<()> {
        if let Some(instead) = self.this.read_with(cx, |this, _| this.instead.clone()).ok()? {
            let picture = cx.background_executor().spawn(async move { instead() }).await;
            self.this
                .update(cx, |this, cx| {
                    let Some(picture) = picture.and_then(picture_of) else { return };
                    this.at_rest = Some(picture.clone());
                    this.begins(this.wants_stills.then_some(picture), cx);
                    cx.notify();
                })
                .ok()?;
        }
        Some(())
    }

    /// Shows pictures only: the one that is there at once, and then as sharp a one as the window needs.
    async fn stand_still(&mut self, cx: &mut AsyncWindowContext) -> Option<()> {
        self.show_instead(cx).await?;
        let sharper = self.this.read_with(cx, |this, _| this.sharper.clone()).ok()??;
        let mut has = (0, 0);
        loop {
            let size = |this: &mut Live<S>, window: &mut Window, _: &mut Context<Live<S>>| {
                let pixels = |side: Pixels| (side.as_f32() * window.scale_factor()).round() as u32;
                let Size { width, height } = this.place.get().bounds.size;
                (pixels(width), pixels(height))
            };
            let wants = self.this.update_in(cx, size).ok()?;
            if wants != has
                && wants.0.min(wants.1) > 0
                && let Some(Sharp { picture, part }) = sharper(wants).await
            {
                has = wants;
                let show = |this: &mut Live<S>, window: &mut Window, cx: &mut Context<Live<S>>| {
                    match MovingPicture::read(&picture, window) {
                        Ok(picture) => this.sharp = Some(Sharp { picture: Rc::new(picture), part }),
                        Err(error) => tracing::warn!(%error, "the window has no room for a sharp picture"),
                    }
                    cx.notify();
                };
                self.this.update_in(cx, show).ok()?;
            }
            self.woken.next().await?;
            while self.is_woken(STILL_RESIZING, cx).await {}
        }
    }

    /// Returns whether something happened before that much time had passed.
    async fn is_woken(&mut self, after: Duration, cx: &AsyncWindowContext) -> bool {
        let mut timer = cx.background_executor().timer(after).fuse();
        select_biased! { () = timer => false, _ = self.woken.next() => true }
    }

    /// Gives the room on the graphics card back.
    fn put_away(&mut self, cx: &AsyncWindowContext) {
        if let Some(desk) = self.desk.take() {
            cx.background_executor().spawn(async move { drop(desk) }).detach();
        }
    }
}

/// Tells when the screen shows the next frame.
fn next_frame(window: &Window) -> oneshot::Receiver<Instant> {
    let (tell, told) = oneshot::channel();
    // Whoever asked may be gone by then.
    window.on_next_frame(move |_, _| _ = tell.send(Instant::now()));
    told
}

impl<S: Scene> Render for Live<S> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (place, entity) = (self.place.clone(), cx.entity());
        let view = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let before = place.replace(Place { bounds, seen: Instant::now(), is_hidden: false });
                if before.bounds.size != bounds.size || before.is_hidden {
                    entity.update(cx, |this, _| {
                        this.drawn.1 = 0;
                        this.wake();
                    });
                }
                let touched = entity.downgrade();
                window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                    touched.update(cx, |this, _| this.touch(event.position, bounds)).ok();
                });
                let live = entity.read(cx);
                let (picture, at_rest) = (live.picture.as_ref(), live.at_rest.clone());
                let still = at_rest.as_ref().map(size_of);
                let Some(size) = picture.map(|picture| picture.size()).or(still) else { return };
                let whole = filling(bounds, size);
                window.with_content_mask(Some(ContentMask { bounds }), |window| match (picture, at_rest) {
                    (Some(picture), _) => picture.paint(whole, window),
                    (None, Some(still)) => _ = window.paint_image(whole, whole, Corners::default(), still, 0, false),
                    (None, None) => {}
                });
            },
        );
        // It lies right over the same part of the other one, which can be seen beside it while the window grows.
        let sharp =
            self.sharp.clone().zip(self.at_rest.as_ref().map(size_of)).map(|(Sharp { picture, part }, size)| {
                let paint = move |bounds: Bounds<Pixels>, (): (), window: &mut Window, _: &mut App| {
                    let whole = filling(bounds, size);
                    let [left, top, width, height] = part;
                    let place = Bounds {
                        origin: whole.origin + point(whole.size.width * left, whole.size.height * top),
                        size: Size::new(whole.size.width * width, whole.size.height * height),
                    };
                    window.with_content_mask(Some(ContentMask { bounds }), |window| picture.paint(place, window));
                };
                let comes = Animation::new(SHARPENS).with_easing(ease_in_out);
                let layer = div().absolute().inset_0().child(canvas(|_, _, _| {}, paint).size_full());
                layer.with_animation("sharp", comes, |layer, share| layer.opacity(share))
            });
        div().absolute().inset_0().child(view.absolute().inset_0()).children(sharp)
    }
}

fn size_of(picture: &Arc<RenderImage>) -> (u32, u32) {
    let size = picture.size(0);
    (size.width.0 as u32, size.height.0 as u32)
}

/// Where a picture of this size goes so that it covers everything.
fn filling(bounds: Bounds<Pixels>, (wide, high): (u32, u32)) -> Bounds<Pixels> {
    let (wide, high) = (wide as f32, high as f32);
    let zoom = (bounds.size.width.as_f32() / wide).max(bounds.size.height.as_f32() / high);
    Bounds::centered_at(bounds.center(), Size::new(px(wide * zoom), px(high * zoom)))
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
