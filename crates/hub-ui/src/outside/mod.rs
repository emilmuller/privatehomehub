mod cover;
mod earth;
mod sky;
mod weather;

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, Context, Entity, Hsla, ObjectFit, Pixels, RenderImage, Size, Subscription, Task,
    Window, black, div, ease_in_out, img, linear_color_stop, linear_gradient, px,
};
use hub_earth::Earth;
use uuid::Uuid;
use web_time::Instant;

pub use earth::expect_earth;
pub use sky::{Place, Sky};
pub use weather::Weather;

use crate::{
    ActiveStyle,
    live::{Began, Live, NewStill},
    style::Outside,
    watch::mark,
};
use cover::{Cover, Lie, TITLE_BAR, shade};
use earth::Down;

/// A photo for a [`Backdrop`].
#[derive(Clone)]
pub struct Scene {
    /// Which photo it is. The same one can come again when a sharper picture of it is there.
    pub photo: Uuid,
    pub picture: Arc<RenderImage>,
    /// How far down in it the people are, from 0 to 1. They stay in view, whatever shape the window has.
    pub people: Option<f32>,
}

/// The picture that a window is about: a photo of the family, or as long as there is none, the earth. It can also be
/// [clear](Self::clear), and then the window looks like all others.
pub struct Backdrop {
    photo: Option<Scene>,
    /// The earth, while it is to be seen.
    earth: Option<Shown>,
    /// The one that was close before somebody left, until the one far away covers it.
    last_earth: Option<Shown>,
    /// Whether nothing is behind the page.
    is_clear: bool,
    /// Whether something else than the earth is about to come, see [`Self::wait_for_photo`].
    waits_long: bool,
    /// Whether somebody is in, so that the earth is close.
    is_home: bool,
    /// The photo that was shown before.
    before: Option<Scene>,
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
    _subscriptions: [Subscription; 2],
}

/// The earth in a backdrop.
struct Shown {
    live: Entity<Live<Earth>>,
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
/// How long the earth takes to come out of the dark, or out of the one before.
const UNVEIL: Duration = Duration::from_millis(650);
/// Until then a photo is there, or somebody who stays signed in is inside, and nobody needs the earth.
const PATIENCE: Duration = Duration::from_millis(900);
/// So long somebody can wait for a photo that is sure to come. After that, the earth is better than nothing.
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
                if let Some(shown) = &this.earth {
                    shown.live.read(cx).wake();
                }
            }),
        ];
        let turning = Self::earth_after(PATIENCE, window, cx);
        Self {
            photo: None,
            earth: None,
            last_earth: None,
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

    /// Shows a photo. Without one, it is the earth.
    pub fn show(&mut self, photo: Option<Scene>, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = match (&self.photo, &photo) {
            (Some(now), Some(new)) => Arc::ptr_eq(&now.picture, &new.picture),
            (None, None) => self.earth.is_some(),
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
            if let Some(shown) = &self.earth {
                shown.come_down(cx);
            }
        } else {
            self.show_earth(window, cx);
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
        self.wait = self.earth.as_ref().map_or(Duration::ZERO, |shown| shown.until_close(cx));
        let whole = self.wait + ARRIVE;
        self.there = Instant::now() + whole;
        // Once the photo hides the earth, nobody has to draw it any more.
        self.turning = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(whole).await;
            this.update(cx, |this, cx| {
                (this.earth, this.last_earth) = (None, None);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// A photo is about to come, or nothing at all, so nobody needs the earth until then.
    pub fn wait_for_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One that nobody has seen yet does not have to come either.
        if self.earth.as_ref().is_some_and(|shown| shown.is_there) || std::mem::replace(&mut self.waits_long, true) {
            return;
        }
        self.earth = None;
        self.turning = Self::earth_after(LONG_PATIENCE, window, cx);
    }

    /// Shows the earth if there is nothing else by then.
    fn earth_after(patience: Duration, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(patience).await;
            this.update_in(cx, |this, window, cx| {
                if this.photo.is_none() && !this.is_clear {
                    this.show_earth(window, cx);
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
                (this.before, this.earth, this.last_earth) = (None, None, None);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Shows the earth at once, until there is a photo.
    pub fn show_earth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_clear = false;
        self.turning = Task::ready(());
        let is_right = |shown: &Shown| shown.down.is_down() == self.is_home;
        if self.earth.as_ref().is_some_and(is_right) {
            // Nobody is left to take it away once the new one has covered it.
            self.last_earth = None;
            return;
        }
        // The one that is there stays below the new one until that has covered it.
        let before = self.earth.take().filter(|shown| shown.is_there);
        let turn = before.as_ref().or(self.last_earth.as_ref()).map_or(0, |shown| shown.turn + 1);
        self.last_earth = before.or(self.last_earth.take());
        let down = if self.is_home { Down::already() } else { Down::default() };
        let live = earth::show(down.clone(), window, cx);
        let begins = cx.subscribe_in(&live, window, move |this, _, _: &Began, _, cx| {
            let Some(shown) = this.earth.as_mut().filter(|shown| shown.turn == turn) else { return };
            shown.is_there = true;
            this.turning = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(UNVEIL).await;
                this.update(cx, |this, _| this.last_earth = None).ok();
            });
            cx.notify();
        });
        let changes = cx.subscribe_in(&live, window, move |this, _, _: &NewStill, window, cx| {
            if this.earth.as_ref().is_some_and(|shown| shown.turn == turn) {
                this.shade_title(Duration::ZERO, window, cx);
            }
        });
        self.earth = Some(Shown { live, down, turn, is_there: false, _subscriptions: [begins, changes] });
        cx.notify();
    }

    /// Somebody comes in, so the earth comes closer.
    pub fn come_down(&mut self, cx: &mut App) {
        self.is_home = true;
        if let Some(shown) = &self.earth {
            shown.come_down(cx);
        }
    }

    /// Somebody leaves. Their photos are nobody else's business, and the earth is far away again.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_home = false;
        self.show(None, window, cx);
        self.show_earth(window, cx);
    }

    /// How a photo lies in the window.
    fn lie(&self, people: Option<f32>) -> Lie {
        Lie { width: self.size.width.as_f32().max(1.), height: self.size.height.as_f32().max(1.), people }
    }

    /// Finds out what the title bar needs on what there is to see.
    fn shade_title(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self.shading = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let asked = this.update_in(cx, |this, window, cx| {
                this.size = window.viewport_size();
                let scene = this.photo.as_ref().map(|scene| (scene.picture.clone(), scene.people));
                let still = || Some((this.earth.as_ref()?.live.read(cx).still()?, None));
                let (picture, people) = scene.or_else(still)?;
                Some((picture, this.lie(people)))
            });
            let Ok(Some((picture, lie))) = asked else { return };
            let shade = cx.background_executor().spawn(async move { shade(&picture, lie) }).await;
            this.update(cx, |this, cx| {
                this.shade = shade;
                cx.notify();
            })
            .ok();
        });
    }
}

impl Render for Backdrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.size = window.viewport_size();
        let night = cx.style().by_night(cx).colors.window;
        let fill = |Scene { picture, people, .. }: Scene| {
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
        let earths = self.last_earth.iter().chain(&self.earth).map(|Shown { live, turn, is_there, .. }| {
            let layer = div().absolute().inset_0().child(live.clone());
            match is_there {
                true => {
                    let comes = Animation::new(UNVEIL).with_easing(ease_in_out);
                    layer.with_animation(("earth", *turn), comes, |this, t| this.opacity(t)).into_any_element()
                }
                // It has to be there to be drawn at all.
                false => layer.opacity(0.).into_any_element(),
            }
        });
        if self.is_clear {
            let goes = move |this: gpui_kit::Div, t: f32| this.opacity(1. - t);
            let last = div().absolute().inset_0().overflow_hidden().children(earths).children(before);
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
            // The earth takes a moment.
            .bg(night)
            .child(div().absolute().inset_0().overflow_hidden().children(earths))
            .children(before)
            .children(photo)
            .child(shade)
            .into_any_element()
    }
}
