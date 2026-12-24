//! The screens of the weather.
//!
//! [`page`] holds the places and fetches their forecasts. What is next to it only draws: [`now`], [`hours`], [`days`]
//! and [`sun`].

mod days;
mod hours;
mod now;
mod page;
mod sky;
mod sun;
mod vista;
mod words;

use hub_app::Section;
use hub_ui::Icon;
pub use words::{icon, warmth};

/// What the hub says when there is a new forecast, or home is somewhere else, or somebody changed a calendar.
const TOPICS: &[&str] = &["weather", "places", "calendars"];

pub const WEATHER: Section =
    Section::new("weather", "Weather", Icon::Named("weather"), |window, cx| page::WeatherPage::of(window, cx).into())
        .size(1060., 780.);
