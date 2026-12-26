//! What the weather at home is worth a word for: official warnings, and northern lights in a clear night. What the forecast
//! says about storms, heavy rain and ice comes from the part that knows the day.

use hub_dates::night_lights;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    notices::{Notice, Thing, ThingKind, Weight},
    weather::{Forecast, Warning, WarningLevel},
};

use crate::WeatherService;

/// Good enough to put on a jacket for.
const STRONG: f64 = 0.45;

impl Lookout for WeatherService {
    fn id(&self) -> &'static str {
        "weather"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let Some(home) = self.0.home.location().await.map_err(|error| error.to_string())? else {
                return Ok(vec![]);
            };
            let Some(forecast) = self.at(home.latitude, home.longitude).await else { return Ok(vec![]) };
            let warnings = forecast.more.warnings_from(asked.now).map(|warning| warned(warning, asked));
            Ok(warnings.chain(lights(&forecast, (home.latitude, home.longitude), asked)).collect())
        })
    }
}

fn warned(warning: &Warning, asked: &Asked) -> Notice {
    let (weight, level) = match warning.level {
        WarningLevel::Yellow => (Weight::Matters, "yellow"),
        WarningLevel::Orange => (Weight::Urgent, "orange"),
        WarningLevel::Red => (Weight::Danger, "red"),
    };
    // The names that the forecast has for the same weather, so that nobody hears of it twice.
    let same = match warning.event.as_str() {
        "wind" | "gale" => "storm",
        "snow" | "blowingSnow" => "heavy-snow",
        "rain" | "rainFlood" => "heavy-rain",
        "lightning" => "thunder",
        other => other,
    };
    let time = match (warning.from > asked.now, warning.until) {
        (true, _) => format!("From {}.", low(&asked.at(warning.from))),
        (false, Some(until)) => format!("Until {}.", low(&asked.at(until))),
        (false, None) => String::new(),
    };
    Notice {
        // Whoever dismissed it hears of it again when it gets worse.
        id: format!("warning-{level}@{}", warning.id),
        kind: "warning".into(),
        icon: warning.emoji().into(),
        title: format!("{}: {}", warning.level.words(), warning.title),
        text: [time.as_str(), first_sentence(&warning.text)].join(" ").trim().to_owned(),
        weight,
        at: Some(warning.from),
        about: Some(Thing::new(ThingKind::Weather, same)),
        ..nothing()
    }
}

fn lights(forecast: &Forecast, (latitude, longitude): (f64, f64), asked: &Asked) -> Option<Notice> {
    let seen = night_lights(forecast, latitude, longitude, asked.now).filter(|seen| seen.strength >= STRONG)?;
    let words = forecast.more.lights_at(seen.from)?.words();
    let is_now = seen.from <= asked.now;
    Some(Notice {
        id: format!("lights@{}", asked.day_of(seen.from)),
        kind: "northern-lights".into(),
        icon: "🌌".into(),
        title: if is_now { format!("{words} now") } else { format!("{words} from {}", asked.clock(seen.from)) },
        text: format!("Clear sky and a good chance until {}.", asked.clock(seen.until)),
        weight: Weight::Note,
        at: Some(seen.from),
        about: Some(Thing::new(ThingKind::Weather, "lights")),
        ..nothing()
    })
}

fn nothing() -> Notice {
    Notice {
        id: String::new(),
        kind: String::new(),
        icon: String::new(),
        title: String::new(),
        text: String::new(),
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: None,
        presses: vec![],
    }
}

/// `today at 16:30` in the middle of a sentence. The names of the days keep their capital.
fn low(at: &str) -> String {
    ["Today", "Tomorrow"]
        .iter()
        .find(|day| at.starts_with(**day))
        .map_or_else(|| at.to_owned(), |day| format!("{}{}", day.to_lowercase(), &at[day.len()..]))
}

fn first_sentence(text: &str) -> &str {
    let end = text.match_indices(['.', '!', '\n']).map(|(at, _)| at).find(|at| {
        // `3.5 metres` is not the end of one.
        text[at + 1..].chars().next().is_none_or(char::is_whitespace)
    });
    end.map_or(text, |end| text[..=end].trim_end())
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn a_warning_says_since_when_and_what() {
        let now = "2026-12-25T10:00:00Z".parse().unwrap();
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true };
        let warning = |from: &str| Warning {
            id: "2.49".into(),
            level: WarningLevel::Orange,
            title: "Heavy snow".into(),
            event: "snow".into(),
            area: "Østlandet".into(),
            from: from.parse().unwrap(),
            until: Some("2026-12-26T06:00:00Z".parse().unwrap()),
            text: "Up to 3.5 cm an hour above 200 m. Later rain.".into(),
            consequences: String::new(),
            advice: String::new(),
            link: None,
        };
        let later = warned(&warning("2026-12-25T18:00:00Z"), &asked);
        assert_eq!((later.title.as_str(), later.weight), ("Orange warning: Heavy snow", Weight::Urgent));
        assert_eq!(later.text, "From today at 18:00. Up to 3.5 cm an hour above 200 m.");
        assert_eq!(later.about, Some(Thing::new(ThingKind::Weather, "heavy-snow")));
        let now = warned(&warning("2026-12-25T06:00:00Z"), &asked);
        assert!(now.text.starts_with("Until tomorrow at 06:00. "));
    }
}
