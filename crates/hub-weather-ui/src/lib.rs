//! The screens of the weather.
//!
//! [`page`] holds the places and fetches their forecasts. What is next to it only draws: [`now`], [`hours`], [`days`]
//! and [`sun`]. [`WeatherLine`] is one line about it all, for Home.

mod days;
mod hours;
mod line;
mod now;
mod page;
mod sun;
mod words;

pub use line::WeatherLine;

use hub_app::Section;
use hub_ui::Icon;

/// What the hub says when there is a new forecast, or home is somewhere else, or somebody changed a calendar.
const TOPICS: &[&str] = &["weather", "places", "calendars"];

pub const WEATHER: Section =
    Section::new("weather", "Weather", Icon::Named("weather"), |window, cx| page::WeatherPage::of(window, cx).into())
        .size(1060., 780.);
