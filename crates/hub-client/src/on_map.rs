//! What of the calendar is on the map.

use std::sync::Arc;

use hub_protocol::{
    FindPlaces, MapPlace,
    calendar::{AgendaRequest, Occurrence},
};
use jiff::{ToSpan, civil::Date};

use crate::{Error, Session, time_zone};

/// How many days ahead events are on the map.
const AHEAD: i32 = 30;
/// So many at one place are enough. Every Tuesday in the same hall is one place, and nobody wants to read all of them.
const AT_ONE_PLACE: usize = 5;
const PLACES: usize = 60;

/// Events at one place.
#[derive(Debug, Clone, PartialEq)]
pub struct EventsThere {
    pub place: MapPlace,
    pub events: Arc<[Occurrence]>,
}

impl Session {
    /// The next events with a location that is on the map. Those at the same place are together. `home` is its latitude
    /// and longitude, around which the hub looks for places that nobody has saved.
    pub async fn events_on_map(&self, today: Date, home: Option<(f64, f64)>) -> Result<Vec<EventsThere>, Error> {
        let (from, to) = (today, today.saturating_add(AHEAD.days()));
        let request = AgendaRequest { from, to, time_zone: time_zone(), calendars: Vec::new() };
        let mut all = by_location(self.agenda(&request).await?.occurrences);
        all.truncate(PLACES);
        let saved = self.saved_places().await?;
        let known = |words: &str| Some(saved.iter().find(|saved| saved.place.is_meant_by(words))?.place.on_map());
        let mut there: Vec<(Option<MapPlace>, String, Vec<Occurrence>)> =
            all.into_iter().map(|(words, events)| (known(&words), words, events)).collect();
        let unknown: Vec<String> =
            there.iter().filter(|(place, ..)| place.is_none()).map(|(_, words, _)| words.clone()).collect();
        if let Some((latitude, longitude)) = home.filter(|_| !unknown.is_empty()) {
            let found = self.find_places(&FindPlaces { places: unknown, latitude, longitude }).await?;
            let missing = there.iter_mut().filter(|(place, ..)| place.is_none());
            missing.zip(found).for_each(|((place, ..), found)| *place = found);
        }
        let there = there
            .into_iter()
            .filter_map(|(place, _, events)| Some(EventsThere { place: place?, events: events.into() }));
        Ok(there.collect())
    }
}

fn by_location(occurrences: Vec<Occurrence>) -> Vec<(String, Vec<Occurrence>)> {
    let mut all: Vec<(String, Vec<Occurrence>)> = Vec::new();
    for occurrence in occurrences {
        let words = occurrence.location.trim();
        if words.is_empty() {
            continue;
        }
        match all.iter_mut().find(|(other, _)| other.eq_ignore_ascii_case(words)) {
            Some((_, events)) if events.len() < AT_ONE_PLACE => events.push(occurrence),
            Some(_) => {}
            None => all.push((words.to_owned(), vec![occurrence])),
        }
    }
    all
}
