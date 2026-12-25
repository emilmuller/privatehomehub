//! How the weather is said and which pictures and colours go with it.

use gpui_kit::{Hsla, rgb};
use hub_client::protocol::weather::{CloudLayers, Forecast, Sky, Soon, Turn, WeatherHour};
use hub_dates::night_lights;
use hub_sky::Weather;
use hub_ui::{Style, region};
use jiff::{Timestamp, tz::TimeZone};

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

fn what_falls(hour: &WeatherHour) -> &'static str {
    match hour.sky.kind {
        Sky::Snow => "Snow",
        Sky::Sleet => "Sleet",
        _ => "Rain",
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

/// When to go outside for the northern lights in the coming night.
pub fn lights(
    forecast: &Forecast,
    (latitude, longitude): (f64, f64),
    now: Timestamp,
    zone: &TimeZone,
) -> Option<String> {
    let seen = night_lights(forecast, latitude, longitude, now)?;
    let words = forecast.more.lights_at(seen.from)?.words();
    Some(match seen.from <= now {
        true => format!("{words} until {}.", clock(seen.until, zone)),
        false => format!("{words} from {}.", clock(seen.from, zone)),
    })
}

/// The one thing about the next day that is worth knowing: when it begins to rain, or when it stops.
pub fn coming(forecast: &Forecast, now: Timestamp, zone: &TimeZone) -> Option<String> {
    let is_today = |moment: Timestamp| zone.to_datetime(moment).date() == zone.to_datetime(now).date();
    let clock = |moment| clock(moment, zone);
    let at = |moment| if is_today(moment) { clock(moment) } else { format!("{} tomorrow", clock(moment)) };
    // The radar sees it to the minute.
    let soon = |moment: Timestamp| {
        forecast.more.soon.as_ref()?.at(moment)?;
        let minutes = (moment.duration_since(now).as_secs() + 30) / 60;
        Some(if minutes < 2 { "now".into() } else { format!("in {minutes} min") })
    };
    Some(match forecast.turn(now)? {
        Turn::StaysDry => "Dry for the next 24 hours.".into(),
        Turn::Starts { at: starts, hour } => match soon(starts) {
            Some(soon) => format!("{} starts {soon}.", what_falls(hour)),
            None => format!("Dry until {}, then {}.", at(starts), hour.sky.words().to_lowercase()),
        },
        Turn::Stops { at: stops, on_and_off: true, .. } => format!("On and off until {}.", at(stops)),
        Turn::Stops { at: stops, again: None, .. } => match soon(stops) {
            Some(soon) => format!("Stops {soon}."),
            None => format!("Stops around {}.", at(stops)),
        },
        // If both are tomorrow, it is said once.
        Turn::Stops { at: stops, again: Some(again), .. } => format!("Dry from {} to {}.", clock(stops), at(again)),
        Turn::Continues { on_and_off: true } => "On and off for the next 24 hours.".into(),
        Turn::Continues { on_and_off: false } => "Continues for the next 24 hours.".into(),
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
    use hub_client::protocol::weather::{Conditions, Strength};
    use jiff::SignedDuration;

    use super::*;

    fn forecast(wet: &[bool]) -> Forecast {
        let from: Timestamp = "2026-12-23T18:00:00Z".parse().unwrap();
        let hour = |(ahead, wet): (usize, &bool)| {
            let from = from + SignedDuration::from_hours(ahead as i64);
            let kind = if *wet { Sky::Snow } else { Sky::Cloudy };
            // Yr shows rain and snow also where it expects less than it can say.
            WeatherHour::new(from, 1, Conditions { strength: Strength::Light, ..kind.into() }, 0.)
        };
        Forecast::new("UTC", from, wet.iter().enumerate().map(hour).collect(), vec![])
    }

    #[test]
    fn it_says_when_the_weather_turns() {
        let now: Timestamp = "2026-12-23T18:20:00Z".parse().unwrap();
        let say = |wet: &[bool]| coming(&forecast(wet), now, &TimeZone::UTC).unwrap();
        assert!(say(&[false, false, true]).ends_with(", then light snow."));
        assert!(say(&[true, true, false]).starts_with("Stops around "));
        assert!(say(&[true, true, false, false, false, true]).starts_with("Dry from "));
        assert!(say(&[true, false, true, false, false]).starts_with("On and off until "));
        assert_eq!(say(&[true, false, true]), "On and off for the next 24 hours.");
        assert_eq!(say(&[true; 24]), "Continues for the next 24 hours.");
        let mut tomorrow = [false; 24];
        tomorrow[8] = true;
        assert!(say(&tomorrow).contains(" tomorrow, then"));
        assert_eq!(say(&[false; 24]), "Dry for the next 24 hours.");
        assert_eq!(coming(&forecast(&[]), now, &TimeZone::UTC), None);

        // The radar knows better, down to the minute.
        let seen = |wet: &[bool], rates: &[f64]| {
            let mut seen = forecast(wet);
            seen.more.soon = Some(Soon { from: now, rates: rates.to_vec() });
            coming(&seen, now, &TimeZone::UTC).unwrap()
        };
        assert_eq!(seen(&[true, false, false], &[0., 0., 0., 0.6, 0.6]), "Snow starts in 15 min.");
        assert_eq!(seen(&[true, false, false, false], &[0.4, 0.4, 0., 0., 0.]), "Stops in 10 min.");
    }
}
