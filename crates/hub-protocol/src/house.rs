//! What there is in and around the house that can be looked at and used from afar: lamps, heating, locks, sensors.
//!
//! Where a device comes from does not matter here. Every plugin that knows devices fills the same table, so the page with
//! the house, the AI and the screens it builds work with all of them.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

mod adding;
mod appliances;
mod automations;
mod firmware;
mod heating;
mod importing;
mod inside;
mod layout;
mod network;

pub use adding::*;
pub use appliances::*;
pub use automations::*;
pub use firmware::*;
pub use heating::*;
pub use importing::*;
pub use inside::*;
pub use layout::*;
pub use network::*;

/// The table with the devices in the home database, and with that the topic that says that one has changed.
pub const HOUSE: &str = "house_devices";

/// Topics of the smart home that are about no table begin with this.
pub(crate) const IN_THE_HOUSE: &str = "house/";

/// The topic for what is only in [`Inside`] of a device. Whoever has looked hears of it once, and looks again.
pub fn inside_topic(device: Uuid) -> String {
    format!("{IN_THE_HOUSE}{device}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: Uuid,
    /// The plugin that brought it.
    pub plugin: Uuid,
    pub name: String,
    pub kind: DeviceKind,
    /// More exactly what it is or measures, such as `garage`, `temperature` or `motion`.
    #[serde(default)]
    pub what: Option<String>,
    /// The name of its room.
    #[serde(default)]
    pub room: Option<String>,
    /// Which one that is in the [`Layout`] of the home. Two of them can have the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<Uuid>,
    /// In one word for programs, such as `on`, `closed`, `heating`.
    #[serde(default)]
    pub state: Option<String>,
    /// Whether it does something or stands open. Empty for what is neither.
    #[serde(default)]
    pub is_on: Option<bool>,
    /// From 0 to 100: how bright, how far open, how loud, how full.
    #[serde(default)]
    pub level: Option<f64>,
    /// What it measures.
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    /// What it should reach, in the same unit.
    #[serde(default)]
    pub target: Option<f64>,
    /// One of `modes` in the details.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub details: DeviceDetails,
    /// The names of the [`Command`]s that it understands.
    #[serde(default)]
    pub can: Vec<String>,
    /// Those among them that somebody has to confirm, such as `unlock`.
    #[serde(default)]
    pub careful: Vec<String>,
    /// Whether it answers.
    pub reachable: bool,
    /// Good to have, but nothing that people look for, such as the battery of a sensor.
    #[serde(default)]
    pub minor: bool,
    /// Somebody at home does not want to see it.
    #[serde(default)]
    pub hidden: bool,
    pub changed_at: Timestamp,
    /// When it stopped answering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent_since: Option<Timestamp>,
    /// The devices that work it, for an appliance. That is a lamp or something else that isn't smart itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<Uuid>>,
    /// The appliance that it works. People look for that one then, and not for its plug or bulb.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<Uuid>,
}

/// What stands in the place of a plugin at the devices of the hub's own smart home.
pub const OWN: Uuid = Uuid::from_u128(0x01900000_0000_7000_8000_736d61727421);

/// For a device that is still in the network and has stopped working.
pub const RESTART_IT: &str = "Restart it: disconnect it from power, or take out its battery, for 10 seconds.";

impl Device {
    /// Whether the hub talks with it itself, and neither a plugin nor an automation is in between. Only these can be
    /// shared, updated and removed here.
    pub fn is_direct(&self) -> bool {
        self.plugin == OWN && self.details.made_by.is_none() && !self.is_appliance()
    }

    pub fn can(&self, command: &str) -> bool {
        self.can.iter().any(|known| known == command)
    }

    pub fn needs_care(&self, command: &str) -> bool {
        self.careful.iter().any(|known| known == command)
    }

    /// What it warns of right now. A device that does not answer says nothing, because nobody knows whether it is still so.
    pub fn danger(&self) -> Option<Danger> {
        if !self.reachable || self.is_on != Some(true) {
            return None;
        }
        let is_triggered = self.kind == DeviceKind::Alarm && self.state.as_deref() == Some("triggered");
        if is_triggered { Some(Danger::Alarm) } else { self.watches_for() }
    }

    /// Whether nobody can say yet that it's offline, because the smart home has just begun to look for it.
    pub fn is_connecting(&self) -> bool {
        !self.reachable && self.details.connecting_until.is_some_and(|until| Timestamp::now() < until)
    }

    /// What somebody can do when it's offline.
    pub fn help_if_offline(&self) -> &'static str {
        if self.details.is_stuck { RESTART_IT } else { "Check that it has power, or a battery that isn't empty." }
    }

    /// What nobody hears of any more when this sensor is offline.
    pub fn watches_for(&self) -> Option<Danger> {
        match (self.kind, self.what.as_deref()?) {
            (DeviceKind::Sensor, "smoke") => Some(Danger::Smoke),
            (DeviceKind::Sensor, "gas") => Some(Danger::Gas),
            (DeviceKind::Sensor, "carbon_monoxide") => Some(Danger::CarbonMonoxide),
            (DeviceKind::Sensor, "moisture") => Some(Danger::Water),
            _ => None,
        }
    }
}

/// What everyone at home has to hear of at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Danger {
    Smoke,
    Gas,
    CarbonMonoxide,
    /// Where there should be none.
    Water,
    /// The one against burglars.
    Alarm,
}

impl Danger {
    pub fn words(self) -> &'static str {
        match self {
            Self::Smoke => "Smoke",
            Self::Gas => "Gas",
            Self::CarbonMonoxide => "Carbon monoxide",
            Self::Water => "Water",
            Self::Alarm => "Alarm",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Light,
    Switch,
    /// Heating, cooling, and water that is kept warm.
    Climate,
    /// Blinds, curtains, garages and gates.
    Cover,
    Lock,
    Alarm,
    /// Speakers and televisions.
    Media,
    Fan,
    Vacuum,
    Mower,
    Valve,
    /// Sets several things at once, such as "Good night".
    Scene,
    Sensor,
    /// One of a few options, or a number to set.
    Setting,
    #[default]
    #[serde(other)]
    Other,
}

impl DeviceKind {
    pub const NAMES: &[&str] = &[
        "light", "switch", "climate", "cover", "lock", "alarm", "media", "fan", "vacuum", "mower", "valve", "scene",
        "sensor", "setting", "other",
    ];
}

/// What only some devices have.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceDetails {
    /// The limits of `target`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub least: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<String>,
    /// Of a light, such as `#ffb46b`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// How warm the white of a light is, in kelvin, and between what.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warmth: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warmest: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coolest: Option<f64>,
    /// What is playing, and by whom.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// How full its battery is, in percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery: Option<f64>,
    /// How much power goes through it right now, in watts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<f64>,
    /// The device in the smart home that this is a part of. Then there is more to see of it, see [`Inside`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inside: Option<Uuid>,
    /// The file of the automation that makes it. Left out for a device that really exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_by: Option<String>,
    /// For an appliance, the keys that the devices it is made of have in the smart home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_of: Option<Vec<String>>,
    /// The value in there that says most about it over time, by its key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<String>,
    /// The version of its software that it can get, such as `3.2.1`. More about it is in [`Inside::firmware`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
    /// It is getting new software right now, and may be offline for a few minutes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_updating: bool,
    /// Why it didn't get it the last time that somebody tried, in words for people.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_problem: Option<String>,
    /// It is offline, but still in the network: it has stopped working and needs a restart.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_stuck: bool,
    /// The smart home has just started or imported it, and looks for it. Only until then, it doesn't count as offline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connecting_until: Option<Timestamp>,
    /// The names of those that heat a room right now, for a thermostat that uses others for that.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub through: Vec<String>,
    /// Somebody set it by hand while an automation wants something else. The command `automatic` ends that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_hand: Option<ByHand>,
    /// Whatever else the plugin keeps for itself.
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

/// A device that people have set to something else than an automation wants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ByHand {
    /// Without it, until the automation wants something new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// The file of the automation. Left out when it's a personal one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<String>,
    pub wants: Command,
}

/// Something for a device to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    #[serde(rename = "do")]
    pub name: String,
    /// What the ones that take something take.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub to: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UseDevice {
    #[serde(flatten)]
    pub command: Command,
    /// Somebody was asked and said yes, which [`Device::careful`] commands need.
    #[serde(default)]
    pub confirmed: bool,
}

/// What a command takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    Nothing,
    /// 0 to 100.
    Share,
    /// A number between the limits of the device.
    Target,
    /// Kelvin.
    Warmth,
    /// `#rrggbb`.
    Color,
    /// One of the modes of the device.
    Mode,
}

/// All there are. A plugin says which of them a device understands.
pub const COMMANDS: &[(&str, Takes)] = &[
    ("on", Takes::Nothing),
    ("off", Takes::Nothing),
    ("level", Takes::Share),
    ("target", Takes::Target),
    ("mode", Takes::Mode),
    ("warmth", Takes::Warmth),
    ("color", Takes::Color),
    ("open", Takes::Nothing),
    ("close", Takes::Nothing),
    ("stop", Takes::Nothing),
    ("lock", Takes::Nothing),
    ("unlock", Takes::Nothing),
    ("disarm", Takes::Nothing),
    ("play", Takes::Nothing),
    ("pause", Takes::Nothing),
    ("next", Takes::Nothing),
    ("previous", Takes::Nothing),
    ("run", Takes::Nothing),
    ("start", Takes::Nothing),
    ("dock", Takes::Nothing),
    // The automations decide again about what somebody set by hand.
    (AUTOMATIC, Takes::Nothing),
];

pub const AUTOMATIC: &str = "automatic";

impl Command {
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), to: Value::Null }
    }

    pub fn to(name: &str, to: impl Into<Value>) -> Self {
        Self { name: name.into(), to: to.into() }
    }

    /// Why this device cannot do it, in words for people. What it takes is brought into the form that plugins expect.
    pub fn check(mut self, device: &Device) -> Result<Self, String> {
        let takes = COMMANDS.iter().find(|(name, _)| *name == self.name).map(|(_, takes)| *takes);
        let (Some(takes), true) = (takes, device.can(&self.name)) else {
            let can = if device.can.is_empty() { "nothing".into() } else { device.can.join(", ") };
            return Err(format!("{} cannot do “{}”. It can: {can}", device.name, self.name));
        };
        let details = &device.details;
        let number = || match &self.to {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => text.trim().trim_end_matches('%').parse().ok(),
            _ => None,
        };
        let between = |least: Option<f64>, most: Option<f64>, what: &str| {
            let number = number().filter(|number| number.is_finite());
            let number = number.ok_or_else(|| format!("{} needs a number for {what}", device.name))?;
            let (least, most) = (least.unwrap_or(f64::MIN), most.unwrap_or(f64::MAX));
            match (least..=most).contains(&number) {
                true => Ok(Value::from(number)),
                false => Err(format!("{} takes {what} from {least} to {most}", device.name)),
            }
        };
        self.to = match takes {
            Takes::Nothing => Value::Null,
            Takes::Share => between(Some(0.), Some(100.), "a level")?,
            Takes::Target => between(details.least, details.most, "a value")?,
            Takes::Warmth => between(details.warmest, details.coolest, "a warmth in kelvin")?,
            Takes::Color => {
                let color = self.to.as_str().unwrap_or_default().trim().to_lowercase();
                let digits = color.strip_prefix('#').unwrap_or_default();
                if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err("A color is written like #ffb46b".into());
                }
                color.into()
            }
            Takes::Mode => {
                let mode = self.to.as_str().unwrap_or_default();
                let known = details.modes.iter().find(|known| known.eq_ignore_ascii_case(mode.trim()));
                let modes = || format!("{} has {}, not “{mode}”", device.name, details.modes.join(", "));
                known.cloned().ok_or_else(modes)?.into()
            }
        };
        Ok(self)
    }
}

/// What people decide about a device themselves. What is left out stays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeDevice {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// An empty one takes it out of its room, and an unknown one is a new room.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    /// The same by the id of a room, which counts more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_id: Option<Uuid>,
    /// Everything else that is [`inside`](DeviceDetails::inside) the same device stays in its room. Otherwise it comes along.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub only_this_part: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn heater() -> Device {
        serde_json::from_value(json!({
            "id": Uuid::nil(), "plugin": Uuid::nil(), "name": "Heater", "kind": "climate", "reachable": true,
            "changed_at": "2026-12-24T12:00:00Z", "can": ["target", "mode", "level", "color", "off"],
            "details": { "least": 5, "most": 30, "modes": ["Heat", "off"], "entity": "climate.heater" },
        }))
        .unwrap()
    }

    #[test]
    fn commands_have_to_fit_the_device() {
        let heater = heater();
        let check = |name: &str, to: Value| Command::to(name, to).check(&heater).map(|command| command.to);
        assert_eq!(check("target", json!("21.5")), Ok(json!(21.5)));
        assert_eq!(check("target", json!(80)).unwrap_err(), "Heater takes a value from 5 to 30");
        assert_eq!(check("level", json!("40%")), Ok(json!(40.)));
        assert_eq!(check("mode", json!("heat")), Ok(json!("Heat")));
        assert!(check("mode", json!("party")).is_err() && check("color", json!("red")).is_err());
        // Nothing gets through with a command that takes nothing.
        assert_eq!(check("off", json!("a secret")), Ok(Value::Null));
        assert!(check("unlock", Value::Null).unwrap_err().contains("It can: target, mode"));
    }

    #[test]
    fn a_kind_from_the_future_is_only_unknown() {
        assert_eq!(serde_json::from_value::<DeviceKind>(json!("teleporter")).unwrap(), DeviceKind::Other);
        assert_eq!(heater().details.more["entity"], "climate.heater");
    }
}
