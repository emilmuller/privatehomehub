//! What there is in and around the house that can be looked at and used from afar: lamps, heating, locks, sensors.
//!
//! Where a device comes from does not matter here. Every plugin that knows devices fills the same table, so the page with
//! the house, the AI and the screens it builds work with all of them.

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

mod adding;
mod appliances;
mod automations;
mod firmware;
mod heating;
mod importing;
mod inside;
mod layout;
mod media;
mod network;
mod other_apps;
mod scenes;
mod schedules;

pub use adding::*;
pub use appliances::*;
pub use automations::*;
pub use firmware::*;
pub use heating::*;
pub use importing::*;
pub use inside::*;
pub use layout::*;
pub use media::*;
pub use network::*;
pub use other_apps::*;
pub use scenes::*;
pub use schedules::*;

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

/// Whether a battery with this many percent is about to be empty.
pub fn is_low(left: f64) -> bool {
    left < 15.
}

/// What to look at when a device isn't there any more, by how full its battery was when it last said so.
pub fn check_its_power(battery: Option<f64>) -> String {
    match battery.map(|left| (left.round(), is_low(left))) {
        Some((left, true)) => {
            format!("Its battery was last at {left}%, so it probably needs to be charged or replaced.")
        }
        Some((left, false)) => format!("Its battery was last at {left}%. Check whether it's empty now."),
        None => "Check that it has power, or a battery that isn't empty.".into(),
    }
}

impl Device {
    /// Whether the hub talks with it itself, and neither a plugin nor an automation is in between. Only these can be
    /// removed here.
    pub fn is_direct(&self) -> bool {
        self.plugin == OWN && self.details.made_by.is_none() && !self.is_appliance()
    }

    /// Whether it is in this home's Matter network, where it can be shared with others and gets new software.
    pub fn is_matter(&self) -> bool {
        self.is_direct() && !self.details.is_media
    }

    /// The real device that this is a part of: the same for all its parts, and different for all others.
    pub fn whole(&self) -> (Uuid, &str) {
        match &self.details.thing {
            Some(thing) => (self.plugin, thing),
            None => (self.details.inside.unwrap_or(self.id), ""),
        }
    }

    /// Whether both belong to the same real device, such as a heat pump and its fan speed.
    pub fn is_one_with(&self, other: &Self) -> bool {
        self.whole() == other.whole()
    }

    pub fn can(&self, command: &str) -> bool {
        self.can.iter().any(|known| known == command)
    }

    pub fn is_careful(&self, command: &str) -> bool {
        self.careful.iter().any(|known| known == command)
    }

    /// Whether somebody has to confirm this first, also if it's only planned for later.
    pub fn needs_care(&self, command: &Command) -> bool {
        self.is_careful(command.does())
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
    pub fn help_if_offline(&self) -> String {
        match self.kind {
            _ if self.details.is_stuck => RESTART_IT.into(),
            DeviceKind::Media => "Check that it has power and is connected to your network.".into(),
            _ => check_its_power(self.details.battery),
        }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// Names the picture of what is playing, such as the cover of an album. Another picture has another name, and the hub
    /// has it at `/house/{id}/cover/{cover}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_muted: Option<bool>,
    /// The app that is on the screen, and those that the command `app` can start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    /// The buttons of its remote control, for the commands [`PRESS`] and [`HOLD`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<String>,
    /// The speakers that play the same, if they are in a group.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<String>,
    /// It is a TV or a speaker that the smart home controls over the network at home, and not with Matter.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_media: bool,
    /// What of the hub it can play, each such as `image`, `video` or `audio`, see [`Play`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plays: Vec<String>,
    /// Somebody has to allow this home on its screen first, see [`PAIR`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_permission: bool,
    /// It shows a code for that, and somebody has to enter it here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_code: bool,
    /// The code is on its screen right now, and it waits for [`CODE`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shows_code: bool,
    /// How full its battery is, in percent. When it's offline, how full it was when it last said so.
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
    /// What it will be, in the order of the time: the next change of a schedule in an automation, and what is planned.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub later: Vec<Later>,
    /// For a room with a thermostat: how fast it gets warmer, or colder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace: Option<Pace>,
    /// How much warmer or colder than its target a room is kept right now because of the price of electricity, in °C.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_price: Option<f64>,
    /// It measures how it is outside, wherever it hangs, such as the sensor of a heat pump.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_outside: bool,
    /// For a device of a plugin: which real device it is a part of. All parts of that one say the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thing: Option<String>,
    /// For something that is on for a while, such as a holiday mode: when that is. The command `period` sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<Period>,
    /// What its maker calls it, such as what the code of a fault means.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    /// Whatever else the plugin keeps for itself.
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

/// Without a start it begins right away, and without an end it goes on until somebody ends it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Period {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
}

/// A device that people have set to something else than an automation wants, or another automation has, once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ByHand {
    /// Without it, until the automation wants something new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// The file of the automation. Left out when it's a personal one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<String>,
    pub wants: Command,
    /// Nobody did this, but another automation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<ByAutomation>,
}

/// The automation that has set a device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByAutomation {
    /// Left out when it's a personal one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// How fast a room gets warmer, or colder if it's cooled, while everything in it that can works as much as it can. The hub
/// learns that from the history, for the weather of the next hours.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    /// `heat` or `cool`.
    pub work: String,
    /// In °C.
    pub per_hour: f64,
    /// The warmest that it gets in this weather, or the coldest if it's cooled. In °C.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most: Option<f64>,
    /// Otherwise it's an assumption, until the room was heated a few times.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_learned: bool,
}

/// What a device will be told at a later time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Later {
    pub at: Timestamp,
    #[serde(flatten)]
    pub command: Command,
    /// Somebody has planned it, and can cancel it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_planned: bool,
    /// Only in the command [`LATER`]: what was planned for this time doesn't happen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel: bool,
    /// When a room begins to get warmer or colder for it, if it has to begin before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts: Option<Timestamp>,
    /// The file of the automation that will want it, if it's known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<String>,
}

impl Later {
    pub fn new(at: Timestamp, command: Command) -> Self {
        Self { at, command, is_planned: false, cancel: false, starts: None, automation: None }
    }

    /// What is planned together with what automations will want, earliest first. What one makes may say that itself.
    pub fn together(mut all: Vec<Self>, automatic: &[Self]) -> Vec<Self> {
        for one in automatic {
            let is_same = |known: &Self| known.at == one.at && known.command == one.command;
            if !all.iter().any(is_same) {
                all.push(one.clone());
            }
        }
        all.sort_by_key(|one| one.at);
        all
    }

    /// The command that cancels it.
    pub fn cancels(&self) -> Command {
        let plan = Self { cancel: true, ..Self::new(self.at, self.command.clone()) };
        Command::to(LATER, json!(plan))
    }

    /// Whether only one of them can happen, as with on and off at the same time.
    fn is_instead_of(&self, other: &Self) -> bool {
        const MOVES: [&str; 5] = ["on", "off", "level", "open", "close"];
        let (this, that) = (&*self.command.name, &*other.command.name);
        self.at == other.at && (this == that || MOVES.contains(&this) && MOVES.contains(&that))
    }

    /// Changes what is planned, earliest first, the way the command [`LATER`] says. Nothing else changes it.
    pub fn change(plans: &mut Vec<Self>, command: &Command) {
        if command.name != LATER {
            return;
        }
        if command.to.is_null() {
            return plans.retain(|plan| !plan.is_planned);
        }
        let Ok(new) = Self::deserialize(&command.to) else { return };
        plans.retain(|plan| !plan.is_planned || !plan.is_instead_of(&new));
        if !new.cancel {
            plans.push(Self { is_planned: true, ..Self::new(new.at, new.command) });
            plans.sort_by_key(|plan| plan.at);
        }
    }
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
    /// Another command, and at which time, see [`Command::later`]. Nothing cancels what is planned.
    Plan,
    /// From when and until when, see [`Period`].
    Period,
    YesOrNo,
    /// One of the apps of the device.
    App,
    /// One of the buttons of its remote control.
    Button,
    Text,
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
    ("mute", Takes::YesOrNo),
    ("app", Takes::App),
    (PRESS, Takes::Button),
    (HOLD, Takes::Button),
    (TYPE, Takes::Text),
    (PAIR, Takes::Nothing),
    (CODE, Takes::Text),
    // On from then until then. The device or its service takes care of it, also when the hub is off.
    ("period", Takes::Period),
    // The automations decide again about what somebody set by hand.
    (AUTOMATIC, Takes::Nothing),
    (LATER, Takes::Plan),
];

pub const AUTOMATIC: &str = "automatic";
///
/// What it takes is a [`Later`], and without anything, it cancels all plans for this part of the device.
pub const LATER: &str = "later";
/// A plan for later than this is a mistake.
const LATEST: SignedDuration = SignedDuration::from_hours(24 * 366);
/// More than anybody types on a TV.
const LONGEST_TEXT: usize = 1000;

impl Command {
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), to: Value::Null }
    }

    pub fn to(name: &str, to: impl Into<Value>) -> Self {
        Self { name: name.into(), to: to.into() }
    }

    /// The same at this time.
    pub fn later(self, at: Timestamp) -> Self {
        Self::to(LATER, json!(Later::new(at, self)))
    }

    /// What it plans, if it's for later. Nothing if it only cancels something.
    pub fn plans(&self) -> Option<Later> {
        let plan = (self.name == LATER).then(|| Later::deserialize(&self.to).ok()).flatten();
        plan.filter(|plan| !plan.cancel)
    }

    /// The name of what it does in the end, now or later.
    pub fn does(&self) -> &str {
        let is_cancelled = self.to.get("cancel").and_then(Value::as_bool).unwrap_or_default();
        let planned = self.to.get("do").and_then(Value::as_str).filter(|_| self.name == LATER && !is_cancelled);
        planned.unwrap_or(&self.name)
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
        let one_of = |all: &[String]| {
            let wanted = self.to.as_str().unwrap_or_default();
            let known = all.iter().find(|known| known.to_lowercase() == wanted.trim().to_lowercase());
            let others = || format!("{} has {}, not “{wanted}”", device.name, all.join(", "));
            known.cloned().map(Value::from).ok_or_else(others)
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
            Takes::Plan if self.to.is_null() => Value::Null,
            Takes::Plan => {
                let Later { at, command, cancel, .. } = Later::deserialize(&self.to)
                    .map_err(|_| format!("{} needs the time and what it should do then", device.name))?;
                if cancel {
                    return Ok(self);
                }
                if !(Timestamp::now()..Timestamp::now() + LATEST).contains(&at) {
                    return Err("The time of a plan has to be in the coming year".into());
                }
                if command.name == LATER {
                    return Err("A plan can't be planned".into());
                }
                command.check(device)?.later(at).to
            }
            Takes::Period => {
                let now = Timestamp::now();
                let period = Period::deserialize(&self.to).ok().and_then(|period| Some((period, period.until?)));
                let (period, until) = period.ok_or_else(|| format!("{} needs the time when it ends", device.name))?;
                if until <= period.from.map_or(now, |from| from.max(now)) {
                    return Err("The end has to be in the future and after the start".into());
                }
                json!(period)
            }
            Takes::Mode => one_of(&details.modes)?,
            Takes::App => one_of(&details.apps)?,
            Takes::Button => one_of(&details.buttons)?,
            Takes::YesOrNo => {
                let said = match &self.to {
                    Value::Bool(said) => Some(*said),
                    Value::String(text) => text.trim().parse().ok(),
                    _ => None,
                };
                said.ok_or_else(|| format!("{} needs true or false for “{}”", device.name, self.name))?.into()
            }
            Takes::Text => match self.to.as_str() {
                Some(text) if text.chars().count() <= LONGEST_TEXT => text.into(),
                _ => return Err(format!("{} takes a text of up to {LONGEST_TEXT} characters", device.name)),
            },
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
    fn whoever_looks_after_an_offline_device_knows_where_to_begin() {
        let mut blinds = heater();
        assert_eq!(blinds.help_if_offline(), "Check that it has power, or a battery that isn't empty.");
        blinds.details.battery = Some(10.);
        assert!(blinds.help_if_offline().starts_with("Its battery was last at 10%, so it probably needs"));
        blinds.details.battery = Some(34.5);
        assert_eq!(blinds.help_if_offline(), "Its battery was last at 35%. Check whether it's empty now.");
        blinds.details.is_stuck = true;
        assert_eq!(blinds.help_if_offline(), RESTART_IT);
    }

    #[test]
    fn a_remote_control_has_its_own_buttons() {
        let mut tv = heater();
        tv.can = ["press", "app", "mute", "type"].map(str::to_owned).into();
        tv.details.buttons = ["up", "home"].map(str::to_owned).into();
        tv.details.apps = vec!["YouTube".into()];
        let to = |name: &str, to: Value| Command::to(name, to).check(&tv).map(|command| command.to);
        assert_eq!(to("press", json!("Home")), Ok(json!("home")));
        assert!(to("press", json!("power")).unwrap_err().ends_with("has up, home, not “power”"));
        assert_eq!(to("app", json!("youtube")), Ok(json!("YouTube")));
        assert_eq!(to("mute", json!("true")), Ok(json!(true)));
        assert!(to("mute", json!(3)).is_err());
        assert_eq!(to("type", json!(" Ålesund")), Ok(json!(" Ålesund")));
        assert!(to("type", json!("a".repeat(1001))).is_err());
    }

    #[test]
    fn something_is_on_for_a_while() {
        let mut heater = heater();
        heater.can.push("period".into());
        let day = |days: i64| (Timestamp::now() + SignedDuration::from_hours(24 * days)).to_string();
        let check = |to: Value| Command::to("period", to).check(&heater);
        assert!(check(json!({ "from": day(1), "until": day(8) })).is_ok() && check(json!({ "until": day(8) })).is_ok());
        assert!(check(Value::Null).unwrap_err().contains("when it ends"));
        assert!(check(json!({ "from": day(8), "until": day(1) })).unwrap_err().contains("after the start"));
        assert!(check(json!({ "until": day(-1) })).is_err());
    }

    #[test]
    fn parts_belong_together() {
        let part = |plugin: u128, inside: Option<u128>, thing: Option<&str>| {
            let mut part = heater();
            (part.id, part.plugin) = (Uuid::now_v7(), Uuid::from_u128(plugin));
            (part.details.inside, part.details.thing) = (inside.map(Uuid::from_u128), thing.map(Into::into));
            part
        };
        let one = part(1, None, Some("pump"));
        assert!(one.is_one_with(&part(1, Some(9), Some("pump"))) && one.is_one_with(&one));
        assert!(!one.is_one_with(&part(2, None, Some("pump"))) && !one.is_one_with(&part(1, None, Some("other"))));
        assert!(part(1, Some(5), None).is_one_with(&part(1, Some(5), None)));
        assert!(!part(1, None, None).is_one_with(&part(1, None, None)));
    }

    #[test]
    fn a_command_can_be_planned() {
        let mut heater = heater();
        let tomorrow = Timestamp::now() + SignedDuration::from_hours(24);
        let plan = Command::to("mode", "heat").later(tomorrow);
        assert!(plan.clone().check(&heater).unwrap_err().contains("cannot do “later”"));
        heater.can.push(LATER.into());
        let planned: Later = serde_json::from_value(plan.clone().check(&heater).unwrap().to).unwrap();
        assert_eq!((planned.at, planned.command), (tomorrow, Command::to("mode", "Heat")));
        assert_eq!(Command::new(LATER).check(&heater), Ok(Command::new(LATER)));
        let refused = |command: Command| command.check(&heater).unwrap_err();
        assert!(refused(Command::to("target", 80).later(tomorrow)).contains("from 5 to 30"));
        assert!(refused(Command::to("mode", "heat").later(Timestamp::UNIX_EPOCH)).contains("coming year"));
        assert!(refused(plan.later(tomorrow)).contains("can't be planned"));
        assert!(refused(Command::to(LATER, "tomorrow")).contains("needs the time"));
        // What needs care also needs it if it's for later, and nothing has to be careful to cancel it.
        heater.careful.push("mode".into());
        let plan = Command::to("mode", "heat").later(tomorrow);
        assert!(heater.needs_care(&plan) && plan.plans().is_some());
        let mut cancels = plan;
        cancels.to["cancel"] = true.into();
        assert!(!heater.needs_care(&cancels) && cancels.plans().is_none());
        assert_eq!(cancels.clone().check(&heater), Ok(cancels));

        let (mut plans, later) = (Vec::new(), tomorrow + SignedDuration::from_hours(1));
        let plan = |plans: &mut Vec<Later>, command: Command| {
            Later::change(plans, &command);
            plans.iter().map(|plan| plan.command.name.clone()).collect::<Vec<_>>()
        };
        plan(&mut plans, Command::new("off").later(later));
        plan(&mut plans, Command::to("target", 20).later(tomorrow));
        assert_eq!(plan(&mut plans, Command::new("on").later(tomorrow)), ["target", "on", "off"]);
        assert_eq!(plan(&mut plans, Command::new("on").later(later)), ["target", "on", "on"], "instead of the other");
        let cancels = plans[1].cancels();
        assert_eq!(plan(&mut plans, cancels), ["target", "on"]);
        assert_eq!(plan(&mut plans, Command::new(LATER)), [""; 0]);
    }

    #[test]
    fn a_kind_from_the_future_is_only_unknown() {
        assert_eq!(serde_json::from_value::<DeviceKind>(json!("teleporter")).unwrap(), DeviceKind::Other);
        assert_eq!(heater().details.more["entity"], "climate.heater");
    }
}
