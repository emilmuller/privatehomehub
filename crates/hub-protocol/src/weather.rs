//! The weather at some place: now, in the coming days, and what it was like lately.

use jiff::{SignedDuration, Timestamp, civil::Date};
use serde::{Deserialize, Serialize};

use crate::Weather;

/// So far ahead people want to know when the weather turns.
const AHEAD: SignedDuration = SignedDuration::from_hours(24);
/// Rain that stops for less than this comes and goes.
const BREAK: SignedDuration = SignedDuration::from_hours(3);

/// What is known about one place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    /// Whose clocks decide where a day begins, such as `Europe/Oslo`.
    pub time_zone: String,
    /// When the weather service worked it out.
    pub made_at: Timestamp,
    /// In order, from the start of yesterday at the earliest. Hour by hour first, further ahead in steps of six.
    pub hours: Vec<WeatherHour>,
    /// In order. Days that are over stay as they were.
    pub days: Vec<WeatherDay>,
}

impl Forecast {
    pub fn at(&self, moment: Timestamp) -> Option<&WeatherHour> {
        self.hours.iter().rev().find(|hour| hour.from <= moment).filter(|hour| moment < hour.until())
    }

    pub fn day(&self, day: Date) -> Option<&WeatherDay> {
        self.days.iter().find(|weather| weather.day == day)
    }

    /// When rain or snow begins next, or when it stops. It goes by the symbols of the hours, because everybody sees
    /// those beside what is said here, and however little falls, both have to agree. None if nothing is known.
    pub fn turn(&self, now: Timestamp) -> Option<Turn<'_>> {
        let mut ahead = self.hours.iter().filter(|hour| hour.until() > now && hour.from < now + AHEAD).peekable();
        if !ahead.peek()?.sky.is_wet() {
            return Some(ahead.find(|hour| hour.sky.is_wet()).map_or(Turn::StaysDry, Turn::Starts));
        }
        let (mut on_and_off, mut dry_from) = (false, None);
        for hour in ahead {
            match dry_from {
                None if !hour.sky.is_wet() => dry_from = Some(hour.from),
                Some(at) if hour.sky.is_wet() && hour.from.duration_since(at) >= BREAK => {
                    return Some(Turn::Stops { at, on_and_off, again: Some(hour.from) });
                }
                Some(_) if hour.sky.is_wet() => (on_and_off, dry_from) = (true, None),
                _ => {}
            }
        }
        Some(match dry_from {
            Some(at) => Turn::Stops { at, on_and_off, again: None },
            None => Turn::Continues { on_and_off },
        })
    }
}

/// What rain and snow do in the next 24 hours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn<'a> {
    StaysDry,
    /// It is dry until this hour.
    Starts(&'a WeatherHour),
    Stops {
        at: Timestamp,
        /// It has short breaks before that.
        on_and_off: bool,
        /// When it begins once more.
        again: Option<Timestamp>,
    },
    Continues {
        on_and_off: bool,
    },
}

/// The weather from one moment on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherHour {
    pub from: Timestamp,
    /// How long it stands for: 1 hour, or 6 further ahead.
    pub hours: u8,
    pub sky: Conditions,
    /// While the sun is down, to draw a moon instead of a sun.
    #[serde(default)]
    pub night: bool,
    /// In degrees Celsius, like all temperatures here.
    pub temperature: f64,
    /// In millimetres, during all of it.
    #[serde(default)]
    pub precipitation: f64,
    /// Of any rain or snow, in percent. Not known everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chance: Option<f64>,
    /// In metres per second.
    #[serde(default)]
    pub wind: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gusts: Option<f64>,
    /// Where the wind comes from, in degrees: 0 is north, 90 is east.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind_from: Option<f64>,
    /// How much of the sky is covered, from 0 to 1.
    #[serde(default)]
    pub clouds: f64,
    /// Where they are. Not known everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<CloudLayers>,
    /// Relative, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub humidity: Option<f64>,
    /// The UV index under a clear sky.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uv: Option<f64>,
    /// The coldest and the warmest during six hours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<(f64, f64)>,
}

/// How much of the sky is covered at each height, from 0 to 1. One can hide another.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CloudLayers {
    /// Up to 2 km, where most rain comes from.
    pub low: f64,
    /// Up to 5 km.
    pub middle: f64,
    /// Above that, thin and made of ice.
    pub high: f64,
    /// On the ground.
    #[serde(default)]
    pub fog: f64,
}

impl WeatherHour {
    pub fn until(&self) -> Timestamp {
        self.from.saturating_add(SignedDuration::from_hours(self.hours.into())).unwrap_or(Timestamp::MAX)
    }

    /// What it feels like, with the wind when it is cold and the damp when it is hot. The formulas are those of the
    /// weather services of Canada and the United States.
    pub fn feels_like(&self) -> f64 {
        let (t, kmh) = (self.temperature, self.wind * 3.6);
        if t <= 10.0 && kmh > 4.8 {
            let wind = kmh.powf(0.16);
            return 13.12 + 0.6215 * t - 11.37 * wind + 0.3965 * t * wind;
        }
        let Some(damp) = self.humidity.filter(|humidity| t >= 27.0 && *humidity >= 40.0) else { return t };
        let f = t * 1.8 + 32.0;
        let felt = -42.379 + 2.049_015_23 * f + 10.143_331_27 * damp
            - 0.224_755_41 * f * damp
            - 0.006_837_83 * f * f
            - 0.054_817_17 * damp * damp
            + 0.001_228_74 * f * f * damp
            + 0.000_852_82 * f * damp * damp
            - 0.000_001_99 * f * f * damp * damp;
        ((felt - 32.0) / 1.8).max(t)
    }
}

impl WeatherHour {
    /// The same for drawing a picture of it.
    pub fn outside(&self) -> Weather {
        let falls = match self.sky.strength {
            Strength::Light => 0.35,
            Strength::Normal => 0.65,
            Strength::Heavy => 1.0,
        };
        let (rain, snow) = match self.sky.kind {
            Sky::Rain => (falls, 0.0),
            Sky::Snow => (0.0, falls),
            Sky::Sleet => (falls / 2.0, falls / 2.0),
            _ => (0.0, 0.0),
        };
        Weather {
            temperature: self.temperature,
            clouds: self.clouds,
            rain,
            snow,
            fog: self.sky.kind == Sky::Fog,
            thunder: self.sky.thunder,
            // Weather services do not say. Where it is this warm, none is left.
            snow_on_ground: (self.temperature > 12.0).then_some(false),
        }
    }
}

/// A whole day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherDay {
    pub day: Date,
    pub sky: Conditions,
    pub low: f64,
    pub high: f64,
    /// In millimetres.
    pub precipitation: f64,
    /// The strongest of the day, in metres per second.
    pub wind: f64,
}

/// How it looks outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Conditions {
    pub kind: Sky,
    /// Of what falls.
    #[serde(default)]
    pub strength: Strength,
    /// It comes and goes, with some sun in between.
    #[serde(default)]
    pub showers: bool,
    #[serde(default)]
    pub thunder: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sky {
    Clear,
    Fair,
    PartlyCloudy,
    Cloudy,
    Fog,
    Rain,
    Sleet,
    Snow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strength {
    Light,
    #[default]
    Normal,
    Heavy,
}

impl Conditions {
    pub fn is_wet(self) -> bool {
        matches!(self.kind, Sky::Rain | Sky::Sleet | Sky::Snow)
    }

    /// Such as `Light snow showers and thunder`.
    pub fn words(self) -> String {
        let what = match self.kind {
            Sky::Clear => return "Clear".into(),
            Sky::Fair => return "Mostly clear".into(),
            Sky::PartlyCloudy => return "Partly cloudy".into(),
            Sky::Cloudy => return "Cloudy".into(),
            Sky::Fog => return "Fog".into(),
            Sky::Rain => "rain",
            Sky::Sleet => "sleet",
            Sky::Snow => "snow",
        };
        let mut words = match self.strength {
            Strength::Light => format!("light {what}"),
            Strength::Normal => what.to_owned(),
            Strength::Heavy => format!("heavy {what}"),
        };
        if self.showers {
            words += " showers";
        }
        if self.thunder {
            words += " and thunder";
        }
        words[..1].make_ascii_uppercase();
        words
    }

    /// As one emoji, which every app can draw.
    pub fn emoji(self, night: bool) -> &'static str {
        match (self.kind, self.showers) {
            (Sky::Rain | Sky::Sleet | Sky::Snow, _) if self.thunder => "⛈",
            (Sky::Clear, _) if night => "🌙",
            (Sky::Clear, _) => "☀",
            (Sky::Fair | Sky::PartlyCloudy, _) if night => "☁",
            (Sky::Fair, _) => "🌤",
            (Sky::PartlyCloudy, _) => "⛅",
            (Sky::Cloudy, _) => "☁",
            (Sky::Fog, _) => "🌫",
            (Sky::Rain, true) if !night => "🌦",
            (Sky::Rain | Sky::Sleet, _) => "🌧",
            (Sky::Snow, _) => "🌨",
        }
    }
}

/// What the sun does on one day at one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SunDay {
    /// It can set after midnight, in the weeks around a time when it does not set at all.
    Rises {
        rise: Timestamp,
        set: Timestamp,
    },
    StaysUp,
    StaysDown,
}
