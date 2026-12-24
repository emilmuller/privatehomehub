//! Which theme it is today, for whoever lets the app change with the year.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::{Theme, get, themes};

/// The time of the year that a theme is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Season(Season),
    Holiday(Holiday),
}

/// It comes at another time on the other half of the earth, and never where there is no such season.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Season {
    Winter,
    Spring,
    Summer,
    Autumn,
}

/// A day in the year, with some days before and after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holiday {
    /// The id of a day in `hub-dates`. Only the hub knows when it is.
    pub day: &'static str,
    pub before: u8,
    pub after: u8,
}

impl Season {
    /// The season at a latitude. Close to the equator there are none, and near it on both sides people do not count in
    /// four of them.
    pub fn at(day: Date, latitude: f64) -> Option<Self> {
        const TROPICS: f64 = 23.5;
        if latitude.abs() < TROPICS {
            return None;
        }
        let month = if latitude < 0. { day.month() + 6 } else { day.month() };
        Some(match month % 12 {
            0..=2 => Self::Winter,
            3..=5 => Self::Spring,
            6..=8 => Self::Summer,
            _ => Self::Autumn,
        })
    }
}

/// What somebody chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// The id of the theme that they see most of the time.
    pub theme: String,
    /// Whether the themes of the seasons take its place.
    pub seasons: bool,
    /// Whether the themes of holidays take its place around them.
    pub holidays: bool,
    /// The ids of the themes of holidays that they leave out.
    pub without: Vec<String>,
}

impl Default for Choice {
    fn default() -> Self {
        Self { theme: "earth".into(), seasons: false, holidays: false, without: Vec::new() }
    }
}

/// The days on which a theme takes the place of the usual one, both included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Days {
    /// The id of the theme.
    pub theme: String,
    pub from: Date,
    pub to: Date,
    /// The holiday itself.
    pub day: Date,
}

/// What an app has to know to look right, today and for months to come.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Year {
    pub choice: Choice,
    /// When the holidays are, for about a year.
    pub days: Vec<Days>,
}

impl Year {
    /// The theme for a day at a latitude. A holiday goes before a season, and a short holiday before a long one.
    pub fn on(&self, day: Date, latitude: f64) -> &'static Theme {
        let Choice { theme, seasons, holidays, without } = &self.choice;
        let holiday = self
            .days
            .iter()
            .filter(|days| *holidays && (days.from..=days.to).contains(&day) && !without.contains(&days.theme))
            // The hub may be newer than the app and have a theme that the app does not.
            .filter_map(|days| Some((days, get(&days.theme)?)))
            .min_by_key(|(days, _)| (days.to - days.from).get_days())
            .map(|(_, theme)| theme);
        let season = || {
            let now = When::Season(Season::at(day, latitude).filter(|_| *seasons)?);
            themes().iter().find(|theme| theme.when == Some(now))
        };
        holiday.or_else(season).or_else(|| get(theme)).unwrap_or(&themes()[0])
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn year(seasons: bool, holidays: bool) -> Year {
        let days = |theme: &str, from: i8, day: i8, to: i8| Days {
            theme: theme.into(),
            from: date(2026, 12, from),
            to: date(2026, 12, to),
            day: date(2026, 12, day),
        };
        Year {
            choice: Choice { theme: "mars".into(), seasons, holidays, without: Vec::new() },
            days: vec![days("christmas", 1, 25, 30), days("diwali", 5, 6, 7), days("from-a-newer-hub", 24, 24, 24)],
        }
    }

    #[test]
    fn nothing_changes_for_whoever_did_not_ask_for_it() {
        assert_eq!(year(false, false).on(date(2026, 12, 24), 60.).id, "mars");
    }

    #[test]
    fn follows_the_seasons_of_the_place() {
        let on = |month, latitude| year(true, false).on(date(2026, month, 24), latitude).id;
        assert_eq!(on(12, 60.), "winter");
        assert_eq!(on(12, -34.), "summer");
        assert_eq!(on(3, 60.), "spring");
        assert_eq!(on(4, -34.), "autumn");
        assert_eq!(on(10, 26.9), "autumn");
        assert_eq!(on(12, 1.), "mars");
    }

    #[test]
    fn a_holiday_goes_first_unless_somebody_leaves_it_out() {
        let mut year = year(true, true);
        let on = |year: &Year, day| year.on(date(2026, 12, day), 60.).id;
        assert_eq!(on(&year, 24), "christmas");
        assert_eq!(on(&year, 6), "diwali");
        assert_eq!(on(&year, 31), "winter");
        year.choice.without = vec!["diwali".into()];
        assert_eq!(on(&year, 6), "christmas");
    }

    #[test]
    fn a_theme_that_is_gone_leaves_the_first_one() {
        let mut year = year(false, false);
        year.choice.theme = "saturn".into();
        assert_eq!(year.on(date(2026, 5, 1), 60.).id, "earth");
    }
}
