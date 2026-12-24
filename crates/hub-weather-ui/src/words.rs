//! How the weather is said and which pictures and colours go with it.

use gpui_kit::{Hsla, rgb};
use hub_client::protocol::weather::{CloudLayers, Conditions, Forecast, Sky, WeatherHour};
use hub_sky::Weather;
use hub_ui::{Icon, Style, region};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};

pub fn icon(sky: Conditions, night: bool) -> Icon {
    Icon::Named(match sky.kind {
        Sky::Rain | Sky::Sleet | Sky::Snow if sky.thunder => "storm",
        Sky::Clear if night => "moon",
        Sky::Clear => "sun",
        Sky::Fair | Sky::PartlyCloudy if night => "weather-night",
        Sky::Fair | Sky::PartlyCloudy => "weather",
        Sky::Cloudy => "cloud",
        Sky::Fog => "fog",
        Sky::Rain if sky.showers && !night => "showers",
        Sky::Rain => "rain",
        Sky::Sleet => "sleet",
        Sky::Snow => "snowfall",
    })
}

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
    }
}

/// Above freezing or below, as in every forecast that people in the north grew up with.
pub fn warmth(celsius: f64, style: &Style) -> Hsla {
    rgb(match (celsius >= 0., style.dark) {
        (true, false) => 0xd9532c,
        (true, true) => 0xe8623f,
        (false, false) => 0x2f7fe0,
        (false, true) => 0x4c9cf5,
    })
    .into()
}

/// What falls from the sky.
pub fn water(style: &Style) -> Hsla {
    rgb(if style.dark { 0x4c9cf5 } else { 0x2f7fe0 }).into()
}

pub fn clock(moment: Timestamp, zone: &TimeZone) -> String {
    region().time(zone.to_datetime(moment).time())
}

pub fn millimetres(amount: f64) -> String {
    let tenths = (amount * 10.).round() / 10.;
    if tenths >= 10. { format!("{tenths:.0} mm") } else { format!("{tenths} mm") }
}

/// The one thing about the next day that is worth knowing: when it begins to rain, or when it stops.
pub fn coming(forecast: &Forecast, now: Timestamp, zone: &TimeZone) -> Option<String> {
    let end = now + SignedDuration::from_hours(24);
    let ahead: Vec<&WeatherHour> = forecast.hours.iter().filter(|hour| hour.until() > now && hour.from < end).collect();
    let first = ahead.first()?;
    let is_wet = |hour: &WeatherHour| hour.sky.is_wet() && hour.precipitation >= 0.1;
    let today = zone.to_datetime(now).date();
    let at = |moment: Timestamp| {
        let day = if zone.to_datetime(moment).date() == today { "" } else { " tomorrow" };
        format!("{}{day}", clock(moment, zone))
    };
    if is_wet(first) {
        return Some(match ahead.iter().find(|hour| !is_wet(hour)) {
            Some(dry) => format!("Stops around {}.", at(dry.from)),
            None => "Continues for the next 24 hours.".into(),
        });
    }
    Some(match ahead.iter().find(|hour| is_wet(hour)) {
        Some(wet) => format!("Dry until {}, then {}.", at(wet.from), wet.sky.words().to_lowercase()),
        None => "Dry for the next 24 hours.".into(),
    })
}

/// Such as `5 h 54 min`.
pub fn long(seconds: i64) -> String {
    let minutes = (seconds + 30) / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::weather::Strength;

    use super::*;

    fn forecast(wet: &[bool]) -> Forecast {
        let from: Timestamp = "2026-12-23T18:00:00Z".parse().unwrap();
        let hour = |(ahead, wet): (usize, &bool)| WeatherHour {
            from: from + SignedDuration::from_hours(ahead as i64),
            hours: 1,
            sky: Conditions {
                kind: if *wet { Sky::Snow } else { Sky::Cloudy },
                strength: Strength::Light,
                showers: false,
                thunder: false,
            },
            night: false,
            temperature: 0.,
            precipitation: if *wet { 0.4 } else { 0. },
            chance: None,
            wind: 0.,
            gusts: None,
            wind_from: None,
            clouds: 1.,
            layers: None,
            humidity: None,
            uv: None,
            range: None,
        };
        let hours = wet.iter().enumerate().map(hour).collect();
        Forecast { time_zone: "UTC".into(), made_at: from, hours, days: vec![] }
    }

    #[test]
    fn it_says_when_the_weather_turns() {
        let now: Timestamp = "2026-12-23T18:20:00Z".parse().unwrap();
        let say = |wet: &[bool]| coming(&forecast(wet), now, &TimeZone::UTC).unwrap();
        assert!(say(&[false, false, true]).ends_with(", then light snow."));
        assert!(say(&[true, true, false]).starts_with("Stops around "));
        let mut tomorrow = [false; 24];
        tomorrow[8] = true;
        assert!(say(&tomorrow).contains(" tomorrow, then"));
        assert_eq!(say(&[false; 24]), "Dry for the next 24 hours.");
        assert_eq!(coming(&forecast(&[]), now, &TimeZone::UTC), None);
    }
}
