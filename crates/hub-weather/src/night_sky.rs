//! Calendars with what there is to see in the sky from a place, and whether it will be clear.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use hub_astronomy::{Kind, Place, SkyEvent};
use hub_calendar::{Answer, Asked, Provided, Provider};
use hub_protocol::{
    Audience,
    calendar::{Look, OptionKind, ProviderAbout, ProviderOption, When},
    weather::Forecast,
};
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date};
use serde_json::Value;
use uuid::Uuid;

use crate::{WeatherService, area::Area, calendar::PLACE};

const PLANETS: &str = "planets";
const METEORS: &str = "meteors";
const SUN: &str = "sun";

/// Something can go on all night, but nobody stays up for all of it.
const AROUND_BEST: SignedDuration = SignedDuration::from_mins(90);
/// Months of places. The oldest answers are worked out again after that, which takes a moment.
const MOST_MONTHS: usize = 500;

/// Whose sky, and the first day of a month.
type Month = (Area, String, Date);

pub struct NightSky {
    weather: WeatherService,
    known: Arc<Mutex<HashMap<Month, Arc<[SkyEvent]>>>>,
}

impl NightSky {
    pub fn new(weather: WeatherService) -> Self {
        Self { weather, known: Arc::default() }
    }

    /// Everything that is best seen in a month. The heavens keep their word, so it is worked out only once.
    async fn month(&self, first: Date, place: &Place) -> Result<Arc<[SkyEvent]>, String> {
        let zone = place.zone.iana_name().unwrap_or("UTC").to_owned();
        let key = (Area::around(place.latitude, place.longitude), zone, first);
        if let Some(found) = self.known.lock().unwrap().get(&key) {
            return Ok(found.clone());
        }
        let (place, known) = (place.clone(), self.known.clone());
        let work = tokio::task::spawn_blocking(move || {
            let found: Arc<[SkyEvent]> = hub_astronomy::between(first, first.saturating_add(1.month()), &place).into();
            let mut known = known.lock().unwrap();
            if known.len() >= MOST_MONTHS {
                known.clear();
            }
            known.insert(key, found.clone());
            found
        });
        work.await.map_err(|_| "Couldn't calculate the night sky".into())
    }
}

impl Provider for NightSky {
    fn id(&self) -> &'static str {
        "sky"
    }

    fn about(&self, _: Uuid) -> Answer<'_, Vec<ProviderAbout>> {
        let option = |id: &str, name: &str, about: &str, kind| ProviderOption {
            id: id.into(),
            name: name.into(),
            about: about.into(),
            kind,
        };
        let on = || OptionKind::Switch { default: true };
        let options = vec![
            option(PLACE, "Location", "", OptionKind::Place { any: "Home".into() }),
            option(METEORS, "Meteor showers", "", on()),
            option(PLANETS, "Moon and planets", "Conjunctions, oppositions and supermoons", on()),
            option(SUN, "Seasons", "Solstices, equinoxes, midnight sun and polar night", on()),
        ];
        let about = ProviderAbout {
            id: "sky".into(),
            name: "Night sky".into(),
            about: "Eclipses, meteor showers and planets visible from your home".into(),
            icon: "🔭".into(),
            options,
            offer: Some(Audience::Home),
            to_add: None,
        };
        Box::pin(async move { Ok(vec![about]) })
    }

    fn days<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Provided>> {
        Box::pin(async move {
            let location = self.weather.place_of(&asked.options).await?;
            let zone = self.weather.zone(location.latitude, location.longitude).await;
            let place = Place { latitude: location.latitude, longitude: location.longitude, zone };
            let wants = |id| asked.options.get(id).and_then(Value::as_bool).unwrap_or(true);
            let (planets, meteors, sun) = (wants(PLANETS), wants(METEORS), wants(SUN));
            let is_wanted = |event: &&SkyEvent| match event.kind {
                Kind::Eclipse => true,
                Kind::Meteors => meteors,
                Kind::Planets | Kind::Moon => planets,
                Kind::Sun => sun,
            };

            // One that is best seen on another day can still begin or end on these.
            let (from, last) = (asked.from.saturating_sub(1.day()), asked.to);
            let mut found: Vec<SkyEvent> = Vec::new();
            for month in from.first_of_month().series(1.month()).take_while(|month| *month <= last) {
                let month = self.month(month, &place).await?;
                let days = month.iter().filter(|event| (from..=last).contains(&place.day(event.best)));
                found.extend(days.filter(is_wanted).cloned());
            }
            if found.is_empty() {
                return Ok(vec![]);
            }
            let now = Timestamp::now();
            // Without a forecast there is still everything else.
            let forecast = self.weather.at(place.latitude, place.longitude).await;
            let clear = |event: &SkyEvent| clear(forecast.as_ref()?, event, &place, now);
            Ok(found.iter().map(|event| provided(event, clear(event), &place)).collect())
        })
    }
}

fn provided(event: &SkyEvent, clear: Option<String>, place: &Place) -> Provided {
    let (day, zone) = (place.day(event.best), &place.zone);
    let (look, when) = if event.is_big {
        // An eclipse is over soon, and every minute counts.
        let is_short = event.kind == Kind::Eclipse;
        let from = if is_short { event.from } else { event.from.max(event.best - AROUND_BEST) };
        let until = if is_short { event.until } else { event.until.min(event.best + AROUND_BEST) };
        let (start, end) = (zone.to_datetime(from), zone.to_datetime(until));
        let time_zone = zone.iana_name().unwrap_or("UTC").into();
        (Look::Event, When::Times { start, end, time_zone, end_time_zone: None })
    } else {
        (Look::Mark, When::Days { first: day, last: day })
    };
    let hint = Some(event.hint.clone()).filter(|hint| !hint.is_empty());
    Provided {
        icon: Some(event.icon.into()),
        location: hint.into_iter().chain(clear).collect::<Vec<_>>().join(" · "),
        notes: event.words.clone(),
        sky: event.scene(place).map(Box::new),
        moment: event.moment,
        look,
        ..Provided::new(event.title.clone(), when)
    }
}

/// What the forecast says about looking up then. Nothing when it does not reach that far.
fn clear(forecast: &Forecast, event: &SkyEvent, place: &Place, now: Timestamp) -> Option<String> {
    if event.until < now || event.kind == Kind::Sun {
        return None;
    }
    let mut hours = forecast.hours.iter().filter(|hour| hour.from < event.until && hour.until() > event.from);
    Some(match forecast.at(event.best)?.clouds {
        ..0.35 => "Clear sky".into(),
        0.35..0.7 => "Partly cloudy".into(),
        _ => match hours.find(|hour| hour.clouds < 0.35 && hour.until() > now) {
            Some(hour) => {
                let from = place.zone.to_datetime(hour.from.max(event.from).max(now));
                format!("Cloudy, clear from {}", from.strftime("%H:%M"))
            }
            None => "Cloudy".into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use hub_protocol::weather::{Conditions, Sky, Strength, WeatherHour};
    use jiff::tz::TimeZone;

    use super::*;

    #[test]
    fn clouds_matter_when_it_happens() {
        let place = Place { latitude: 59.91, longitude: 10.75, zone: TimeZone::get("Europe/Oslo").unwrap() };
        let day = |day: &str| day.parse::<Date>().unwrap();
        let events = hub_astronomy::between(day("2027-04-15"), day("2027-04-16"), &place);
        let event = &events[0];
        let before = event.from - SignedDuration::from_hours(24);
        let forecast = |clouds: fn(i64) -> f64| {
            let hour = |ahead| WeatherHour {
                from: event.from + SignedDuration::from_hours(ahead),
                hours: 1,
                sky: Conditions { kind: Sky::Clear, strength: Strength::default(), showers: false, thunder: false },
                night: true,
                temperature: 2.,
                precipitation: 0.,
                chance: None,
                wind: 1.,
                gusts: None,
                wind_from: None,
                clouds: clouds(ahead),
                layers: None,
                humidity: None,
                uv: None,
                range: None,
            };
            let hours = (0..8).map(hour).collect();
            Forecast { hours, days: vec![], made_at: before, time_zone: "Europe/Oslo".into() }
        };
        let says = |clouds, now| clear(&forecast(clouds), event, &place, now);
        assert_eq!(says(|_| 0.1, before).as_deref(), Some("Clear sky"));
        assert_eq!(says(|_| 0.5, before).as_deref(), Some("Partly cloudy"));
        assert_eq!(says(|_| 0.9, before).as_deref(), Some("Cloudy"));
        assert_eq!(says(|hour| if hour < 2 { 1. } else { 0. }, before).as_deref(), Some("Cloudy, clear from 23:40"));
        // Nobody asks for the clouds of yesterday, or knows those of next month.
        assert_eq!(says(|_| 0.1, event.until + SignedDuration::from_hours(1)), None);
        assert_eq!(clear(&Forecast { hours: vec![], ..forecast(|_| 0.) }, event, &place, before), None);
    }
}
