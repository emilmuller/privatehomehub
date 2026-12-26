//! Which icons and colours go with the weather.

use gpui_kit::Hsla;
use hub_colors::Hue;
use hub_ui::{Style, region};
use hub_views::weather::Clock;
use jiff::tz::TimeZone;

pub use hub_app::weather_icon as icon;

/// Above freezing or below, as in every forecast that people in the north grew up with.
pub fn warmth(celsius: f64, style: &Style) -> Hsla {
    style.colors.hue_text(if celsius >= 0. { Hue::Red } else { Hue::Blue })
}

/// What falls from the sky.
pub fn water(style: &Style) -> Hsla {
    style.colors.hue_text(Hue::Blue)
}

/// The clock at a place, for whoever sits at this computer.
pub fn clock(zone: &TimeZone) -> Clock<'_> {
    Clock { zone, region: region() }
}
