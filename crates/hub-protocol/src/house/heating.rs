//! The temperature of a room: one target, and whatever heats the room reaches it. People set that up in the app, and an
//! automation does it.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Device, DeviceKind, HEATER};

/// What a room should be as long as nobody has said it, in °C.
pub const USUAL_TARGET: f64 = 20.;

impl Device {
    /// Whether it can say how warm a room is.
    pub fn measures_warmth(&self) -> bool {
        match self.kind {
            DeviceKind::Sensor => self.what.as_deref() == Some("temperature"),
            _ => self.kind == DeviceKind::Climate && self.what.is_none() && self.can("target"),
        }
    }

    /// Whether it can be a heater in a room. What is behind a plug, only people know. When they have said it, that counts
    /// instead of the plug.
    pub fn can_heat(&self) -> bool {
        if self.part_of.is_some() || (self.is_appliance() && self.what.is_some() && !self.is_heater()) {
            return false;
        }
        match self.kind {
            DeviceKind::Climate => self.what.is_none() && self.can("target"),
            // A lamp is none, and neither is something that people have to confirm.
            DeviceKind::Switch => self.can("on") && self.can("off") && !self.needs_care("on"),
            _ => false,
        }
    }

    /// Whether it is surely one.
    pub fn is_heater(&self) -> bool {
        match self.kind {
            DeviceKind::Climate => self.what.is_none() && self.can("target"),
            kind => kind == DeviceKind::Switch && self.what.as_deref() == Some(HEATER),
        }
    }
}

/// What keeps the temperature of a room.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomHeating {
    pub room: Uuid,
    /// It makes a thermostat in that room, which people use like any other.
    pub automation: Uuid,
    /// Left out if its code does more than what can be set here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetRoomHeating>,
}

/// What people choose for it, by the ids of the devices.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetRoomHeating {
    /// What measures the temperature. With several, it's the average. A thermostat that heats the room can do it, too.
    pub sensors: Vec<Uuid>,
    /// What heats the room, the best first. The others only help.
    pub heaters: Vec<Uuid>,
    /// The temperature in °C to begin with, until somebody sets another one at the thermostat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<f64>,
}
