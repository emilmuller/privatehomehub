//! The way to a place, in the map app that somebody uses for that.

use hub_map::Spot;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapApp {
    #[default]
    Google,
    Apple,
    Waze,
}

impl MapApp {
    pub const ALL: [Self; 3] = [Self::Google, Self::Apple, Self::Waze];

    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google Maps",
            Self::Apple => "Apple Maps",
            Self::Waze => "Waze",
        }
    }

    /// Opens the app, or its website where there is none. It learns the place and nothing else: not what the family calls
    /// it, and not where they live. The app knows by itself where somebody is.
    pub fn directions(self, to: Spot) -> String {
        let (latitude, longitude) = (to.latitude, to.longitude);
        match self {
            Self::Google => {
                format!("https://www.google.com/maps/dir/?api=1&destination={latitude:.6}%2C{longitude:.6}")
            }
            Self::Apple => format!("https://maps.apple.com/directions?destination={latitude:.6},{longitude:.6}"),
            Self::Waze => format!("https://waze.com/ul?ll={latitude:.6},{longitude:.6}&navigate=yes"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_has_the_place_and_nothing_else() {
        let there = Spot { latitude: 59.9138688, longitude: -0.00000012 };
        assert_eq!(
            MapApp::Google.directions(there),
            "https://www.google.com/maps/dir/?api=1&destination=59.913869%2C-0.000000"
        );
        assert_eq!(
            MapApp::Apple.directions(there),
            "https://maps.apple.com/directions?destination=59.913869,-0.000000"
        );
        assert_eq!(MapApp::Waze.directions(there), "https://waze.com/ul?ll=59.913869,-0.000000&navigate=yes");
    }
}
