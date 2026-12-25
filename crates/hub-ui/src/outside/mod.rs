mod frost;
mod sky;
mod weather;

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, Context, Entity, Global, Hsla, ObjectFit, Pixels, RenderImage, Size, Subscription,
    Task, Window, WindowId, black, div, ease_in_out, img, linear_color_stop, linear_gradient, px,
};
use hub_scenes::Stage;
use uuid::Uuid;

pub use sky::{Place, Sky};
pub use weather::Weather;

use crate::{
    ActiveStyle,
    live::{Began, Live, NewStill},
    scene::{Down, show},
    style::{Outside, Worn, has_scene, worn},
    watch::mark,
};
use frost::{Cover, Frost, Lie, TITLE_BAR, frost};
pub(crate) use frost::{Foot, MELTS};

/// A photo for a [`Backdrop`].
#[derive(Clone)]
pub struct Scene {
    /// Which photo it is. The same one can come again when a sharper picture of it is there.
    pub photo: Uuid,
    pub picture: Arc<RenderImage>,
    /// How far down in it the people are, from 0 to 1. They stay in view, whatever shape the window has.
    pub people: Option<f32>,
}

/// The picture that a window is about: a photo of the family, or as long as there is none, the scene of the theme. It can
/// also be [clear](Self::clear), and then the window looks like all others.
pub struct Backdrop {
    window: WindowId,
    photo: Option<Scene>,
    /// The scene of the theme, while it is to be seen.
    scene: Option<Shown>,
    /// The one of the theme before, until the new one covers it.
    last_scene: Option<Shown>,
    /// Whether nothing is behind the page.
    is_clear: bool,
    /// Whether it is about the scene and not about a photo. The theme may have none, until somebody chooses another.
    wants_scene: bool,
    /// Whether something else than the scene is about to come, see [`Self::wait_for_photo`].
    waits_long: bool,
    /// Whether somebody is in, so that the scene is close.
    is_home: bool,
    /// The photo that was shown before.
    before: Option<Scene>,
    /// Counts the pictures, so that each one fades in once.
    turn: usize,
    /// Whether the photo has been drawn once. That can take a moment, so only then it begins to fade in.
    is_drawn: bool,
    /// When the photo is there in full, once it has been drawn.
    there: Instant,
    /// Counts the photos, however sharp they are, because what a photo melts into looks the same.
    count: usize,
    /// How long the photo waits before it fades in.
    wait: Duration,
    /// How far down the picture begins to melt, if it does not fill the window.
    melts: Option<Pixels>,
    /// Lies over the top of the picture, so that the words in the title bar read well.
    shade: Hsla,
    size: Size<Pixels>,
    painting: Task<()>,
    turning: Task<()>,
    _subscriptions: [Subscription; 3],
}

/// A scene in a backdrop.
struct Shown {
    scene: &'static hub_themes::Scene,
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

/// The picture out of focus, for whatever is made of glass.
pub(crate) struct Glazed {
    pub picture: Arc<RenderImage>,
    /// How large the picture is in the window.
    pub size: Size<Pixels>,
    /// What the picture melts into, and what the one before it did.
    pub foot: Option<Foot>,
    pub before: Option<Foot>,
    /// Counts the pictures, so that each one fades in once.
    pub turn: usize,
}

impl Glazed {
    fn gone(self, cx: &mut App) {
        let feet = self.foot.into_iter().chain(self.before).map(|foot| foot.picture);
        for picture in feet.chain([self.picture]) {
            cx.drop_image(picture, None);
        }
    }
}

/// By window. Windows without a picture have plain glass.
#[derive(Default)]
pub(crate) struct Frosted(pub HashMap<WindowId, Glazed>);

impl Global for Frosted {}

/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(90);
const ARRIVE: Duration = Duration::from_millis(450);
/// How long a scene takes to come out of the dark, or out of the one before.
const UNVEIL: Duration = Duration::from_millis(650);
/// Until then a photo is there, or somebody who stays signed in is inside, and nobody needs the scene.
const PATIENCE: Duration = Duration::from_millis(900);
/// So long somebody can wait for a photo that is sure to come. After that, a scene is better than nothing.
const LONG_PATIENCE: Duration = Duration::from_secs(5);

impl Backdrop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = [
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.size != window.viewport_size() {
                    this.refocus(STILL_RESIZING, window, cx);
                }
            }),
            // The home may be somewhere else than the app thought.
            cx.observe_global_in::<Outside>(window, |this, _, cx| {
                if let Some(shown) = &this.scene {
                    shown.live.read(cx).wake();
                }
            }),
            cx.observe_global_in::<Worn>(window, |this, window, cx| {
                if this.scene.is_some() || this.wants_scene {
                    this.show_scene(window, cx);
                }
            }),
        ];
        let id = window.window_handle().window_id();
        cx.on_release(move |_, cx| {
            if let Some(old) = cx.default_global::<Frosted>().0.remove(&id) {
                old.gone(cx);
            }
        })
        .detach();
        let turning = Self::scene_after(PATIENCE, window, cx);
        Self {
            window: id,
            photo: None,
            scene: None,
            last_scene: None,
            is_clear: false,
            wants_scene: false,
            waits_long: false,
            is_home: false,
            before: None,
            turn: 0,
            is_drawn: false,
            there: Instant::now(),
            count: 0,
            wait: Duration::ZERO,
            melts: None,
            shade: black().opacity(0.14),
            size: Size::default(),
            painting: Task::ready(()),
            turning,
            _subscriptions: subscriptions,
        }
    }

    /// Shows a photo. Without one, it is the scene of the theme.
    pub fn show(&mut self, photo: Option<Scene>, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = match (&self.photo, &photo) {
            (Some(now), Some(new)) => Arc::ptr_eq(&now.picture, &new.picture),
            (None, None) => self.wants_scene,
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
            self.wants_scene = false;
            self.is_drawn = false;
            // Whatever is there stays until the photo comes.
            self.turning = Task::ready(());
            if let Some(shown) = &self.scene {
                shown.come_down(cx);
            }
        } else {
            if let Some(old) = cx.default_global::<Frosted>().0.remove(&self.window) {
                old.gone(cx);
            }
            self.show_scene(window, cx);
        }
        if !is_sharper {
            self.count += 1;
            self.refocus(Duration::ZERO, window, cx);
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
        self.wants_scene = false;
        self.before = self.photo.take();
        self.turn += 1;
        if let Some(old) = cx.default_global::<Frosted>().0.remove(&self.window) {
            old.gone(cx);
        }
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

    /// Shows the scene of the theme at once, until there is a photo.
    pub fn show_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_clear = false;
        self.turning = Task::ready(());
        self.wants_scene = true;
        let scene = &worn(cx).scene;
        let is_right = |shown: &Shown| shown.scene == scene && shown.down.is_down() == self.is_home;
        if self.scene.as_ref().is_some_and(is_right) {
            // Nobody is left to take it away once the new one has covered it.
            self.last_scene = None;
            return;
        }
        // The one that is there stays below the new one until that has covered it.
        let before = self.scene.take().filter(|shown| shown.is_there);
        let turn = before.as_ref().or(self.last_scene.as_ref()).map_or(0, |shown| shown.turn + 1);
        self.last_scene = before.or(self.last_scene.take());
        if *scene == hub_themes::Scene::None {
            self.last_scene = None;
            return cx.notify();
        }
        let down = if self.is_home { Down::already() } else { Down::default() };
        let live = show(scene.clone(), down.clone(), window, cx, Live::with_stills);
        let begins = cx.subscribe_in(&live, window, move |this, _, _: &Began, _, cx| {
            let Some(shown) = this.scene.as_mut().filter(|shown| shown.turn == turn) else { return };
            shown.is_there = true;
            this.turning = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(UNVEIL).await;
                this.update(cx, |this, _| this.last_scene = None).ok();
            });
            cx.notify();
        });
        let changes = cx.subscribe_in(&live, window, move |this, _, _: &NewStill, window, cx| {
            if this.scene.as_ref().is_some_and(|shown| shown.turn == turn) {
                this.refocus(Duration::ZERO, window, cx);
            }
        });
        self.scene = Some(Shown { scene, live, down, turn, is_there: false, _subscriptions: [begins, changes] });
        cx.notify();
    }

    /// Somebody comes in, so the scene comes closer.
    pub fn come_down(&mut self, cx: &mut App) {
        self.is_home = true;
        if let Some(shown) = &self.scene {
            shown.come_down(cx);
        }
    }

    /// Somebody leaves. Their photos are nobody else's business, and the scene is far away again.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_home = false;
        self.show(None, window, cx);
        self.show_scene(window, cx);
        self.melt_from(None, window, cx);
    }

    /// From this far down, the picture melts into dark glass, see [`melt`](crate::melt). Otherwise it fills the window.
    pub fn melt_from(&mut self, melts: Option<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = match (self.melts, melts) {
            (Some(now), Some(new)) => (now - new).abs() <= px(0.5),
            (now, new) => now == new,
        };
        if !is_same {
            // Words that come or go by a line change nothing about a picture that somebody looks at.
            let wait = if self.melts.is_some() && melts.is_some() { STILL_RESIZING } else { Duration::ZERO };
            self.melts = melts;
            self.refocus(wait, window, cx);
            cx.notify();
        }
    }

    /// Where the picture ends, which nobody sees, because it has melted before.
    fn end(&self) -> Option<Pixels> {
        self.melts.map(|melts| melts + px(MELTS + 24.))
    }

    /// How a picture lies in the window.
    fn lie(&self, people: Option<f32>) -> Lie {
        let (width, height) = (self.size.width.as_f32().max(1.), self.size.height.as_f32().max(1.));
        let end = self.end().map_or(height, |end| end.as_f32().max(1.));
        Lie { width, height, end, melts: self.melts.map(Pixels::as_f32), people }
    }

    /// Prepares the glass for what there is to see.
    fn refocus(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self.painting = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let asked = this.update_in(cx, |this, window, cx| {
                this.size = window.viewport_size();
                let scene = this.photo.as_ref().map(|scene| (scene.picture.clone(), scene.people));
                let still = || Some((this.scene.as_ref()?.live.read(cx).still()?, None));
                let (picture, people) = scene.or_else(still)?;
                Some((picture, this.lie(people), this.size, this.count))
            });
            let Ok(Some((picture, lie, size, turn))) = asked else { return };
            let painted = cx.background_executor().spawn(async move { frost(&picture, lie) });
            let Frost { picture: glazed, foot, shade } = painted.await;
            this.update(cx, |this, cx| {
                mark("the glass is ready");
                this.shade = shade;
                let mut old = cx.default_global::<Frosted>().0.remove(&this.window);
                // Another picture melts softly into the place of the one before. The same one at another size is there.
                let before =
                    old.as_mut().and_then(|old| if old.turn == turn { old.before.take() } else { old.foot.take() });
                let glazed = Glazed { picture: glazed, size, foot, before, turn };
                cx.default_global::<Frosted>().0.insert(this.window, glazed);
                if let Some(old) = old {
                    old.gone(cx);
                }
                cx.notify();
            })
            .ok();
        });
    }
}

impl Render for Backdrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.size = window.viewport_size();
        let end = self.end();
        let above = move || match end {
            Some(end) => div().absolute().top_0().left_0().right_0().h(end).overflow_hidden(),
            None => div().absolute().inset_0().overflow_hidden(),
        };
        let night = cx.style().by_night(cx).colors.window;
        let fill = |Scene { picture, people, .. }: Scene| {
            let size = picture.size(0);
            let (wide, high) = ((size.width.0 as f32).max(1.), (size.height.0 as f32).max(1.));
            let Cover { zoom, left, top } = self.lie(people).cover((wide, high));
            let picture = img(picture).object_fit(ObjectFit::Fill);
            let picture = picture.absolute().left(px(-left)).top(px(-top)).w(px(wide * zoom)).h(px(high * zoom));
            // What is below it is dark, whether the app is light or not.
            div().absolute().inset_0().bg(night).child(above().child(picture))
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
        if !has_photo && !has_scene(cx) {
            return div().into_any_element();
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
            // A scene takes a moment. A photo without one behind it fades in over the page.
            .when(has_scene(cx), |this| this.bg(night))
            .child(above().children(scenes))
            .children(before)
            .children(photo)
            .child(shade)
            .into_any_element()
    }
}
