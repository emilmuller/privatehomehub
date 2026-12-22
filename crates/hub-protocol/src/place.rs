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

/// Another name for the whole hub.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewHubName {
    pub name: String,
}
