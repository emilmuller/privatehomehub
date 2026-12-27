use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Audience;

/// Somewhere on Earth, with the words people use for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    /// On one line, such as `Storgata 12, 0155 Oslo, Norway`.
    pub address: String,
    pub latitude: f64,
    pub longitude: f64,
    /// Two capital letters (ISO 3166-1), when known.
    pub country: Option<String>,
}

impl Location {
    pub fn is_on_earth(&self) -> bool {
        (-90.0..=90.0).contains(&self.latitude) && (-180.0..=180.0).contains(&self.longitude)
    }

    /// What people call the town in the address, such as `Jaipur` in `Jaipur, Rajasthan, India`. Streets, numbers and
    /// codes say little about a place far away.
    pub fn town(&self) -> String {
        let parts: Vec<&str> = self.address.split(',').map(str::trim).filter(|part| !part.is_empty()).collect();
        let is_name = |part: &&&str| !part.chars().any(|letter| letter.is_ascii_digit());
        // The last one is the country, unless there is nothing else.
        let towns = &parts[..parts.len().saturating_sub(1).max(1).min(parts.len())];
        if let Some(town) = towns.iter().find(is_name) {
            return (*town).to_owned();
        }
        // Such as `0155 Oslo`.
        let words = towns.last().map_or("", |part| part).split_whitespace();
        let words: Vec<&str> = words.filter(|word| !word.chars().any(|letter| letter.is_ascii_digit())).collect();
        if words.is_empty() { self.address.trim().to_owned() } else { words.join(" ") }
    }
}

/// What the hub knows about the weather where the home is.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Outside {
    /// Whether the owner lets the hub ask a weather service.
    pub allowed: bool,
    pub weather: Option<Weather>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Weather {
    /// In degrees Celsius.
    pub temperature: f64,
    /// How much of the sky is covered, from 0 to 1.
    pub clouds: f64,
    /// From 0 to 1, where 1 is as heavy as it gets.
    pub rain: f64,
    /// From 0 to 1, where 1 is as heavy as it gets.
    pub snow: f64,
    pub fog: bool,
    pub thunder: bool,
    /// When the weather service knows.
    pub snow_on_ground: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AllowWeather {
    pub allowed: bool,
}

/// Whether the hub starts whenever its computer does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartByItself {
    pub on: bool,
    /// Only an administrator of that computer can change it, on the computer itself.
    #[serde(default)]
    pub needs_administrator: bool,
}

/// Another name for the whole hub.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewHubName {
    pub name: String,
}

/// Something on the map: an address, a street, a town or a business.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapPlace {
    pub name: String,
    /// Such as "Japanese restaurant". Empty for an address.
    #[serde(default)]
    pub kind: String,
    /// Where it is, in words. It does not repeat the name.
    #[serde(default)]
    pub address: String,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
}

impl MapPlace {
    /// One of which nothing but its name is known.
    pub fn new(name: impl Into<String>, latitude: f64, longitude: f64) -> Self {
        Self {
            name: name.into(),
            kind: String::new(),
            address: String::new(),
            latitude,
            longitude,
            phone: None,
            website: None,
        }
    }
}

/// A place that somebody wants to find again, such as the school or the cabin. The AI knows them too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedPlace {
    pub id: Uuid,
    pub audience: Audience,
    #[serde(flatten)]
    pub place: NewPlace,
    /// For whoever asks. Everyone chooses this for themselves, also for the places of everyone at home.
    #[serde(default)]
    pub shown_in: ShownIn,
    /// Such as `Asia/Kolkata`. Only of one in the world clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

/// Where somebody sees a saved place besides the map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShownIn {
    /// Its time and daylight, next to the hours of their calendar.
    pub clock: bool,
    /// The list of the Weather app.
    pub weather: bool,
}

impl ShownIn {
    pub const CLOCK: Self = Self { clock: true, weather: false };
    pub const WEATHER: Self = Self { clock: false, weather: true };

    pub fn and(self, other: Self) -> Self {
        Self { clock: self.clock || other.clock, weather: self.weather || other.weather }
    }

    pub fn without(self, other: Self) -> Self {
        Self { clock: self.clock && !other.clock, weather: self.weather && !other.weather }
    }

    pub fn has(self, other: Self) -> bool {
        self.and(other) == self
    }
}

/// More do not fit next to the hours of a calendar.
pub const MOST_CLOCKS: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewPlace {
    pub name: String,
    #[serde(default)]
    pub address: String,
    pub latitude: f64,
    pub longitude: f64,
    /// One emoji. Without one, it has the one that fits its name.
    #[serde(default)]
    pub icon: Option<String>,
    /// Two letters, such as `IN`, if somebody found the place by its address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

impl NewPlace {
    /// As something on the map.
    pub fn on_map(&self) -> MapPlace {
        MapPlace { address: self.address.clone(), ..MapPlace::new(&*self.name, self.latitude, self.longitude) }
    }

    /// Whether somebody who writes these words as the location of something means this place: "the Sports Hall", or
    /// "Sports Hall, door 2".
    pub fn is_meant_by(&self, words: &str) -> bool {
        let (name, words) = (self.name.trim().to_lowercase(), words.to_lowercase());
        let ends = |rest: &str| !rest.ends_with(char::is_alphanumeric);
        let begins = |rest: &str| !rest.starts_with(char::is_alphanumeric);
        !name.is_empty()
            && (words.strip_suffix(&name).is_some_and(ends) || words.strip_prefix(&name).is_some_and(begins))
    }
}

/// What people can change about a place that is saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangePlace {
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
}

impl NewPlace {
    pub fn is_at(&self, location: &Location) -> bool {
        let is_close = |one: f64, other: f64| (one - other).abs() < A_FEW_STEPS;
        is_close(self.latitude, location.latitude) && is_close(self.longitude, location.longitude)
    }

    pub fn location(&self) -> Location {
        let Self { address, latitude, longitude, country, .. } = self.clone();
        Location { address, latitude, longitude, country }
    }
}

/// In degrees. A town that somebody searches for twice is at the same spot to the last digit or so.
const A_FEW_STEPS: f64 = 0.0002;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavePlace {
    pub audience: Audience,
    #[serde(flatten)]
    pub place: NewPlace,
}

/// A place that somebody wants to see somewhere besides the map. If it is not a saved one yet, it becomes one that only
/// they can see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowPlace {
    pub place: Location,
    /// Where it is shown already, it stays.
    pub shown_in: ShownIn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaceShown {
    pub place: SavedPlace,
    /// Whether it was saved just now.
    pub is_new: bool,
}

/// What people wrote as the place of something, to find it on the map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindPlaces {
    pub places: Vec<String>,
    /// Around here, if nothing else is said.
    pub latitude: f64,
    pub longitude: f64,
}

/// Photos that were taken close to each other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotosThere {
    pub latitude: f64,
    pub longitude: f64,
    pub count: u32,
    /// The newest of them.
    pub photo: Uuid,
    /// Where all of them are.
    pub area: MapArea,
}

/// A part of the map, in degrees, and how large a group of photos may be.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MapArea {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
    /// In degrees of longitude.
    #[serde(default)]
    pub apart: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_town() {
        let town =
            |address: &str| Location { address: address.into(), latitude: 0., longitude: 0., country: None }.town();
        assert_eq!(town("Jaipur, Rajasthan, India"), "Jaipur");
        assert_eq!(town("Storgata 12, 0155 Oslo, Norway"), "Oslo");
        assert_eq!(town("Singapore"), "Singapore");
        assert_eq!(town("26.92, 75.79"), "26.92, 75.79");
        assert_eq!(town(""), "");
    }

    #[test]
    fn events_are_at_saved_places() {
        let is_meant = |name: &str, words: &str| {
            let (name, address) = (name.to_owned(), String::new());
            NewPlace { name, address, latitude: 0., longitude: 0., icon: None, country: None }.is_meant_by(words)
        };
        assert!(is_meant("Sports Hall", "the sports hall"));
        assert!(is_meant("Sports Hall", "Sports Hall, door 2"));
        assert!(is_meant("Rose's place", "Rose's place"));
        assert!(!is_meant("Hall", "Shall"));
        assert!(!is_meant("Bar", "Barcelona"));
    }
}
