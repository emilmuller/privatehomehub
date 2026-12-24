use std::fmt;

use jiff::civil::Date;

use crate::{Falls, Holiday, Land, Light, Scene, Theme, Trees, When};

/// Why a theme cannot be used. A sentence for whoever wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfit(pub String);

impl fmt::Display for Unfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unfit {}

/// The longest name and description that there is room for.
const NAME: usize = 32;
const ABOUT: usize = 80;

impl Theme {
    /// Makes sure that every app can draw it: amounts that are too large become as large as they can be. Only what cannot
    /// be guessed is an error.
    pub fn tidied(mut self) -> Result<Self, Unfit> {
        let short = |text: &str, most: usize| text.trim().chars().filter(|c| !c.is_control()).take(most).collect();
        self.name = short(&self.name, NAME);
        self.about = short(&self.about, ABOUT);
        if self.name.is_empty() {
            return Err(Unfit("A theme needs a name.".into()));
        }
        if let Scene::Land(land) = &mut self.scene {
            tidy(land);
        }
        if let Some(When::Holiday(holiday)) = &mut self.when {
            holiday.day = holiday.day.trim().to_owned();
            // More than this is no holiday, and it would hide the theme that somebody chose.
            holiday.before = holiday.before.min(45);
            holiday.after = holiday.after.min(45);
            if holiday.day.is_empty() {
                return Err(Unfit("A holiday needs a day, such as diwali or 06-23.".into()));
            }
        }
        Ok(self)
    }
}

fn tidy(land: &mut Land) {
    let part = |amount: &mut f32| *amount = whole(*amount).clamp(0., 1.);
    let place = |at: &mut f32| *at = whole(*at).clamp(-1., 1.);
    let Land { stars, northern_lights, clouds, light, horizon, ridges, steep, mist, snow, .. } = land;
    [stars, northern_lights, clouds, steep, mist, snow].into_iter().for_each(part);
    place(horizon);
    *ridges = (*ridges).clamp(2, 9);
    let Light { x, y, size, glow, lit, .. } = light;
    [x, y].into_iter().for_each(place);
    [size, glow, lit].into_iter().for_each(part);
    if let Some(Trees { size, .. }) = &mut land.trees {
        *size = whole(*size).clamp(0.2, 2.);
    }
    if let Some(water) = &mut land.water {
        *water = whole(*water).clamp(-1., 0.5);
    }
    if let Some(Falls { amount, .. }) = &mut land.falls {
        part(amount);
    }
    [&mut land.fireworks, &mut land.flowers].into_iter().for_each(part);
}

fn whole(number: f32) -> f32 {
    if number.is_finite() { number } else { 0. }
}

impl Holiday {
    /// The month and the day, if it is the same one every year.
    pub fn every_year(&self) -> Option<(i8, i8)> {
        let (month, day) = self.day.split_once('-')?;
        let (month, day) = (month.parse().ok()?, day.parse().ok()?);
        // The 29th of February is one as well.
        Date::new(2024, month, day).ok()?;
        Some((month, day))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, Tones, builtin};

    #[test]
    fn the_ones_that_come_with_the_app_are_fit() {
        for theme in builtin() {
            assert_eq!(theme.clone().tidied().unwrap(), theme);
            let text = serde_json::to_string(&theme).unwrap();
            assert_eq!(serde_json::from_str::<Theme>(&text).unwrap(), theme, "{text}");
        }
    }

    #[test]
    fn what_somebody_wrote_needs_only_what_is_special_about_it() {
        let text = r##"{
            "id": "", "name": " Cabin ", "tones": { "night": "#101820", "day": "#eef2f5", "accent": "#3a7ca5" },
            "scene": { "land": { "stars": 7, "ridges": 40, "falls": { "kind": "snow", "colors": ["#ffffff", "#eeeeff"], "amount": 2 } } },
            "when": { "holiday": { "day": "06-23", "before": 200 } }
        }"##;
        let theme = serde_json::from_str::<Theme>(text).unwrap().tidied().unwrap();
        assert_eq!(theme.name, "Cabin");
        assert_eq!(theme.tones.unwrap(), Tones {
            night: Color(0x101820),
            day: Color(0xeef2f5),
            accent: Color(0x3a7ca5)
        });
        let Scene::Land(land) = &theme.scene else { panic!("{:?}", theme.scene) };
        assert_eq!((land.stars, land.ridges, land.falls.unwrap().amount), (1., 9, 1.));
        let Some(When::Holiday(holiday)) = &theme.when else { panic!("{:?}", theme.when) };
        assert_eq!((holiday.every_year(), holiday.before), (Some((6, 23)), 45));
    }
}
