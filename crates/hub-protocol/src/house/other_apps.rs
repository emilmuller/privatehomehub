//! Other apps that use what is in the hub, such as Apple Home, Google Home and Alexa. For them the hub is one Matter device
//! that everything belongs to.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Device, DeviceKind, adding::Invitation};

/// The topic of [`OtherApps`].
pub const OTHER_APPS: &str = "house/other-apps";

/// How it stands.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OtherApps {
    pub is_on: bool,
    /// Those that were added, in the order in which they came.
    pub apps: Vec<OtherApp>,
    /// As long as one can be added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invitation: Option<Invitation>,
    /// The devices that they see.
    pub devices: Vec<Uuid>,
    /// Why others can't find the hub right now, in words for people.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The home in another app, such as the one that somebody has in Apple Home.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OtherApp {
    /// For [`ChangeOtherApps::remove`].
    pub number: u8,
    /// The number of whoever made it.
    pub vendor: u16,
    /// What somebody called the home there, if the app says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
}

impl OtherApp {
    /// What people call it. Nothing if nobody knows that number.
    pub fn name(&self) -> Option<&'static str> {
        /// By the numbers that the makers have in Matter.
        const KNOWN: [(u16, &str); 9] = [
            (0x1349, "Apple Home"),
            (0x1384, "Apple Keychain"),
            (0x6006, "Google Home"),
            (0x1217, "Amazon Alexa"),
            (0x10E1, "Samsung SmartThings"),
            (0x110A, "Samsung SmartThings"),
            (0x134B, "Home Assistant"),
            (0x115F, "Aqara Home"),
            (0x117C, "IKEA Home smart"),
        ];
        KNOWN.iter().find(|(number, _)| *number == self.vendor).map(|(_, name)| *name)
    }
}

/// What to do differently. Whatever is left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeOtherApps {
    /// Without it, no app sees anything any more. Those that were added are still there when it's turned on again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_on: Option<bool>,
    /// Lets an app add the hub for a few minutes, or doesn't any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite: Option<bool>,
    /// The [number](OtherApp::number) of an app that can't use the hub any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove: Option<u8>,
    /// Devices that the apps see from now on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub show: Vec<Uuid>,
    /// Devices that they don't see any more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hide: Vec<Uuid>,
}

/// Whether other apps could do anything with such a device. Matter has no words for the others, or no app knows them yet.
pub fn fits_other_apps(kind: DeviceKind, what: Option<&str>, can: &[String]) -> bool {
    const SENSORS: &[&str] = &[
        "door", "window", "opening", "garage_door", "garage", "gate", "moisture", "leak", "water", "cold", "precipitation",
        "rain", "motion", "occupancy", "presence", "smoke", "carbon_monoxide", "temperature", "humidity", "pressure",
        "illuminance", "air_quality",
    ];
    let can = |command: &str| can.iter().any(|known| known == command);
    match kind {
        DeviceKind::Light | DeviceKind::Switch | DeviceKind::Fan => can("on") || can("off"),
        DeviceKind::Cover | DeviceKind::Valve => can("open") || can("close"),
        DeviceKind::Lock => can("lock") || can("unlock"),
        DeviceKind::Scene => can("run"),
        DeviceKind::Climate => can("target"),
        DeviceKind::Sensor => what.is_some_and(|what| SENSORS.contains(&what)),
        _ => false,
    }
}

impl Device {
    /// Whether [other apps could do anything](fits_other_apps) with it.
    pub fn fits_other_apps(&self) -> bool {
        fits_other_apps(self.kind, self.what.as_deref(), &self.can)
    }

    /// Whether it is a lock, or a door or gate that opens.
    pub fn lets_people_in(&self) -> bool {
        let is_way_in = matches!(self.what.as_deref(), Some("garage" | "garage_door" | "gate" | "door"));
        self.kind == DeviceKind::Lock || is_way_in && self.kind == DeviceKind::Cover
    }

    /// Whether other apps see it when nobody has said anything about it. What lets people in is never there without
    /// somebody saying so, because whoever can use the app could open it.
    pub fn is_in_other_apps(&self) -> bool {
        // The lamp is there instead of the plug that controls it.
        let is_apart = self.part_of.is_none() && !self.minor && !self.hidden;
        is_apart && !self.lets_people_in() && self.careful.is_empty() && self.fits_other_apps()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn device(more: Value) -> Device {
        let mut all = json!({
            "id": Uuid::nil(), "plugin": Uuid::nil(), "name": "Here", "kind": "light", "reachable": true,
            "can": ["on", "off"], "changed_at": "2026-12-31T12:00:00Z",
        });
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    }

    #[test]
    fn nobody_gets_in_through_another_app_without_being_asked() {
        assert!(device(json!({})).is_in_other_apps());
        let shade = json!({ "kind": "cover", "what": "shade", "can": ["open", "close"] });
        assert!(device(shade).is_in_other_apps());
        for not_by_itself in [
            json!({ "kind": "lock", "can": ["lock", "unlock"] }),
            json!({ "kind": "cover", "what": "garage", "can": ["open", "close"] }),
            json!({ "careful": ["on"] }),
            json!({ "hidden": true }),
            json!({ "minor": true }),
            json!({ "part_of": Uuid::nil() }),
        ] {
            let device = device(not_by_itself);
            assert!(device.fits_other_apps() && !device.is_in_other_apps(), "{device:?}");
        }
        let vacuum = device(json!({ "kind": "vacuum", "can": ["start"] }));
        assert!(!vacuum.fits_other_apps() && !vacuum.is_in_other_apps());
    }
}
