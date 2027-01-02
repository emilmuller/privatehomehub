//! What happens with a device every week at the same times, such as a heater that turns on before people get up. An
//! automation does it.

use jiff::civil::{Time, Weekday};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::InScene;

/// The schedule of a device with the automation that has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeekSchedule {
    pub automation: Uuid,
    /// Left out if its code does more than what can be set here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetSchedule>,
}

/// What people choose for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetSchedule {
    /// Whose schedule it is. Everything in it is this device or one of its settings.
    pub device: Uuid,
    /// Without any, the schedule is gone.
    pub changes: Vec<WeeklyChange>,
}

/// What a device is set to at a time of the day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeeklyChange {
    /// By the clock at home, to the minute.
    pub at: Time,
    /// Every day if there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<Day>,
    pub to: Vec<InScene>,
}

/// As it is called in the code of automations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    pub const ALL: [Self; 7] =
        [Self::Monday, Self::Tuesday, Self::Wednesday, Self::Thursday, Self::Friday, Self::Saturday, Self::Sunday];

    pub fn name(self) -> &'static str {
        match self {
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
            Self::Sunday => "Sunday",
        }
    }

    pub fn is_weekend(self) -> bool {
        matches!(self, Self::Saturday | Self::Sunday)
    }

    /// The seven days from this one on, for a home where the week begins with it.
    pub fn from(first: Weekday) -> impl Iterator<Item = Self> {
        let first = first.to_monday_zero_offset() as usize;
        (0..7).map(move |day| Self::ALL[(first + day) % 7])
    }
}
