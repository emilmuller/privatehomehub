//! What is only known in some places, or only matters now and then.

use jiff::{SignedDuration, Timestamp, civil::Date};
use serde::{Deserialize, Serialize};

/// Everything beyond the usual forecast.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct More {
    /// Rain and snow in the next hour and a half. Only in the Nordic countries, where the radar sees it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soon: Option<Soon>,
    /// Those that are in force at the place now or later, the worst first. Only in Norway and on the sea around it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
    /// Northern or southern lights in the next days. Empty where nobody ever sees them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lights: Vec<Lights>,
    /// Three weeks, day by day. Only in the Nordic countries.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub weeks: Vec<LaterDay>,
    /// Hour by hour. Only in Norway.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub air: Vec<Air>,
    /// Hour by hour, for a place by the sea in the north-west of Europe.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sea: Vec<Sea>,
}

/// What falls in the next minutes, as the radar sees it coming.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Soon {
    pub from: Timestamp,
    /// In millimetres per hour, every [`Soon::STEP`].
    pub rates: Vec<f64>,
}

impl Soon {
    pub const STEP: SignedDuration = SignedDuration::from_mins(5);
    /// Below this, nobody gets wet.
    pub const WET: f64 = 0.1;

    pub fn until(&self) -> Timestamp {
        self.from.saturating_add(Self::STEP * self.rates.len() as i32).unwrap_or(Timestamp::MAX)
    }

    pub fn at(&self, moment: Timestamp) -> Option<f64> {
        let passed = moment.duration_since(self.from).as_secs();
        self.rates.get(usize::try_from(passed.div_euclid(Self::STEP.as_secs())).ok()?).copied()
    }

    /// Each step with what falls in it.
    pub fn steps(&self) -> impl Iterator<Item = (Timestamp, f64)> {
        self.rates.iter().enumerate().map(|(at, rate)| (self.from + Self::STEP * at as i32, *rate))
    }

    pub fn is_dry(&self) -> bool {
        self.rates.iter().all(|rate| *rate < Self::WET)
    }
}

/// How bad it can get, in the colours that all of Europe uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningLevel {
    Yellow,
    Orange,
    Red,
}

impl WarningLevel {
    pub fn words(self) -> &'static str {
        match self {
            Self::Yellow => "Yellow warning",
            Self::Orange => "Orange warning",
            Self::Red => "Red warning",
        }
    }
}

/// A warning of the Meteorological Institute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Warning {
    pub id: String,
    pub level: WarningLevel,
    /// Such as `Severe icing on ships`.
    pub title: String,
    /// What the service calls this kind of weather, such as `blowingSnow`.
    #[serde(default)]
    pub event: String,
    /// Such as `Trøndelag`.
    pub area: String,
    pub from: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// What can happen.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub consequences: String,
    /// What to do.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub advice: String,
    /// Where to read more about this kind of weather.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

impl Warning {
    /// As one emoji, which every app can draw.
    pub fn emoji(&self) -> &'static str {
        match self.event.as_str() {
            "wind" | "gale" | "polarLow" => "💨",
            "snow" | "blowingSnow" | "avalanches" => "🌨",
            "rain" | "rainFlood" | "flood" | "landslide" => "🌧",
            "lightning" => "⛈",
            "ice" | "icing" => "🧊",
            "stormSurge" => "🌊",
            "forestFire" => "🔥",
            _ => "⚠",
        }
    }
}

/// How strong the northern or southern lights look for three hours, if the sky is dark and clear.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Lights {
    pub from: Timestamp,
    /// How restless the magnetic field is, from 0 to 9.
    pub kp: f64,
    /// From 0 to 1. Below 0.3 they are low in the sky.
    pub strength: f64,
    /// They are the southern ones.
    #[serde(default)]
    pub south: bool,
}

impl Lights {
    pub const LONG: SignedDuration = SignedDuration::from_hours(3);

    pub fn words(self) -> &'static str {
        if self.south { "Southern lights" } else { "Northern lights" }
    }
}

/// One of the next 21 days. The further away it is, the further apart are the numbers in the ranges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaterDay {
    pub day: Date,
    pub low: f64,
    pub high: f64,
    /// Eight times out of ten, the coldest hour is not colder and the warmest not warmer than this.
    pub range: (f64, f64),
    /// In millimetres.
    pub precipitation: f64,
    /// Of any rain or snow, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chance: Option<f64>,
    /// In percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frost: Option<f64>,
}

impl LaterDay {
    /// So many days are worth showing. Some answers have a few more, about which hardly anything is known.
    pub const AHEAD: usize = 21;
}

/// How dirty the air is during an hour.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Air {
    pub from: Timestamp,
    /// From 1 to 5. Moderate begins at 2, high at 3 and very high at 4.
    pub index: f64,
}

impl Air {
    pub fn words(self) -> &'static str {
        match self.index {
            index if index < 2. => "Good",
            index if index < 3. => "Moderate",
            index if index < 4. => "Poor",
            _ => "Very poor",
        }
    }
}

/// The sea at the nearest coast during an hour.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sea {
    pub from: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    /// How high the waves are, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waves: Option<f64>,
}

/// The hour in a list of hours in which a moment is.
fn hour_of<T: Copy>(hours: &[T], from: impl Fn(&T) -> Timestamp, long: SignedDuration, moment: Timestamp) -> Option<T> {
    let hour = hours.iter().rev().find(|hour| from(hour) <= moment)?;
    (moment.duration_since(from(hour)) < long).then_some(*hour)
}

impl More {
    pub fn air_at(&self, moment: Timestamp) -> Option<Air> {
        hour_of(&self.air, |air| air.from, SignedDuration::from_hours(1), moment)
    }

    pub fn sea_at(&self, moment: Timestamp) -> Option<Sea> {
        // It changes slowly, and steps get longer further ahead.
        hour_of(&self.sea, |sea| sea.from, SignedDuration::from_hours(6), moment)
    }

    pub fn lights_at(&self, moment: Timestamp) -> Option<Lights> {
        hour_of(&self.lights, |lights| lights.from, Lights::LONG, moment)
    }

    /// Those that have not ended yet.
    pub fn warnings_from(&self, moment: Timestamp) -> impl Iterator<Item = &Warning> {
        self.warnings.iter().filter(move |warning| warning.until.is_none_or(|until| until > moment))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_radar_sees_a_while_ahead() {
        let from: Timestamp = "2026-12-25T12:00:00Z".parse().unwrap();
        let minutes = |minutes| from + SignedDuration::from_mins(minutes);
        let soon = |rates: &[f64]| Soon { from, rates: rates.to_vec() };
        let shower = soon(&[0., 0., 0.4, 1.2, 0., 0.3, 0., 0., 0.]);
        assert_eq!((shower.at(minutes(17)), shower.at(minutes(45)), shower.at(minutes(-1))), (Some(1.2), None, None));
        assert!(soon(&[0., 0.05]).is_dry() && !shower.is_dry());
        assert_eq!(shower.until(), minutes(45));
    }
}
