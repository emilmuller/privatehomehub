//! Which theme it is today, for whoever lets the app change with the year.

use jiff::civil::Date;
use serde::{Deserialize, Deserializer, Serialize};

use crate::Theme;

/// The time of the year that a theme is made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    Season(Season),
    Holiday(Holiday),
}

/// It comes at another time on the other half of the earth, and never where there is no such season.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Season {
    Winter,
    Spring,
    Summer,
    Autumn,
}

/// A day in the year, with some days before and after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Holiday {
    /// A day that the hub knows, such as `diwali`, or the same day every year, such as `06-23`.
    pub day: String,
    #[serde(default)]
    pub before: u8,
    #[serde(default)]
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
    /// Whether the themes of holidays take its place for a few days.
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

/// Everything that an app has to know to look right, today and for months to come.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Themes {
    /// The ones that come with the app, and then those that were made at home.
    #[serde(deserialize_with = "those_we_know")]
    pub all: Vec<Theme>,
    pub choice: Choice,
    /// When the holidays are, for about a year.
    pub days: Vec<Days>,
}

/// The hub may be newer than the app and have a theme that the app cannot draw. The others count.
fn those_we_know<'de, D: Deserializer<'de>>(themes: D) -> Result<Vec<Theme>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Known(Box<Theme>),
        Other(serde::de::IgnoredAny),
    }
    let known = |theme| match theme {
        Either::Known(theme) => Some(*theme),
        Either::Other(_) => None,
    };
    Ok(Vec::<Either>::deserialize(themes)?.into_iter().filter_map(known).collect())
}

impl Themes {
    /// Before the hub said anything.
    pub fn first() -> Self {
        Self { all: crate::builtin(), ..Self::default() }
    }

    pub fn get(&self, id: &str) -> Option<&Theme> {
        self.all.iter().find(|theme| theme.id == id)
    }

    /// The theme for a day at a latitude. A holiday goes before a season, and a short holiday before a long one.
    pub fn on(&self, day: Date, latitude: f64) -> Option<&Theme> {
        let Choice { theme, seasons, holidays, without } = &self.choice;
        let holiday = self
            .days
            .iter()
            .filter(|days| *holidays && (days.from..=days.to).contains(&day) && !without.contains(&days.theme))
            .min_by_key(|days| ((days.to - days.from).get_days(), (days.day - day).get_days().abs()))
            .and_then(|days| self.get(&days.theme));
        let season = || {
            let now = When::Season(Season::at(day, latitude).filter(|_| *seasons)?);
            self.all.iter().find(|theme| theme.when.as_ref() == Some(&now))
        };
        holiday.or_else(season).or_else(|| self.get(theme)).or_else(|| self.all.first())
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::builtin;

    fn themes(seasons: bool, holidays: bool) -> Themes {
        let days = |theme: &str, from: i8, day: i8, to: i8| Days {
            theme: theme.into(),
            from: date(2026, 12, from),
            to: date(2026, 12, to),
            day: date(2026, 12, day),
        };
        Themes {
            all: builtin(),
            choice: Choice { theme: "mars".into(), seasons, holidays, without: vec!["diwali".into()] },
            days: vec![days("christmas", 1, 25, 30), days("new-year", 30, 31, 31), days("diwali", 5, 6, 7)],
        }
    }

    #[test]
    fn nothing_changes_for_whoever_did_not_ask_for_it() {
        assert_eq!(themes(false, false).on(date(2026, 12, 24), 60.).unwrap().id, "mars");
    }

    #[test]
    fn follows_the_seasons_of_the_place() {
        let on = |month, latitude| themes(true, false).on(date(2026, month, 24), latitude).unwrap().id.clone();
        assert_eq!(on(12, 60.), "winter");
        assert_eq!(on(12, -34.), "summer");
        assert_eq!(on(3, 60.), "spring");
        assert_eq!(on(4, -34.), "autumn");
        assert_eq!(on(10, 26.9), "autumn");
        assert_eq!(on(12, 1.), "mars");
    }

    #[test]
    fn a_holiday_goes_first_unless_somebody_leaves_it_out() {
        let on = |day| themes(true, true).on(date(2026, 12, day), 60.).unwrap().id.clone();
        assert_eq!(on(24), "christmas");
        assert_eq!(on(6), "christmas");
        assert_eq!(on(30), "new-year");
        assert_eq!(on(31), "new-year");
    }

    #[test]
    fn a_theme_from_a_newer_hub_costs_none_of_the_others() {
        let text = r#"{ "all": [{ "id": "a", "name": "A", "scene": "earth" }, { "id": "b", "name": "B", "scene": "venus" },
            { "id": "c", "name": "C" }], "choice": { "theme": "c" } }"#;
        let themes: Themes = serde_json::from_str(text).unwrap();
        assert_eq!(themes.all.iter().map(|theme| theme.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!(themes.on(date(2026, 5, 1), 60.).unwrap().id, "c");
    }

    #[test]
    fn a_theme_that_is_gone_leaves_the_first_one() {
        let mut themes = themes(false, false);
        themes.choice.theme = "ours".into();
        assert_eq!(themes.on(date(2026, 5, 1), 60.).unwrap().id, "earth");
    }
}
