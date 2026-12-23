//! How the weather is said and which pictures and colours go with it.

use gpui_kit::{Hsla, rgb};
use hub_client::protocol::weather::{Conditions, Forecast, Sky, SunDay, WeatherHour};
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
            Some(dry) => format!("It stops around {}.", at(dry.from)),
            None => "It goes on for the next 24 hours.".into(),
        });
    }
    Some(match ahead.iter().find(|hour| is_wet(hour)) {
        Some(wet) => format!("Dry until {}, then {}.", at(wet.from), wet.sky.words().to_lowercase()),
        None => "Dry for the next 24 hours.".into(),
    })
}

/// The next time the sun comes up or goes down, and whether it comes up. None while it stays where it is.
pub fn next_turn(now: Timestamp, zone: &TimeZone, latitude: f64, longitude: f64) -> Option<(Timestamp, bool)> {
    let today = zone.to_datetime(now).date();
    // Yesterday's sun can set after midnight.
    let days = [today.yesterday().ok()?, today, today.tomorrow().ok()?];
    let turns = days.into_iter().filter_map(|day| match hub_dates::sun_on(day, zone, latitude, longitude) {
        SunDay::Rises { rise, set } => Some([(rise, true), (set, false)]),
        _ => None,
    });
    turns.flatten().filter(|(at, _)| *at > now).min()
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
        assert!(say(&[true, true, false]).starts_with("It stops around "));
        let mut tomorrow = [false; 24];
        tomorrow[8] = true;
        assert!(say(&tomorrow).contains(" tomorrow, then"));
        assert_eq!(say(&[false; 24]), "Dry for the next 24 hours.");
        assert_eq!(coming(&forecast(&[]), now, &TimeZone::UTC), None);
    }

    #[test]
    fn the_next_turn_of_the_sun() {
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let next = |now: &str, latitude| next_turn(now.parse().unwrap(), &oslo, latitude, 15.);
        assert!(!next("2026-12-23T11:00:00Z", 60.).unwrap().1);
        let (rise, up) = next("2026-12-23T20:00:00Z", 60.).unwrap();
        assert!(up && rise.to_string().starts_with("2026-12-24"));
        assert_eq!(next("2026-12-23T11:00:00Z", 78.), None);
    }
}
