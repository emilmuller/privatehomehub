mod climate;
mod frost;
mod horizon;
mod plants;
mod scene;
mod sky;
mod vista;
mod weather;

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, Context, Global, ObjectFit, Pixels, RenderImage, Size, Subscription, Task,
    Window, WindowId, black, div, ease_in_out, img, linear_color_stop, linear_gradient, px,
};

pub use horizon::horizon;
pub use scene::Frame;
pub use sky::{Place, Sky};
pub use vista::Vista;
pub use weather::Weather;

use crate::{
    ActiveStyle,
    style::{self, ActiveStyleGlobal, Outside},
};
use frost::{Frost, Lie, frost};

/// The picture that a window is about: a photo of the family, or as long as there is none, the land around the home
/// under the sky that is outside right now.
pub struct Backdrop {
    window: WindowId,
    photo: Option<Arc<RenderImage>>,
    /// The view from the window, for when there is no photo.
    view: Option<Arc<RenderImage>>,
    /// What was shown before, until the new one is there.
    before: Option<Arc<RenderImage>>,
    /// Counts the pictures, so that each one fades in once.
    turn: usize,
    /// How much of the window is below the picture.
    foot: Pixels,
    brightness: f32,
    size: Size<Pixels>,
    dark: bool,
    painting: Task<()>,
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

/// How often the sky is painted again.
const REPAINT: Duration = Duration::from_secs(5 * 60);
/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(90);
/// More than this nobody sees, because everything in the view is soft.
const SHARPEST: f32 = 2560.;
const ARRIVE: Duration = Duration::from_millis(450);

impl Backdrop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = [
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.size != window.viewport_size() {
                    this.paint(STILL_RESIZING, window, cx);
                }
            }),
            cx.observe_global_in::<Outside>(window, |this, window, cx| {
                if this.photo.is_none() {
                    this.paint(Duration::ZERO, window, cx);
                }
            }),
            cx.observe_global_in::<ActiveStyleGlobal>(window, |this, window, cx| {
                if this.photo.is_none() && this.dark != cx.style().dark {
                    this.paint(Duration::ZERO, window, cx);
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
        let mut this = Self {
            window: id,
            photo: None,
            view: None,
            before: None,
            turn: 0,
            foot: px(0.),
            brightness: 0.5,
            size: Size::default(),
            dark: cx.style().dark,
            painting: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.paint(Duration::ZERO, window, cx);
        this
    }

    /// Shows a photo. Without one, it is the view.
    pub fn show(&mut self, photo: Option<Arc<RenderImage>>, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = match (&self.photo, &photo) {
            (Some(now), Some(new)) => Arc::ptr_eq(now, new),
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            self.before = self.photo.take().or_else(|| self.view.clone());
            self.photo = photo;
            self.turn += 1;
            self.paint(Duration::ZERO, window, cx);
            cx.notify();
        }
    }

    /// Leaves this much at the bottom to a sheet of glass, so that the picture stays whole.
    pub fn end_above(&mut self, foot: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        if (self.foot - foot).abs() > px(0.5) {
            self.foot = foot;
            self.paint(Duration::ZERO, window, cx);
            cx.notify();
        }
    }

    /// How dark it has to be under words to read them, from 0 to 1.
    fn veil(&self) -> f32 {
        (0.16 + 0.5 * self.brightness).min(0.62)
    }

    /// Prepares the glass, and the view when there is no photo. That one follows the light outside.
    fn paint(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let renderer = cx.svg_renderer();
        self.painting = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            loop {
                let asked = this.update_in(cx, |this, window, cx| {
                    // The sun may have gone down in the meantime.
                    style::apply(window.appearance(), cx);
                    this.dark = cx.style().dark;
                    this.size = window.viewport_size();
                    (this.photo.clone(), this.size, this.foot, window.scale_factor(), Outside::get(cx), this.dark)
                });
                let Ok((photo, size, foot, scale, outside, dark)) = asked else { break };
                let is_view = photo.is_none();
                let renderer = renderer.clone();
                let painted: Task<gpui_kit::Result<_>> = cx.background_executor().spawn(async move {
                    let (width, height) = (size.width.as_f32().max(1.), size.height.as_f32().max(1.));
                    let end = (height - foot.as_f32()).max(1.);
                    let picture = match photo {
                        Some(photo) => photo,
                        None => {
                            let sky = Sky::now(outside).for_app(dark);
                            let svg = scene::scene(&sky, &Frame { width: f64::from(width), height: f64::from(end) });
                            let detail = scale.min(SHARPEST / width.max(end)) / gpui_kit::SMOOTH_SVG_SCALE_FACTOR;
                            renderer.render_single_frame(svg.as_bytes(), detail)?
                        }
                    };
                    let frost = frost(&picture, Lie { width, height, end });
                    let melted = horizon::melt(&picture);
                    Ok((picture, frost, melted))
                });
                let shown = match painted.await {
                    Ok((picture, Frost { picture: glazed, brightness }, melted)) => this.update(cx, |this, cx| {
                        horizon::set(melted, cx);
                        this.brightness = brightness;
                        if is_view && let Some(old) = this.view.replace(picture) {
                            cx.drop_image(old, None);
                        }
                        let glazed = Glazed { picture: glazed, size };
                        if let Some(old) = cx.default_global::<Frosted>().0.insert(this.window, glazed) {
                            cx.drop_image(old.picture, None);
                        }
                        cx.notify();
                    }),
                    Err(error) => {
                        tracing::error!(%error, "the view could not be drawn");
                        Ok(())
                    }
                };
                if shown.is_err() || !is_view {
                    break;
                }
                cx.background_executor().timer(REPAINT).await;
            }
        });
    }
}

impl Render for Backdrop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sky = Sky::now(Outside::get(cx)).for_app(cx.style().dark);
        let [top, _, low] = scene::air(&sky);
        let fill = |picture: Arc<RenderImage>| -> AnyElement {
            div().absolute().inset_0().child(img(picture).size_full().object_fit(ObjectFit::Cover)).into_any_element()
        };
        let now = self.photo.clone().or_else(|| self.view.clone()).map(|picture| {
            div().absolute().inset_0().child(fill(picture)).with_animation(
                ("picture", self.turn),
                Animation::new(ARRIVE).with_easing(ease_in_out),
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
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom(self.foot)
            .overflow_hidden()
            .bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(low, 0.8)))
            .children(self.before.clone().map(fill))
            .children(now)
            // Words lie on the left of the picture and in the title bar. These make sure that they read well.
            .when(self.foot > px(0.), |this| this.child(shade(90., veil, 0.62)))
            .child(shade(180., veil * 0.8, 0.45))
    }
}
