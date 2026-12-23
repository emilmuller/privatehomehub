mod frost;
mod orbit;
mod sky;
mod weather;

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, Context, Global, MouseMoveEvent, ObjectFit, Pixels, RenderImage, Size, Subscription, Task,
    Window, WindowId, black, canvas, div, ease_in_out, img, linear_color_stop, linear_gradient, px,
};

pub use orbit::expect_earth;
pub use sky::{Place, Sky};
pub use weather::Weather;

use crate::style::Outside;
use frost::{Frost, Lie, frost};
use orbit::Orbit;

/// The picture that a window is about: a photo of the family, or as long as there is none, the earth as it looks from
/// space right now, with the home in the middle.
pub struct Backdrop {
    window: WindowId,
    photo: Option<Arc<RenderImage>>,
    /// The earth, while it is to be seen.
    orbit: Option<Orbit>,
    /// Whether somebody is in, so that the earth is close.
    is_home: bool,
    /// The photo that was shown before.
    before: Option<Arc<RenderImage>>,
    /// Counts the pictures, so that each one fades in once.
    turn: usize,
    /// How long the photo waits before it fades in.
    wait: Duration,
    /// How much of the window is below the picture.
    foot: Pixels,
    brightness: f32,
    size: Size<Pixels>,
    painting: Task<()>,
    turning: Task<()>,
    _subscriptions: [Subscription; 3],
}

/// The picture out of focus, for whatever is made of glass.
pub(crate) struct Glazed {
    pub picture: Arc<RenderImage>,
    /// How large the picture is in the window.
    pub size: Size<Pixels>,
}

/// By window. Windows without a picture have plain glass.
#[derive(Default)]
pub(crate) struct Frosted(pub HashMap<WindowId, Glazed>);

impl Global for Frosted {}

/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(90);
const ARRIVE: Duration = Duration::from_millis(450);
/// How long the earth takes to come out of the dark.
const UNVEIL: Duration = Duration::from_millis(650);
/// Until then a photo is there, or somebody who stays signed in is inside, and nobody needs the earth.
const PATIENCE: Duration = Duration::from_millis(900);

impl Backdrop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = [
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.size != window.viewport_size() {
                    if let Some(orbit) = &this.orbit {
                        orbit.wake();
                    }
                    this.refocus(STILL_RESIZING, window, cx);
                }
            }),
            cx.observe_window_activation(window, |this, _, _| {
                if let Some(orbit) = &this.orbit {
                    orbit.wake();
                }
            }),
            cx.observe_global_in::<Outside>(window, |this, _, _| {
                if let Some(orbit) = &this.orbit {
                    orbit.wake();
                }
            }),
        ];
        let id = window.window_handle().window_id();
        cx.on_release(move |_, cx| {
            if let Some(old) = cx.default_global::<Frosted>().0.remove(&id) {
                cx.drop_image(old.picture, None);
            }
        })
        .detach();
        let turning = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            this.update_in(cx, |this, window, cx| {
                if this.photo.is_none() {
                    this.show_earth(window, cx);
                }
            })
            .ok();
        });
        Self {
            window: id,
            photo: None,
            orbit: None,
            is_home: false,
            before: None,
            turn: 0,
            wait: Duration::ZERO,
            foot: px(0.),
            brightness: 0.,
            size: Size::default(),
            painting: Task::ready(()),
            turning,
            _subscriptions: subscriptions,
        }
    }

    /// Shows a photo. Without one, it is the earth.
    pub fn show(&mut self, photo: Option<Arc<RenderImage>>, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = match (&self.photo, &photo) {
            (Some(now), Some(new)) => Arc::ptr_eq(now, new),
            (None, None) => true,
            _ => false,
        };
        if is_same {
            return;
        }
        self.before = std::mem::replace(&mut self.photo, photo);
        self.turn += 1;
        self.wait = Duration::ZERO;
        if self.photo.is_some() {
            if let Some(orbit) = &mut self.orbit {
                orbit.come_down();
                self.wait = orbit.until_close();
            }
            // Once the photo hides the earth, nobody has to draw it any more.
            let hidden = self.wait + ARRIVE;
            self.turning = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(hidden).await;
                this.update(cx, |this, cx| {
                    this.orbit = None;
                    cx.notify();
                })
                .ok();
            });
        } else {
            if let Some(old) = cx.default_global::<Frosted>().0.remove(&self.window) {
                cx.drop_image(old.picture, None);
            }
            self.show_earth(window, cx);
        }
        self.refocus(Duration::ZERO, window, cx);
        cx.notify();
    }

    /// Shows the earth at once, until there is a photo.
    pub fn show_earth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turning = Task::ready(());
        if self.orbit.as_ref().is_some_and(|orbit| orbit.is_close() == self.is_home) {
            return;
        }
        let mut orbit = Orbit::new(window, cx);
        if self.is_home {
            orbit.come_down();
        }
        self.orbit = Some(orbit);
        cx.notify();
    }

    /// Somebody comes in, so the earth comes closer, down to their home.
    pub fn come_down(&mut self) {
        self.is_home = true;
        if let Some(orbit) = &mut self.orbit {
            orbit.come_down();
        }
    }

    /// Somebody leaves. Their photos are nobody else's business, and the earth is far away again.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_home = false;
        self.show(None, window, cx);
        self.show_earth(window, cx);
        self.end_above(px(0.), window, cx);
    }

    /// Leaves this much at the bottom to a sheet of glass, so that the picture stays whole.
    pub fn end_above(&mut self, foot: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        if (self.foot - foot).abs() > px(0.5) {
            self.foot = foot;
            self.refocus(Duration::ZERO, window, cx);
            cx.notify();
        }
    }

    /// How dark it has to be under words to read them, from 0 to 1.
    fn veil(&self) -> f32 {
        (0.16 + 0.5 * self.brightness).min(0.62)
    }

    /// Prepares the glass for what there is to see.
    fn refocus(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self.painting = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let asked = this.update_in(cx, |this, window, _| {
                this.size = window.viewport_size();
                let still = || this.orbit.as_ref()?.still.clone();
                (this.photo.clone().or_else(still), this.size, this.foot)
            });
            let Ok((Some(picture), size, foot)) = asked else { return };
            let painted = cx.background_executor().spawn(async move {
                let (width, height) = (size.width.as_f32().max(1.), size.height.as_f32().max(1.));
                let end = (height - foot.as_f32()).max(1.);
                frost(&picture, Lie { width, height, end })
            });
            let Frost { picture: glazed, brightness } = painted.await;
            this.update(cx, |this, cx| {
                this.brightness = brightness;
                let glazed = Glazed { picture: glazed, size };
                if let Some(old) = cx.default_global::<Frosted>().0.insert(this.window, glazed) {
                    cx.drop_image(old.picture, None);
                }
                cx.notify();
            })
            .ok();
        });
    }
}

impl Render for Backdrop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fill = |picture: Arc<RenderImage>| {
            div().absolute().inset_0().child(img(picture).size_full().object_fit(ObjectFit::Cover))
        };
        let (whole, wait) = (self.wait + ARRIVE, self.wait.as_secs_f32() / (self.wait + ARRIVE).as_secs_f32());
        let comes = move |t: f32| ease_in_out(((t - wait) / (1. - wait)).max(0.));
        let photo = self.photo.clone().map(|photo| {
            fill(photo).with_animation(("photo", self.turn), Animation::new(whole).with_easing(comes), |this, t| {
                this.opacity(t)
            })
        });
        let has_photo = photo.is_some();
        // A photo stays until the next one covers it, and otherwise it goes together with whoever it belongs to.
        let before = self.before.clone().map(|before| {
            fill(before).with_animation(("before", self.turn), Animation::new(ARRIVE), move |this, t| {
                this.opacity(if has_photo { 1. } else { 1. - t })
            })
        });
        let earth = self.orbit.as_ref().and_then(Orbit::view).map(|earth| {
            div().absolute().inset_0().child(earth).with_animation(
                "earth",
                Animation::new(UNVEIL).with_easing(ease_in_out),
                |this, t| this.opacity(t),
            )
        });
        let veil = self.veil();
        let shade = |angle, from: f32, reach| {
            div().absolute().inset_0().bg(linear_gradient(
                angle,
                linear_color_stop(black().opacity(from), 0.),
                linear_color_stop(black().opacity(0.), reach),
            ))
        };
        let has_words = has_photo || self.foot > px(0.);
        let entity = cx.entity().downgrade();
        let pointer = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                    let at = event.position;
                    entity
                        .update(cx, |this, _| {
                            if let Some(orbit) = &mut this.orbit {
                                orbit.touch(at, window);
                            }
                        })
                        .ok();
                });
            },
        );
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom(self.foot)
            .overflow_hidden()
            .bg(black())
            .when(self.orbit.is_some(), |this| this.child(pointer.absolute().size_0()))
            .children(earth)
            .children(before)
            .children(photo)
            // Words lie on the left of the picture and in the title bar. These make sure that they read well.
            .when(self.foot > px(0.), |this| this.child(shade(90., veil, 0.62)))
            .when(has_words, |this| this.child(shade(180., veil * 0.8, 0.45)))
    }
}
