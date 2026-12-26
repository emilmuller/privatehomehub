mod cover;
pub(crate) mod scene;
mod sky;
mod weather;

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, Bounds, BoxShadow, Context, Corners, Entity, Global, Hsla, ObjectFit, Pixels,
    RenderImage, Size, Subscription, Task, Window, black, canvas, div, ease_in_out, img, linear_color_stop,
    linear_gradient, px,
};
use hub_protocol::background::Scene;
use hub_scenes::Stage;
use uuid::Uuid;
use web_time::Instant;

pub use scene::expect_scene;
pub use sky::{Place, Sky};
pub use weather::Weather;

use crate::{
    ActiveStyle,
    live::{Began, Live, NewStill},
    style::Outside,
    watch::mark,
};
use cover::{Cover, Lie, TITLE_BAR, shade, shade_title};
use scene::{Down, show};

/// The scene behind a window that has no photo, wherever there is a [`Backdrop`].
struct Behind(Scene);

impl Global for Behind {}

/// Says which one it is. Until then it is the earth.
pub fn set_scene(scene: Scene, cx: &mut App) {
    if scene_behind(cx) != scene {
        cx.set_global(Behind(scene));
    }
}

fn scene_behind(cx: &App) -> Scene {
    cx.try_global::<Behind>().map_or(Scene::Earth, |behind| behind.0)
}

/// A photo for a [`Backdrop`].
#[derive(Clone)]
pub struct BackdropPhoto {
    /// Which photo it is. The same one can come again when a sharper picture of it is there.
    pub photo: Uuid,
    pub picture: Arc<RenderImage>,
    /// How far down in it the people are, from 0 to 1. They stay in view, whatever shape the window has.
    pub people: Option<f32>,
}

/// The picture that a window is about: a photo, or as long as there is none, a [scene](set_scene). It can also be
/// [clear](Self::clear), and then the window looks like all others.
pub struct Backdrop {
    photo: Option<BackdropPhoto>,
    /// The scene, while it is to be seen.
    scene: Option<Shown>,
    /// The one that was there before, until the new one covers it.
    last_scene: Option<Shown>,
    /// Whether nothing is behind the page.
    is_clear: bool,
    /// Whether something else than the scene is about to come, see [`Self::wait_for_photo`].
    waits_long: bool,
    /// Whether somebody is in, so that the scene is close.
    is_home: bool,
    /// The photo that was shown before.
    before: Option<BackdropPhoto>,
    /// Counts the pictures, so that each one fades in once.
    turn: usize,
    /// Whether the photo has been drawn once. That can take a moment, so only then it begins to fade in.
    is_drawn: bool,
    /// When the photo is there in full, once it has been drawn.
    there: Instant,
    /// How long the photo waits before it fades in.
    wait: Duration,
    /// Lies over the top of the picture, so that the words in the title bar read well.
    shade: Hsla,
    size: Size<Pixels>,
    shading: Task<()>,
    turning: Task<()>,
    _subscriptions: [Subscription; 3],
}

/// A scene in a backdrop.
struct Shown {
    scene: Scene,
    live: Entity<Live<Stage>>,
    down: Down,
    /// Tells one from the next, so that each one fades in once.
    turn: usize,
    /// Whether there is a picture of it yet.
    is_there: bool,
    _subscriptions: [Subscription; 2],
}

impl Shown {
    fn come_down(&self, cx: &mut App) {
        self.down.begin();
        self.live.update(cx, |live, _| live.liven());
    }

    /// How long until it is close enough for something else to take over.
    fn until_close(&self, cx: &App) -> Duration {
        if self.live.read(cx).is_moving() { self.down.until_close() } else { Duration::ZERO }
    }
}

/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(90);
const ARRIVE: Duration = Duration::from_millis(450);
/// How long the scene takes to come out of the dark, or out of the one before.
const UNVEIL: Duration = Duration::from_millis(650);
/// Until then a photo is there, or somebody who stays signed in is inside, and nobody needs the scene.
const PATIENCE: Duration = Duration::from_millis(900);
/// So long somebody can wait for a photo that is sure to come. After that, the scene is better than nothing.
const LONG_PATIENCE: Duration = Duration::from_secs(5);

impl Backdrop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = [
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.size != window.viewport_size() {
                    this.shade_title(STILL_RESIZING, window, cx);
                }
            }),
            // The home may be somewhere else than the app thought.
            cx.observe_global_in::<Outside>(window, |this, _, cx| {
                if let Some(shown) = &this.scene {
                    shown.live.read(cx).wake();
                }
            }),
            cx.observe_global_in::<Behind>(window, |this, window, cx| {
                if this.scene.is_some() {
                    this.show_scene(window, cx);
                }
            }),
        ];
        let turning = Self::scene_after(PATIENCE, window, cx);
        Self {
            photo: None,
            scene: None,
            last_scene: None,
            is_clear: false,
            waits_long: false,
            is_home: false,
            before: None,
            turn: 0,
            is_drawn: false,
            there: Instant::now(),
            wait: Duration::ZERO,
            shade: black().opacity(0.14),
            size: Size::default(),
            shading: Task::ready(()),
            turning,
            _subscriptions: subscriptions,
        }
    }

    /// Shows a photo. Without one, it is the scene.
    pub fn show(&mut self, photo: Option<BackdropPhoto>, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = match (&self.photo, &photo) {
            (Some(now), Some(new)) => Arc::ptr_eq(&now.picture, &new.picture),
            (None, None) => self.scene.is_some(),
            _ => false,
        };
        if is_same && !std::mem::take(&mut self.is_clear) {
            return;
        }
        let is_sharper = self.photo.as_ref().zip(photo.as_ref()).is_some_and(|(now, new)| now.photo == new.photo);
        if is_sharper && (!self.is_drawn || Instant::now() < self.there) {
            // It takes over where the soft one is on its way. The one before still fades below them.
            self.photo = photo;
            return cx.notify();
        }
        self.before = std::mem::replace(&mut self.photo, photo);
        self.turn += 1;
        self.wait = Duration::ZERO;
        if self.photo.is_some() {
            mark("there is a photo to draw");
            self.is_drawn = false;
            // Whatever is there stays until the photo comes.
            self.turning = Task::ready(());
            if let Some(shown) = &self.scene {
                shown.come_down(cx);
            }
        } else {
            self.show_scene(window, cx);
        }
        if !is_sharper {
            self.shade_title(Duration::ZERO, window, cx);
        }
        cx.notify();
    }

    /// The photo has been drawn once, without anybody seeing it. Now it comes.
    fn fade_in(&mut self, turn: usize, cx: &mut Context<Self>) {
        if self.is_drawn || self.turn != turn {
            return;
        }
        mark("the photo begins to fade in");
        self.is_drawn = true;
        self.wait = self.scene.as_ref().map_or(Duration::ZERO, |shown| shown.until_close(cx));
        let whole = self.wait + ARRIVE;
        self.there = Instant::now() + whole;
        // Once the photo hides the scene, nobody has to draw it any more.
        self.turning = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(whole).await;
            this.update(cx, |this, cx| {
                (this.scene, this.last_scene) = (None, None);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// A photo is about to come, or nothing at all, so nobody needs a scene until then.
    pub fn wait_for_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One that nobody has seen yet does not have to come either.
        if self.scene.as_ref().is_some_and(|shown| shown.is_there) || std::mem::replace(&mut self.waits_long, true) {
            return;
        }
        self.scene = None;
        self.turning = Self::scene_after(LONG_PATIENCE, window, cx);
    }

    /// Shows the scene if there is nothing else by then.
    fn scene_after(patience: Duration, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(patience).await;
            this.update_in(cx, |this, window, cx| {
                if this.photo.is_none() && !this.is_clear {
                    this.show_scene(window, cx);
                }
            })
            .ok();
        })
    }

    /// Takes everything away, so that the window looks like all others.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_clear, true) {
            return;
        }
        self.before = self.photo.take();
        self.turn += 1;
        self.turning = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ARRIVE).await;
            this.update(cx, |this, cx| {
                (this.before, this.scene, this.last_scene) = (None, None, None);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Shows the scene at once, until there is a photo.
    pub fn show_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_clear = false;
        self.turning = Task::ready(());
        let scene = scene_behind(cx);
        let is_right = |shown: &Shown| shown.scene == scene && shown.down.is_down() == self.is_home;
        if let Some(shown) = self.scene.as_ref().filter(|shown| is_right(shown)) {
            // Until there is a picture of it, the one before has to stay.
            if shown.is_there {
                self.drop_last_scene(cx);
            }
            return;
        }
        // The one that is there stays below the new one until that has covered it.
        let before = self.scene.take().filter(|shown| shown.is_there);
        let turn = before.as_ref().or(self.last_scene.as_ref()).map_or(0, |shown| shown.turn + 1);
        self.last_scene = before.or(self.last_scene.take());
        let down = if self.is_home { Down::already() } else { Down::default() };
        let live = show(scene, down.clone(), window, cx, Live::with_stills);
        let begins = cx.subscribe_in(&live, window, move |this, _, _: &Began, _, cx| {
            let Some(shown) = this.scene.as_mut().filter(|shown| shown.turn == turn) else { return };
            shown.is_there = true;
            this.drop_last_scene(cx);
            cx.notify();
        });
        let changes = cx.subscribe_in(&live, window, move |this, _, _: &NewStill, window, cx| {
            if this.scene.as_ref().is_some_and(|shown| shown.turn == turn) {
                this.shade_title(Duration::ZERO, window, cx);
            }
        });
        self.scene = Some(Shown { scene, live, down, turn, is_there: false, _subscriptions: [begins, changes] });
        cx.notify();
    }

    /// Takes the scene before away, once the new one has covered it.
    fn drop_last_scene(&mut self, cx: &mut Context<Self>) {
        self.turning = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNVEIL).await;
            this.update(cx, |this, _| this.last_scene = None).ok();
        });
    }

    /// Somebody comes in, so the scene comes closer.
    pub fn come_down(&mut self, cx: &mut App) {
        self.is_home = true;
        if let Some(shown) = &self.scene {
            shown.come_down(cx);
        }
    }

    /// Somebody leaves. Their photos are nobody else's business, unless it is the one that they chose for the sign-in. The
    /// scene is far away again.
    pub fn leave(&mut self, chosen: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        self.is_home = false;
        if !self.is_clear && self.photo.as_ref().is_some_and(|there| Some(there.photo) == chosen) {
            return;
        }
        self.show(None, window, cx);
        self.show_scene(window, cx);
    }

    /// How a photo lies in the window.
    fn lie(&self, people: Option<f32>) -> Lie {
        Lie { width: self.size.width.as_f32().max(1.), height: self.size.height.as_f32().max(1.), people }
    }

    /// What there is to see, and how it lies in the window.
    fn picture(&self, cx: &App) -> Option<(Arc<RenderImage>, Lie)> {
        let photo = self.photo.as_ref().map(|photo| (photo.picture.clone(), photo.people));
        let still = || Some((self.scene.as_ref()?.live.read(cx).still()?, None));
        let (picture, people) = photo.or_else(still)?;
        Some((picture, self.lie(people)))
    }

    /// Finds out what the title bar needs on what there is to see.
    fn shade_title(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self.shading = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let asked = this.update_in(cx, |this, window, cx| {
                this.size = window.viewport_size();
                this.picture(cx)
            });
            let Ok(Some((picture, lie))) = asked else { return };
            let shade = cx.background_executor().spawn(async move { shade_title(&picture, lie) }).await;
            this.update(cx, |this, cx| {
                this.shade = shade;
                cx.notify();
            })
            .ok();
        });
    }
}

/// Goes behind a few words that lie right on the picture, and fills what they are in. It is as dark as they need in that
/// place, so nobody sees it over a forest at night, and over snow it is a soft shade.
pub fn shade_behind(backdrop: &Entity<Backdrop>) -> impl IntoElement + use<> {
    /// How far it reaches beyond the words, and how softly it ends there.
    const BEYOND: Pixels = px(4.);
    let backdrop = backdrop.clone();
    let measure = move |words: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
        let (picture, lie) = backdrop.read(cx).picture(cx)?;
        Some(shade(&picture, lie, words))
    };
    let paint = |words: Bounds<Pixels>, color: Option<Hsla>, window: &mut Window, _: &mut App| {
        let Some(color) = color else { return };
        let soft = BoxShadow::new(px(0.), px(0.), color).blur_radius(BEYOND).spread_radius(BEYOND);
        window.paint_drop_shadows(words, Corners::all(words.size.height / 2. + BEYOND), &[soft]);
    };
    canvas(measure, paint).absolute().inset_0()
}

impl Render for Backdrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.size = window.viewport_size();
        let night = cx.style().by_night(cx).colors.window;
        let fill = |BackdropPhoto { picture, people, .. }: BackdropPhoto| {
            let size = picture.size(0);
            let (wide, high) = ((size.width.0 as f32).max(1.), (size.height.0 as f32).max(1.));
            let Cover { zoom, left, top } = self.lie(people).cover((wide, high));
            let picture = img(picture).object_fit(ObjectFit::Fill);
            let picture = picture.absolute().left(px(-left)).top(px(-top)).w(px(wide * zoom)).h(px(high * zoom));
            div().absolute().inset_0().overflow_hidden().bg(night).child(picture)
        };
        let (whole, wait) = (self.wait + ARRIVE, self.wait.as_secs_f32() / (self.wait + ARRIVE).as_secs_f32());
        let comes = move |t: f32| ease_in_out(((t - wait) / (1. - wait)).max(0.));
        let photo = self.photo.clone().map(|photo| {
            if !self.is_drawn {
                let turn = self.turn;
                cx.on_next_frame(window, move |this, _, cx| this.fade_in(turn, cx));
                return fill(photo).opacity(0.).into_any_element();
            }
            let comes = Animation::new(whole).with_easing(comes);
            fill(photo).with_animation(("photo", self.turn), comes, |this, t| this.opacity(t)).into_any_element()
        });
        let has_photo = photo.is_some();
        // A photo stays until the next one covers it, and otherwise it goes together with whoever it belongs to.
        let before = self.before.clone().map(|before| {
            fill(before).with_animation(("before", self.turn), Animation::new(ARRIVE), move |this, t| {
                this.opacity(if has_photo { 1. } else { 1. - t })
            })
        });
        let scenes = self.last_scene.iter().chain(&self.scene).map(|Shown { live, turn, is_there, .. }| {
            let layer = div().absolute().inset_0().child(live.clone());
            match is_there {
                true => {
                    let comes = Animation::new(UNVEIL).with_easing(ease_in_out);
                    layer.with_animation(("scene", *turn), comes, |this, t| this.opacity(t)).into_any_element()
                }
                // It has to be there to be drawn at all.
                false => layer.opacity(0.).into_any_element(),
            }
        });
        if self.is_clear {
            let goes = move |this: gpui_kit::Div, t: f32| this.opacity(1. - t);
            let last = div().absolute().inset_0().overflow_hidden().children(scenes).children(before);
            return last.with_animation(("clear", self.turn), Animation::new(ARRIVE), goes).into_any_element();
        }
        // So that the words in the title bar read well.
        const SHADE: f32 = 128.;
        let shade = div().absolute().top_0().left_0().right_0().h(px(SHADE)).bg(linear_gradient(
            180.,
            linear_color_stop(self.shade, TITLE_BAR / SHADE * 0.6),
            linear_color_stop(self.shade.opacity(0.), 1.),
        ));
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            // The scene takes a moment.
            .bg(night)
            .child(div().absolute().inset_0().overflow_hidden().children(scenes))
            .children(before)
            .children(photo)
            .child(shade)
            .into_any_element()
    }
}
