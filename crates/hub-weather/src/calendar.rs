//! Weather calendars. People can have any number of them, each for a place.

use hub_calendar::{Answer, Asked, Provided, Provider, Viewer};
use hub_dates::sun_on;
use hub_protocol::{
    Location,
    calendar::{Look, OptionKind, ProviderAbout, ProviderOption, When},
    weather::{SunDay, WeatherDay},
};
use hub_words::Region;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use serde_json::{Map, Value};

use crate::WeatherService;

pub(crate) const PLACE: &str = "place";
const SUN: &str = "sun";
const FROM: &str = "from";
const UNTIL: &str = "until";

impl Provider for WeatherService {
    fn id(&self) -> &'static str {
        "weather"
    }

    fn about(&self, _: Viewer) -> Answer<'_, Vec<ProviderAbout>> {
        let option = |id: &str, name: &str, about: &str, kind| ProviderOption {
            id: id.into(),
            name: name.into(),
            about: about.into(),
            kind,
        };
        let options = vec![
            option(PLACE, "Location", "Such as a vacation destination", OptionKind::Place { any: "Home".into() }),
            option(FROM, "From", "Only show the forecast from this day", OptionKind::Day),
            option(UNTIL, "Until", "Only show the forecast until this day", OptionKind::Day),
            option(
                SUN,
                "Sunrise and sunset",
                "For every day, including days without a forecast",
                OptionKind::Switch { default: false },
            ),
        ];
        let about = ProviderAbout {
            id: "weather".into(),
            name: "Weather".into(),
            about: "The nine-day forecast from Yr".into(),
            icon: "🌤".into(),
            options,
            offer: None,
            to_add: None,
        };
        Box::pin(async move { Ok(vec![about]) })
    }

    fn days<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Provided>> {
        Box::pin(async move {
            let place = self.place_of(&asked.options).await?;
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
                    "Yr isn't responding right now. The hub will try again".into()
                } else {
                    "Weather is turned off. An administrator can turn it on under Settings, Your home".into()
                });
            }
            let zone = self.zone(place.latitude, place.longitude).await;
            let (mut found, region) = (Vec::new(), &asked.region);
            for day in from.series(1.day()).take_while(|day| *day < to) {
                let sun = sun_on(day, &zone, place.latitude, place.longitude);
                if let Some(weather) = forecast.as_ref().and_then(|forecast| forecast.day(day)) {
                    found.push(mark(
                        day,
                        weather.sky.emoji(sun == SunDay::StaysDown),
                        temperatures(weather, region),
                        words(weather, sun, &zone, region),
                    ));
                }
                if wants_sun {
                    let (icon, title) = match sun {
                        SunDay::Rises { .. } => ("🌅", sun_hours(sun, &zone, region)),
                        SunDay::StaysUp => ("☀", "All day".into()),
                        SunDay::StaysDown => ("🌌", "No sun".into()),
                    };
                    found.push(mark(day, icon, title, sun_words(sun, &zone, region)));
                }
            }
            Ok(found)
        })
    }
}

impl WeatherService {
    /// The place that somebody chose for a calendar, or else home.
    pub(crate) async fn place_of(&self, options: &Map<String, Value>) -> Result<Location, String> {
        let chosen = options.get(PLACE).and_then(|place| serde_json::from_value::<Location>(place.clone()).ok());
        if let Some(place) = chosen.filter(Location::is_on_earth) {
            return Ok(place);
        }
        let home = self.0.home.location().await.map_err(|_| "The hub can't look up your home's location".to_owned())?;
        home.ok_or("Your home's location isn't set. An administrator can set it under Settings, Your home".into())
    }
}

fn mark(day: Date, icon: &str, title: String, words: String) -> Provided {
    let when = When::Days { first: day, last: day };
    Provided { icon: Some(icon.into()), location: words, look: Look::Mark, ..Provided::new(title, when) }
}

/// The warmest first, because that is what most people want to know.
fn temperatures(weather: &WeatherDay, region: &Region) -> String {
    format!("{} / {}", region.temperature(weather.high), region.temperature(weather.low))
}

/// Such as `Light snow, 3 mm. Wind 5 m/s. Sun 09:18 to 15:13`.
fn words(weather: &WeatherDay, sun: SunDay, zone: &TimeZone, region: &Region) -> String {
    let rain = if weather.sky.is_wet() { format!(", {}", region.rain(weather.precipitation)) } else { String::new() };
    let wind = region.wind(weather.wind, None);
    format!("{}{rain}. Wind {wind}. {}", weather.sky.words(), sun_words(sun, zone, region))
}

fn sun_words(sun: SunDay, zone: &TimeZone, region: &Region) -> String {
    match sun {
        SunDay::Rises { .. } => format!("Sun {}", sun_hours(sun, zone, region).replace('–', " to ")),
        SunDay::StaysUp => "Midnight sun".into(),
        SunDay::StaysDown => "Polar night".into(),
    }
}

/// By the clocks of the place.
fn sun_hours(sun: SunDay, zone: &TimeZone, region: &Region) -> String {
    let SunDay::Rises { rise, set } = sun else { return String::new() };
    let time = |at| region.time(zone.to_datetime(at).time());
    format!("{}–{}", time(rise), time(set))
}
