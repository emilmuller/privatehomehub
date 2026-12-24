use serde::{Deserialize, Serialize};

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

/// Whether the hub starts whenever its user signs in to the computer it runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartByItself {
    pub on: bool,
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
