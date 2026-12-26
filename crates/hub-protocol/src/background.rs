//! What somebody sees behind Home, when they sign in, and on the desktop if they want it there. It never changes the
//! colors of the app.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// What changes when somebody chose another one.
pub const BACKGROUND: &str = "background";

/// One choice for one person, on all their devices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Background {
    /// One of the best photos that the household shares, and another one every day. Until there are any, it is the earth.
    #[default]
    PhotoOfTheDay,
    /// A photo in the hub, which can be a private one.
    Photo(Uuid),
    Scene(Scene),
}

/// A place that the apps draw, with something in it that moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scene {
    Moon,
    Mars,
    NorthernLights,
    SnowyChurch,
    WinterForest,
    CherryBlossoms,
    Lofoten,
    BeechForest,
    Udaipur,
    /// Also stands in for a scene that only later apps know.
    #[serde(other)]
    Earth,
}

impl Scene {
    /// In the order in which people see them.
    pub const ALL: [Self; 10] = [
        Self::Earth,
        Self::SnowyChurch,
        Self::NorthernLights,
        Self::WinterForest,
        Self::Lofoten,
        Self::Udaipur,
        Self::CherryBlossoms,
        Self::BeechForest,
        Self::Moon,
        Self::Mars,
    ];

    /// What it is called in a file, in the database, and by the assistant.
    pub fn id(self) -> &'static str {
        match self {
            Self::Earth => "earth",
            Self::Moon => "moon",
            Self::Mars => "mars",
            Self::NorthernLights => "northern-lights",
            Self::SnowyChurch => "snowy-church",
            Self::WinterForest => "winter-forest",
            Self::CherryBlossoms => "cherry-blossoms",
            Self::Lofoten => "lofoten",
            Self::BeechForest => "beech-forest",
            Self::Udaipur => "udaipur",
        }
    }

    pub fn named(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scene| scene.id() == id)
    }

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Earth => "Earth",
            Self::Moon => "Moon",
            Self::Mars => "Mars",
            Self::NorthernLights => "Northern lights",
            Self::SnowyChurch => "Snowy church",
            Self::WinterForest => "Winter forest",
            Self::CherryBlossoms => "Cherry blossoms",
            Self::Lofoten => "Lofoten",
            Self::BeechForest => "Beech forest",
            Self::Udaipur => "Udaipur",
        }
    }

    /// What there is to see, in a few words.
    pub fn about(self) -> &'static str {
        match self {
            Self::Earth => "The earth from space, as it looks right now",
            Self::Moon => "Craters in low sunlight",
            Self::Mars => "Red dust and old volcanoes",
            Self::NorthernLights => "A winter night in Iceland",
            Self::SnowyChurch => "Falling snow in the mountains",
            Self::WinterForest => "Snow and drifting clouds at dusk",
            Self::CherryBlossoms => "Low sun through moving branches",
            Self::Lofoten => "A fishing village in Norway",
            Self::BeechForest => "Autumn leaves and morning mist",
            Self::Udaipur => "The City Palace by the lake at night",
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_str, to_string};

    use super::*;

    #[test]
    fn a_scene_is_called_the_same_everywhere() {
        for scene in Scene::ALL {
            assert_eq!(to_string(&scene).unwrap(), format!("{:?}", scene.id()));
            assert_eq!(from_str::<Scene>(&format!("{:?}", scene.id())).unwrap(), scene);
            assert_eq!(Scene::named(scene.id()), Some(scene));
        }
    }

    #[test]
    fn an_older_app_shows_the_earth_for_what_it_does_not_know() {
        let background: Background = from_str(r#"{ "kind": "scene", "id": "atlantis" }"#).unwrap();
        assert_eq!(background, Background::Scene(Scene::Earth));
        assert_eq!(to_string(&Background::PhotoOfTheDay).unwrap(), r#"{"kind":"photo_of_the_day"}"#);
    }
}
