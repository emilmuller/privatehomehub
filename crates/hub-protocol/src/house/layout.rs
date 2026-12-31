//! The floors of the home and the rooms on them, which everything that is about a place at home can refer to.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The tables with them in the home database, and with that the topics that say that something is different. Their names
/// are in `entities`.
pub const ROOMS: &str = "house_rooms";
pub const FLOORS: &str = "house_floors";

/// What they are called in `entities`.
pub const ROOM: &str = "room";
pub const FLOOR: &str = "floor";

/// All floors and rooms, whether there are devices in them or not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// From the lowest to the highest. Not every home says which ones it has.
    pub floors: Vec<Floor>,
    /// Those of the lowest floor first, in the order that people have chosen, and at the end those that are on none.
    pub rooms: Vec<Room>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Floor {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    pub id: Uuid,
    /// Only one on each floor is called like this.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<Uuid>,
}

impl Layout {
    pub fn floor(&self, id: Uuid) -> Option<&Floor> {
        self.floors.iter().find(|floor| floor.id == id)
    }

    pub fn room(&self, id: Uuid) -> Option<&Room> {
        self.rooms.iter().find(|room| room.id == id)
    }

    /// Those on this floor, or on none, in their order.
    pub fn on(&self, floor: Option<Uuid>) -> impl Iterator<Item = &Room> {
        self.rooms.iter().filter(move |room| room.floor == floor)
    }

    /// Its name, with the floor if there are others with the same name.
    pub fn full_name(&self, room: &Room) -> String {
        let is_shared = self.rooms.iter().any(|other| other.id != room.id && is_same(&other.name, &room.name));
        match room.floor.and_then(|id| self.floor(id)) {
            Some(floor) if is_shared => format!("{}, {}", room.name, floor.name),
            _ => room.name.clone(),
        }
    }
}

/// Whether people mean the same with two names.
pub fn is_same(one: &str, other: &str) -> bool {
    one.trim().to_lowercase() == other.trim().to_lowercase()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewRoom {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor: Option<Uuid>,
}

/// What is left out stays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeRoom {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `Some(None)` takes it off its floor.
    #[serde(deserialize_with = "crate::given", skip_serializing_if = "Option::is_none")]
    pub floor: Option<Option<Uuid>>,
    /// How many of the other rooms on its floor are before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewFloor {
    pub name: String,
    /// How many of the others are below it. Without this, it is the highest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<usize>,
}

/// What is left out stays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeFloor {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How many of the others are below it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<usize>,
}
