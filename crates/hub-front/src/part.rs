use jiff::civil::Time;

/// The parts of a day in which people want to know something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Morning,
    Day,
    Evening,
    Night,
}

impl Part {
    pub fn of(time: Time) -> Self {
        match time.hour() {
            4..=10 => Self::Morning,
            11..=16 => Self::Day,
            17..=21 => Self::Evening,
            _ => Self::Night,
        }
    }

    /// Also how it is written down.
    pub fn words(self) -> &'static str {
        match self {
            Self::Morning => "morning",
            Self::Day => "day",
            Self::Evening => "evening",
            Self::Night => "night",
        }
    }
}
