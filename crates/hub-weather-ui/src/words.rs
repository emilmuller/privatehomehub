//! Which sky and which colours go with the weather.

use gpui_kit::Hsla;
use hub_client::protocol::weather::{CloudLayers, Sky, Soon, WeatherHour};
use hub_colors::Hue;
use hub_sky::Weather;
use hub_ui::{Style, region};
use hub_views::weather::Clock;
use jiff::tz::TimeZone;

pub use hub_app::weather_icon as icon;

/// The same for the sky that is drawn behind it.
pub fn weather(hour: &WeatherHour) -> Weather {
    // Without the layers, most of the clouds are taken for low ones.
    let layers =
        hour.layers.unwrap_or(CloudLayers { low: hour.clouds * 0.9, middle: 0., high: hour.clouds * 0.5, fog: 0. });
    // A symbol with rain is right even where less than a tenth of a millimetre is expected.
    let falls = if hour.sky.is_wet() { (hour.precipitation / f64::from(hour.hours)).max(0.15) } else { 0. };
    let (rain, snow) = match hour.sky.kind {
        Sky::Snow => (0., falls),
        Sky::Sleet => (falls / 2., falls / 2.),
        _ => (falls, 0.),
    };
    // Nothing falls out of a sky without clouds, whatever the numbers say. Showers let the sun through.
    let least = match (hour.sky.is_wet(), hour.sky.showers) {
        (true, true) => 0.62,
        (true, false) => 1.,
        (false, _) => 0.,
    };
    // The words and the symbol leave thin clouds out, and the sky has to look like what they say.
    let most = match hour.sky.kind {
        Sky::Clear => 0.12,
        Sky::Fair => 0.35,
        _ => 1.,
    };
    Weather {
        low: layers.low.max(least).min(most) as f32,
        middle: layers.middle.min(most) as f32,
        high: layers.high.min(most) as f32,
        rain: rain as f32,
        snow: snow as f32,
        fog: if hour.sky.kind == Sky::Fog { 0.9 } else { (layers.fog * 0.6) as f32 },
        thunder: if hour.sky.thunder { 1. } else { 0. },
        wind: hour.wind as f32,
        wind_from: hour.wind_from.unwrap_or(270.) as f32,
        aurora: 0.,
    }
}

/// The same with what the radar sees falling at this very moment, in millimetres per hour.
pub fn with_radar(weather: Weather, hour: &WeatherHour, rate: f64) -> Weather {
    if rate < Soon::WET {
        return Weather { rain: 0., snow: 0., ..weather };
    }
    let snow = match hour.sky.kind {
        Sky::Snow => 1.,
        Sky::Sleet => 0.5,
        _ => 0.,
    };
    let falls = rate.max(0.15);
    // It does not fall out of nothing, even when the forecast knows of no clouds.
    Weather { low: weather.low.max(0.62), rain: (falls * (1. - snow)) as f32, snow: (falls * snow) as f32, ..weather }
}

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
