use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, ObjectFit, Pixels, RenderImage, Size, Task, Window,
    black, canvas, div, ease_in_out, img, linear_color_stop, linear_gradient, px,
};
use hub_client::protocol::Weather;
use hub_ui::{Place, Sky};
use jiff::{Timestamp, ZonedDateTime};

use crate::sky;

/// The sky changes too slowly to see it more often than this.
const REPAINT: i64 = 5 * 60;
/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(90);

/// The sky somewhere on earth as it is right now, whether the app is light or dark. It fills what it is
/// put in, and white words can be read on its left.
pub struct Vista {
    place: Place,
    weather: Option<Weather>,
    size: Size<Pixels>,
    picture: Option<Arc<RenderImage>>,
    before: Option<Arc<RenderImage>>,
    /// Counts the pictures, so that each one fades in once.
    turn: usize,
    /// What the picture shows, or the one that is being painted.
    asked: Option<Asked>,
    painting: Task<()>,
}

#[derive(Clone, PartialEq)]
struct Asked {
    place: Place,
    weather: Option<Weather>,
    size: Size<Pixels>,
    scale: f32,
    moment: i64,
}

impl Vista {
    pub fn new(place: Place, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for picture in this.before.take().into_iter().chain(this.picture.take()) {
                cx.drop_image(picture, None);
            }
        })
        .detach();
        Self {
            place,
            weather: None,
            size: Size::default(),
            picture: None,
            before: None,
            turn: 0,
            asked: None,
            painting: Task::ready(()),
        }
    }

    pub fn look(&mut self, place: Place, weather: Option<Weather>, cx: &mut Context<Self>) {
        if (self.place, self.weather) != (place, weather) {
            (self.place, self.weather) = (place, weather);
            cx.notify();
        }
    }

    fn sky(&self) -> Sky {
        Sky::at(&ZonedDateTime::now(), Some(self.place))
    }

    /// Paints it unless that was done already.
    fn paint(&mut self, window: &Window, cx: &mut Context<Self>) {
        let moment = ZonedDateTime::now().timestamp().as_second() / REPAINT;
        let scale = window.scale_factor();
        let asked = Asked { place: self.place, weather: self.weather, size: self.size, scale, moment };
        if self.size.width < px(1.) || self.size.height < px(1.) || self.asked.as_ref() == Some(&asked) {
            return;
        }
        let is_resize = self.asked.as_ref().is_some_and(|before| before.size != asked.size);
        let wait = if is_resize { STILL_RESIZING } else { Duration::ZERO };
        let (sky, weather, renderer) = (self.sky(), self.weather.unwrap_or_default(), cx.svg_renderer());
        let size = (self.size.width.as_f32().into(), self.size.height.as_f32().into());
        // From six in the morning to six in the evening by the sun.
        let turn = Timestamp::now().as_second() as f64 / 86_400. + self.place.longitude / 360.;
        let day = turn.rem_euclid(1.) * 2. - 0.5;
        self.asked = Some(asked);
        self.painting = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let painted = cx.background_executor().spawn(async move {
                let detail = scale / gpui_kit::SMOOTH_SVG_SCALE_FACTOR;
                renderer.render_single_frame(sky::paint(&sky, day, weather, size.0, size.1).as_bytes(), detail)
            });
            match painted.await {
                Ok(picture) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(old) = std::mem::replace(&mut this.before, this.picture.replace(picture)) {
                            cx.drop_image(old, None);
                        }
                        this.turn += 1;
                        cx.notify();
                    });
                }
                Err(error) => tracing::error!(%error, "the view could not be drawn"),
            }
        });
    }
}

impl Render for Vista {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.paint(window, cx);
        let [top, _, low] = sky::air(&self.sky(), self.weather.unwrap_or_default());
        let fill = |picture: Arc<RenderImage>| -> AnyElement {
            div().absolute().inset_0().child(img(picture).size_full().object_fit(ObjectFit::Cover)).into_any_element()
        };
        let now = self.picture.clone().map(|picture| {
            div().absolute().inset_0().child(fill(picture)).with_animation(
                ("vista", self.turn),
                Animation::new(Duration::from_millis(320)).with_easing(ease_in_out),
                |this, t| this.opacity(t),
            )
        });
        let shade = |angle, from: f32, reach| {
            div().absolute().inset_0().bg(linear_gradient(
                angle,
                linear_color_stop(black().opacity(from), 0.),
                linear_color_stop(black().opacity(0.), reach),
            ))
        };
        // Only the layout knows how large it is.
        let this = cx.entity().downgrade();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, _, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if this.size != bounds.size {
                        this.size = bounds.size;
                        cx.notify();
                    }
                });
            },
            |_, (), _, _| (),
        );
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(low, 0.8)))
            .children(self.before.clone().map(fill))
            .children(now)
            .child(shade(90., 0.42, 0.8))
            .child(shade(0., 0.36, 0.6))
            .child(measure.absolute().inset_0().size_full())
    }
}
