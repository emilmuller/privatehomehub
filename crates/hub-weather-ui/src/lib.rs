//! The screens of the weather.
//!
//! [`page`] holds the places and fetches their forecasts. [`stage`] shows one of them: [`living`] is the sky behind
//! everything, [`front`] what the weather is like at the moment that [`time`] says, and [`week`] and [`strip`] are the
//! days and the hours to go to another one. [`lines`] is what all charts draw alike. [`notes`] are the warnings and the rain of the next minutes. [`table`] has all
//! of it in numbers, [`weeks`] what is known about three weeks, and [`widget`](mod@widget) the few that
//! Home and the widget on the desktop show.

mod front;
mod lines;
#[cfg_attr(target_family = "wasm", path = "living_in_browser.rs")]
mod living;
mod look;
mod notes;
mod page;
mod stage;
mod strip;
mod table;
mod time;
mod week;
mod weeks;
mod widget;
mod words;

use std::time::Duration;

use gpui_kit::{Context, Task};
use hub_app::{Section, Seen};
use hub_ui::Icon;
pub use widget::widget;
pub use words::{icon, warmth};

/// What the hub says when there is a new forecast, or home is somewhere else, or somebody changed a calendar.
const TOPICS: &[&str] = &["weather", "places", "place_uses", "calendars"];

pub const WEATHER: Section = Section::new("weather", "Weather", Icon::Named("weather"), |window, cx| {
    let page = page::WeatherPage::of(window, cx);
    page.update(cx, |page, cx| page.take_keys(window, cx));
    page.into()
})
.seen(Seen::Each)
.about("Forecast, sun and moon")
.also("rain, temperature, snow, wind, umbrella, sunset, sunrise, what to wear, celsius, fahrenheit, vær, regn, temperatur")
.size(1180., 800.);

/// Draws a view again every minute, because time goes on.
fn every_minute<V: 'static>(cx: &mut Context<V>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        }
    })
}
