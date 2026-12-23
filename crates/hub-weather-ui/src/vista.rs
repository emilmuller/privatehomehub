use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window, black, div, linear_color_stop, linear_gradient};
use hub_client::protocol::Weather;
use hub_ui::{Painting, Place, Sky};
use jiff::{Timestamp, ZonedDateTime};

use crate::sky;

/// The sky changes too slowly to see it more often than this.
const REPAINT: i64 = 5 * 60;

/// The sky somewhere on earth as it is right now, whether the app is light or dark. It fills what it is
/// put in, and white words can be read on its left.
pub struct Vista {
    place: Place,
    weather: Option<Weather>,
    /// Which sky was painted last, and when.
    painted: Option<(Place, Option<Weather>, i64)>,
    painting: Entity<Painting>,
}

impl Vista {
    pub fn new(place: Place, cx: &mut Context<Self>) -> Self {
        Self { place, weather: None, painted: None, painting: cx.new(Painting::new) }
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
    fn paint(&mut self, cx: &mut Context<Self>) {
        let now = Timestamp::now().as_second();
        let wanted = Some((self.place, self.weather, now / REPAINT));
        if self.painted == wanted {
            return;
        }
        self.painted = wanted;
        let (sky, weather) = (self.sky(), self.weather.unwrap_or_default());
        // From six in the morning to six in the evening by the sun.
        let turn = now as f64 / 86_400. + self.place.longitude / 360.;
        let day = turn.rem_euclid(1.) * 2. - 0.5;
        self.painting.update(cx, |painting, cx| {
            painting.show(move |width, height| sky::paint(&sky, day, weather, width.into(), height.into()), cx);
        });
    }
}

impl Render for Vista {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.paint(cx);
        let [top, _, low] = sky::air(&self.sky(), self.weather.unwrap_or_default());
        let shade = |angle, from: f32, reach| {
            div().absolute().inset_0().bg(linear_gradient(
                angle,
                linear_color_stop(black().opacity(from), 0.),
                linear_color_stop(black().opacity(0.), reach),
            ))
        };
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(low, 0.8)))
            .child(self.painting.clone())
            .child(shade(90., 0.42, 0.8))
            .child(shade(0., 0.36, 0.6))
    }
}
