//! What to look up for at night, so that apps can draw where it is.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// The sky over a place while there is something to see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkyScene {
    /// In degrees, like in [`Location`](crate::Location).
    pub latitude: f64,
    pub longitude: f64,
    /// Whose clocks people have there.
    pub time_zone: String,
    pub from: Timestamp,
    pub until: Timestamp,
    /// When to look first.
    pub best: Timestamp,
    /// What it is about. The first one is the easiest to find.
    pub shows: Vec<SkyTarget>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SkyTarget {
    Body {
        body: SkyBody,
    },
    /// Where shooting stars seem to come from, in degrees among the stars.
    Radiant {
        ascension: f64,
        declination: f64,
    },
}

/// The ones that people see without a telescope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkyBody {
    Sun,
    Moon,
    Mercury,
    Venus,
    Mars,
    Jupiter,
    Saturn,
}

impl SkyBody {
    pub const PLANETS: [Self; 5] = [Self::Mercury, Self::Venus, Self::Mars, Self::Jupiter, Self::Saturn];

    /// In a sentence, such as `the moon` or `Venus`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sun => "the sun",
            Self::Moon => "the moon",
            Self::Mercury => "Mercury",
            Self::Venus => "Venus",
            Self::Mars => "Mars",
            Self::Jupiter => "Jupiter",
            Self::Saturn => "Saturn",
        }
    }
}
