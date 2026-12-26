//! The places whose weather somebody follows, with what has to happen so that one more is there, or one less.

use futures::future::{join_all, try_join};
use hub_protocol::{
    Audience, Location, PlaceShown, SavedPlace, ShowPlace, ShownIn,
    calendar::{Calendar, CalendarContent, CalendarDetails, NewCalendar},
    weather::Forecast,
};
use serde_json::json;
use uuid::Uuid;

use crate::{Error, Session};

/// Who provides the calendars with the weather.
const WEATHER: &str = "weather";

/// Somewhere with weather.
#[derive(Debug, Clone)]
pub struct WeatherPlace {
    pub name: String,
    /// None for home, which can move.
    pub place: Option<Location>,
    /// If somebody added it to their list.
    pub saved: Option<SavedPlace>,
    /// Those with the weather there.
    pub calendars: Vec<Calendar>,
    pub forecast: Option<Forecast>,
}

/// What it takes to have a place back.
#[derive(Debug, Clone)]
pub struct WeatherPlaceGone {
    saved: Option<(Uuid, ShownIn)>,
    calendars: Vec<NewCalendar>,
}

impl WeatherPlace {
    fn home() -> Self {
        Self { name: "Home".into(), place: None, saved: None, calendars: vec![], forecast: None }
    }

    /// Somewhere that nobody has saved.
    pub fn somewhere(place: Location, forecast: Option<Forecast>) -> Self {
        Self { name: short(&place), place: Some(place), forecast, ..Self::home() }
    }

    /// `None` is home.
    pub fn is_at(&self, place: Option<&Location>) -> bool {
        is_same_place(self.place.as_ref(), place)
    }

    /// Who can see that it is in the list. None as long as nobody added it.
    pub fn seen_by(&self) -> Option<Audience> {
        let saved = self.saved.as_ref().map(|saved| saved.audience);
        let saved = saved.or_else(|| Some(self.calendars.first()?.audience));
        saved.or(self.place.is_none().then_some(Audience::Home))
    }

    /// Whether it stays in the list when somebody has seen enough of it.
    pub fn is_kept(&self) -> bool {
        self.saved.is_some() || !self.calendars.is_empty()
    }
}

/// `None` is home.
pub fn is_same_place(one: Option<&Location>, other: Option<&Location>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => (one.latitude, one.longitude) == (other.latitude, other.longitude),
        (None, None) => true,
        _ => false,
    }
}

/// `Tromsø` of `Tromsø, Troms, Norway`, and `Storgata 12` of `Storgata 12, 0155 Oslo, Norway`.
fn short(place: &Location) -> String {
    let is_words = |part: &&str| part.chars().any(char::is_alphabetic);
    place.address.split(", ").find(is_words).unwrap_or(&place.address).to_owned()
}

/// Home, the saved places and all others with a calendar.
fn together(saved: Vec<SavedPlace>, calendars: Vec<Calendar>) -> Vec<WeatherPlace> {
    let mut all = vec![WeatherPlace::home()];
    all.extend(saved.into_iter().map(|saved| WeatherPlace {
        name: saved.place.name.clone(),
        place: Some(saved.place.location()),
        saved: Some(saved),
        ..WeatherPlace::home()
    }));
    for calendar in calendars {
        let CalendarContent::Provided { by, options } = &calendar.details.content else { continue };
        if by != WEATHER {
            continue;
        }
        let place = options.get("place").and_then(|place| serde_json::from_value::<Location>(place.clone()).ok());
        // Two calendars can be about the same place, such as one for the family and one with the sun.
        match (all.iter_mut().find(|one| one.is_at(place.as_ref())), place) {
            (Some(one), _) => one.calendars.push(calendar),
            (None, Some(place)) => {
                all.push(WeatherPlace { calendars: vec![calendar], ..WeatherPlace::somewhere(place, None) });
            }
            // Home is always there.
            (None, None) => {}
        }
    }
    all
}

impl Session {
    /// The saved places that whoever is signed in sees in the world clock, or in Weather.
    pub async fn places_in(&self, what: ShownIn) -> Result<Vec<SavedPlace>, Error> {
        let mut all = self.saved_places().await?;
        all.retain(|saved| saved.shown_in.has(what));
        Ok(all)
    }

    /// Shows somewhere on Earth there as well.
    pub async fn show_in(&self, place: Location, what: ShownIn) -> Result<PlaceShown, Error> {
        self.show_location(&ShowPlace { place, shown_in: what }).await
    }

    /// Takes that back, as if nobody had done it.
    pub async fn undo_show_in(&self, shown: PlaceShown, what: ShownIn) -> Result<(), Error> {
        let place = shown.place;
        match shown.is_new {
            true => self.remove_place(place.id).await,
            false => self.show_place(place.id, place.shown_in.without(what)).await,
        }
    }

    /// Home, the places that somebody follows, and all others with a weather calendar, each with its forecast.
    pub async fn weather_places(&self) -> Result<Vec<WeatherPlace>, Error> {
        let (saved, calendars) = try_join(self.places_in(ShownIn::WEATHER), self.calendars()).await?;
        let mut all = together(saved, calendars);
        let ask = |one: &WeatherPlace| self.forecast(one.place.as_ref().map(|at| (at.latitude, at.longitude)));
        let forecasts = join_all(all.iter().map(ask)).await;
        for (one, forecast) in all.iter_mut().zip(forecasts) {
            one.forecast = forecast?;
        }
        Ok(all)
    }

    /// Puts the weather there into the calendar.
    pub async fn add_weather_calendar(&self, there: &WeatherPlace, audience: Audience) -> Result<Calendar, Error> {
        let details = CalendarDetails {
            name: if there.place.is_some() { format!("Weather in {}", there.name) } else { "Weather".into() },
            description: String::new(),
            color: "#2F7FE0".into(),
            icon: Some("🌤".into()),
            people: vec![],
            content: CalendarContent::Provided {
                by: WEATHER.into(),
                options: there.place.as_ref().map_or_else(|| json!({}), |place| json!({ "place": place })),
            },
        };
        self.add_calendar(&NewCalendar { audience, details }).await
    }

    /// Takes a place out of the weather, and its calendars along with it. On the map it stays.
    pub async fn remove_weather_place(&self, there: &WeatherPlace) -> Result<WeatherPlaceGone, Error> {
        let saved = there.saved.as_ref().map(|saved| (saved.id, saved.shown_in));
        if let Some((id, shown_in)) = saved {
            self.show_place(id, shown_in.without(ShownIn::WEATHER)).await?;
        }
        let mut calendars = Vec::new();
        for calendar in &there.calendars {
            self.delete_calendar(calendar.id).await?;
            calendars.push(NewCalendar { audience: calendar.audience, details: calendar.details.clone() });
        }
        Ok(WeatherPlaceGone { saved, calendars })
    }

    pub async fn bring_back_weather_place(&self, gone: WeatherPlaceGone) -> Result<(), Error> {
        if let Some((id, shown_in)) = gone.saved {
            self.show_place(id, shown_in).await?;
        }
        for calendar in &gone.calendars {
            self.add_calendar(calendar).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(address: &str, latitude: f64) -> Location {
        Location { address: address.into(), latitude, longitude: 10., country: None }
    }

    #[test]
    fn a_place_goes_by_the_words_that_people_use() {
        assert_eq!(short(&at("Tromsø, Troms, Norway", 69.)), "Tromsø");
        assert_eq!(short(&at("Storgata 12, 0155 Oslo, Norway", 59.)), "Storgata 12");
        assert_eq!(short(&at("12, 0155 Oslo", 59.)), "0155 Oslo");
        assert_eq!(short(&at("12", 59.)), "12");
    }

    #[test]
    fn home_is_only_the_same_as_home() {
        let (cabin, same) = (at("Cabin", 60.), at("Fjellveien 3, Geilo", 60.));
        assert!(is_same_place(None, None));
        assert!(!is_same_place(None, Some(&cabin)));
        assert!(is_same_place(Some(&same), Some(&cabin)), "the words don't matter");
        assert!(!is_same_place(Some(&at("Cabin", 61.)), Some(&cabin)));
        assert!(!WeatherPlace::somewhere(cabin, None).is_kept());
    }
}
