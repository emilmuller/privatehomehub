//! Weather calendars. People can have any number of them, each for a place.

use hub_calendar::{Answer, Asked, Provided, Provider};
use hub_dates::sun_on;
use hub_protocol::{
    Location,
    calendar::{Look, OptionKind, ProviderAbout, ProviderOption, When},
    weather::{SunDay, WeatherDay},
};
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::WeatherService;

const PLACE: &str = "place";
const SUN: &str = "sun";
const FROM: &str = "from";
const UNTIL: &str = "until";

impl Provider for WeatherService {
    fn id(&self) -> &'static str {
        "weather"
    }

    fn about(&self, _: Uuid) -> Answer<'_, Vec<ProviderAbout>> {
        let option = |id: &str, name: &str, about: &str, kind| ProviderOption {
            id: id.into(),
            name: name.into(),
            about: about.into(),
            kind,
        };
        let options = vec![
            option(PLACE, "Where", "Such as where you go on holiday", OptionKind::Place { any: "Home".into() }),
            option(FROM, "From", "Only show it from this day on", OptionKind::Day),
            option(UNTIL, "Until", "Only show it up to this day", OptionKind::Day),
            option(
                SUN,
                "Sunrise and sunset",
                "On every day, also where there is no forecast yet",
                OptionKind::Switch { default: false },
            ),
        ];
        let about = ProviderAbout {
            id: "weather".into(),
            name: "Weather".into(),
            about: "The forecast from Yr, nine days ahead".into(),
            icon: "🌤".into(),
            options,
            offer: None,
        };
        Box::pin(async move { Ok(vec![about]) })
    }

    fn days<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Provided>> {
        Box::pin(async move {
            let place = match place(&asked.options) {
                Some(place) => place,
                None => self
                    .0
                    .home
                    .location()
                    .await
                    .map_err(|_| "The hub cannot look up where home is".to_owned())?
                    .ok_or("Nobody has said yet where home is. The owner can do that under Settings, Your home")?,
            };
            let day = |id| asked.options.get(id).and_then(Value::as_str).and_then(|day| day.parse::<Date>().ok());
            let from = day(FROM).map_or(asked.from, |from| from.max(asked.from));
            let to = day(UNTIL).map_or(asked.to, |until| until.saturating_add(1.day()).min(asked.to));
            if from >= to {
                return Ok(vec![]);
            }

            let wants_sun = asked.options.get(SUN).and_then(Value::as_bool).unwrap_or(false);
            let forecast = self.at(place.latitude, place.longitude).await;
            if forecast.is_none() && !wants_sun {
                return Err(if self.is_allowed().await {
                    "Yr does not answer right now. The hub keeps trying".into()
                } else {
                    "The hub may not ask for the weather yet. The owner can allow it under Settings, Your home".into()
                });
            }
            let zone = self.zone(place.latitude, place.longitude).await;
            let mut found = Vec::new();
            for day in from.series(1.day()).take_while(|day| *day < to) {
                let sun = sun_on(day, &zone, place.latitude, place.longitude);
                if let Some(weather) = forecast.as_ref().and_then(|forecast| forecast.day(day)) {
                    found.push(mark(
                        day,
                        weather.sky.emoji(sun == SunDay::StaysDown),
                        temperatures(weather),
                        words(weather, sun, &zone),
                    ));
                }
                if wants_sun {
                    let (icon, title) = match sun {
                        SunDay::Rises { .. } => ("🌅", sun_hours(sun, &zone)),
                        SunDay::StaysUp => ("☀", "All day".into()),
                        SunDay::StaysDown => ("🌌", "No sun".into()),
                    };
                    found.push(mark(day, icon, title, sun_words(sun, &zone)));
                }
            }
            Ok(found)
        })
    }
}

fn place(options: &Map<String, Value>) -> Option<Location> {
    let place: Location = serde_json::from_value(options.get(PLACE)?.clone()).ok()?;
    place.is_on_earth().then_some(place)
}

fn mark(day: Date, icon: &str, title: String, words: String) -> Provided {
    let when = When::Days { first: day, last: day };
    Provided { icon: Some(icon.into()), location: words, look: Look::Mark, ..Provided::new(title, when) }
}

/// The warmest first, because that is what most people want to know.
fn temperatures(weather: &WeatherDay) -> String {
    let degrees = |celsius: f64| {
        let whole = celsius.round() as i32;
        format!("{}{}°", if whole < 0 { "−" } else { "" }, whole.abs())
    };
    format!("{} / {}", degrees(weather.high), degrees(weather.low))
}

/// Such as `Light snow, 3 mm. Wind 5 m/s. Sun 09:18 to 15:13`.
fn words(weather: &WeatherDay, sun: SunDay, zone: &TimeZone) -> String {
    let fallen = if weather.sky.is_wet() { format!(", {} mm", weather.precipitation) } else { String::new() };
    format!("{}{fallen}. Wind {:.0} m/s. {}", weather.sky.words(), weather.wind.round(), sun_words(sun, zone))
}

fn sun_words(sun: SunDay, zone: &TimeZone) -> String {
    match sun {
        SunDay::Rises { .. } => format!("Sun {}", sun_hours(sun, zone).replace('–', " to ")),
        SunDay::StaysUp => "The sun does not set".into(),
        SunDay::StaysDown => "The sun stays below the horizon".into(),
    }
}

/// By the clocks of the place.
fn sun_hours(sun: SunDay, zone: &TimeZone) -> String {
    let SunDay::Rises { rise, set } = sun else { return String::new() };
    format!("{}–{}", zone.to_datetime(rise).strftime("%H:%M"), zone.to_datetime(set).strftime("%H:%M"))
}
