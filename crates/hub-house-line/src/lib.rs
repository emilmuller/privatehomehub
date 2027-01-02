//! How the hub and the smart home talk with each other.
//!
//! The smart home is a program of its own, so that lamps, rules and the heating go on working while the hub is updated,
//! restarted or broken. Both run on the same computer as the same user. The hub calls ([`call`]), and the smart home
//! answers ([`Door`]).
//!
//! Each message is one line of JSON. For a moment during an update, one of the two is older than the other, so only add
//! optional fields, and never change what exists.

mod line;

use std::{collections::BTreeMap, path::PathBuf};

use hub_protocol::{
    electricity::PriceSpan,
    house::{
        AddDevice, Adding, AirReport, AskGraph, ByHand, ChangeOtherApps, Command, DeviceDetails, DeviceKind, Later, Layout,
        NewFirmware, OldAppliance, OldAutomation, OtherApps, PreviewMessage, PreviewStep,
    },
    weather::WeatherHour,
};
use jiff::Timestamp;
pub use line::{Caller, Door, Line, LineError, Reply, call};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// What the hub wants from the smart home. Each has an answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// To hear of everything from now on, see [`News`]. The answer is empty.
    Follow,
    /// Has a part of a device do something. The answer is empty, and comes when the device has said that it does it.
    Do { row: String, command: Command },
    /// Everything about one device. The answer is an [`Inside`](hub_protocol::house::Inside).
    Look { device: Uuid },
    /// A stretch of the history of one value. The answer is a [`Graph`](hub_protocol::house::Graph).
    Graph { device: Uuid, graph: AskGraph },
    /// The Thread network with everyone in it. Somebody looks at it now, so its members are asked for a while, and
    /// [`News::Network`] comes once when something is new. With `peek`, nobody is asked for that, and no news come. The
    /// answer is a [`ThreadNetwork`](hub_protocol::house::ThreadNetwork).
    Network {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        peek: bool,
    },
    /// Gives a part of a device another name, or without one, the name that it came with. The answer is empty.
    Rename { row: String, name: String },
    /// Adds a new device with its code. The answer is an [`Adding`], and how it goes on is in the news.
    Add { new: AddDevice },
    /// Nobody wants to add it any more. The answer is empty.
    StopAdding,
    /// What an app has to do over Bluetooth for a new device, from the task with this number on. The answer is an
    /// [`AirTasks`](hub_protocol::house::AirTasks), and comes as soon as there is something to do.
    Air { adding: Uuid, from: u64 },
    /// What an app has heard over Bluetooth. The answer is empty.
    Heard { adding: Uuid, report: AirReport },
    /// The TVs and speakers in the network that aren't in the smart home yet. The answer is a list of
    /// [`Nearby`](hub_protocol::house::Nearby). If somebody `looks`, all of them are asked right now whether they are there,
    /// and who says so comes as [`News::Nearby`].
    Nearby {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        looks: bool,
    },
    /// Adds one of them. The answer is an [`AddedNearby`](hub_protocol::house::AddedNearby).
    AddNearby { which: String },
    /// Whether one of them is still suggested. The answer is empty.
    DismissNearby {
        which: String,
        #[serde(default)]
        dismissed: bool,
    },
    /// Has a TV or speaker play something of the hub, and turns it on for that. Without a `medium`, it stops. The answer is
    /// empty, and comes when it plays.
    Play {
        device: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        medium: Option<Medium>,
    },
    /// The picture of what a TV or speaker plays, by the name that it has in the details of the device. The answer is a
    /// [`Cover`].
    Cover { device: Uuid, cover: Uuid },
    /// Has a device forget this home. The answer is a [`Removed`](hub_protocol::house::Removed).
    Remove { device: Uuid },
    /// Which software the devices have. The answer is a list of [`Software`].
    Software,
    /// The newer software that there is, for all devices at once. The hub has looked for it, because the smart home has
    /// nothing to do with the internet. The answer is empty.
    Offer { offers: Vec<Offer>, checked: Timestamp },
    /// Somebody wants the newer software for a device, and the hub gets it now. The answer is empty.
    Update { device: Uuid },
    /// The software is in this file, which isn't needed any longer after the answer. The answer is empty, and comes before
    /// the device has it. How it goes on is in [`Ask::Look`].
    Install { device: Uuid, file: PathBuf },
    /// Nobody wants the update any more, or the hub can't get it, with why. The answer is empty.
    StopUpdate {
        device: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// A code with which another app can add a device as well. The answer is an
    /// [`Invitation`](hub_protocol::house::Invitation).
    Invite { device: Uuid },
    /// How it stands with the other apps that use what is in the hub, and what to do differently about them. The answer is
    /// an [`OtherAppsNow`].
    OtherApps {
        #[serde(default)]
        change: ChangeOtherApps,
    },
    /// What those apps see from now on, also while the hub is gone. The answer is empty.
    InOtherApps { rows: Vec<InOtherApps> },
    /// All files with rules that should run from now on, also while the hub is gone. The first one has the last word where
    /// several want something from one device. The answer is empty.
    Rules { files: Vec<RuleFile> },
    /// What the rules are doing. The answer is a [`RulesNow`].
    RulesNow,
    /// What would be different if these files ran instead, with everything that was recorded in the last days. `about` are
    /// those that somebody wants to change. The answer is a [`RulesPreview`].
    Preview { files: Vec<RuleFile>, about: Vec<String>, days: u32 },
    /// Starts these files in a home that doesn't exist, and runs the tests of those that it's about. The answer is
    /// [`RulesTried`].
    TryOut { files: Vec<RuleFile>, about: Vec<String> },
    /// How the devices are called in code. The answer is an [`InCode`].
    InCode,
    /// Where the home is and what time it is there, for the rules. The answer is empty.
    Place { place: Place },
    /// How the weather is at home, and the forecast, in the order of the time. Without hours, nobody knows. The answer is
    /// empty.
    Weather { hours: Vec<WeatherHour> },
    /// What electricity costs at home, in the order of the time: in the last weeks, now, and as far ahead as somebody knows
    /// it. Empty if nobody has said what the home pays. The answer is empty.
    Electricity { currency: String, prices: Vec<PriceSpan> },
    /// How much electricity each device used between two times, in so many columns of the same width. The answer is a list of
    /// [`Used`], without those that don't measure it.
    Used { from: Timestamp, to: Timestamp, columns: u32 },
    /// The rooms of the home and what is in them, for the rules. The answer is empty.
    Rooms { rooms: Rooms },
    /// How devices are that the hub reaches in another way, such as through a plugin. If they are `all`, the others are
    /// gone. What only the smart home knows about them comes as [`News::Guests`]. The answer is empty.
    Guests { guests: Vec<Guest>, all: bool },
    /// All appliances, which are lamps and other things that aren't smart themselves. The smart home has them from now on,
    /// also while the hub is gone. How each one is comes as a [`Row`] with the key [`Appliance::key`]. The answer is empty.
    Appliances { appliances: Vec<Appliance> },
    /// How it went with a [`News::Wish`]: why it didn't work, in words for people. The answer is empty.
    Did { wish: u64, problem: Option<String> },
    /// Somebody has set a guest in the hub, and not an automation. The answer is empty.
    ByHand { device: Uuid, command: Command },
    /// What there is in this backup of Home Assistant. The answer is an [`InBackup`](hub_protocol::house::InBackup).
    LookInto { backup: PathBuf },
    /// What Home Assistant has saved in this backup to connect with `service`, such as the token of an account: one object
    /// for each connection. Only the hub itself may see that.
    Saved { backup: PathBuf, service: String },
    /// What people called the devices of `service` in this backup, and where they were: a list of [`OldDevice`].
    Called { backup: PathBuf, service: String },
    /// Takes over the devices, the network and the history out of it. The file isn't needed any longer after the answer,
    /// which comes before all of the history is there. It is [`Imported`]. An older smart home only knows the first part of
    /// that, and a hub that only wants this doesn't ask for `all`.
    Import {
        backup: PathBuf,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all: bool,
    },
    /// For a backup: a copy of the files that the smart home has open, which nobody else can read then, in this empty
    /// folder. They have the same names there. The answer is empty.
    Copy { to: PathBuf },
}

/// Where the smart home has everything, in the folder of the hub.
pub const FOLDER: &str = "smart-home";
/// The files that it has open.
pub const OPEN_FILES: [&str; 2] = ["devices.redb", "history.redb"];
/// The folder in there with the keys of the networks.
pub const SAFE: &str = "safe";
/// One out of a backup, next to [`FOLDER`]. Its safe only opens with the recovery key, which the hub has.
pub const FROM_BACKUP: &str = "smart-home.from-backup";
/// The same after the hub has seen to that. The smart home puts it in its place, because it knows when nothing is open.
pub const RESTORED: &str = "smart-home.restored";

/// Something of the hub that a device gets from the hub's own computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Medium {
    /// The smart home knows at which address the device reaches this computer.
    pub port: u16,
    /// Begins with a slash.
    pub path: String,
    /// Such as `image/jpeg`.
    pub kind: String,
    /// Empty if it has none that people want to read.
    #[serde(default)]
    pub title: String,
}

/// Where a home is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// Latitude and longitude.
    pub at: Option<(f64, f64)>,
    /// Such as `Europe/Oslo`. Without it, the one of the computer counts.
    pub time_zone: Option<String>,
}

/// The picture of what is playing. The smart home gets it if it's on the device itself, and the hub if it's on the
/// internet, because the smart home has nothing to do with that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cover {
    /// The whole file, in Base64.
    File(String),
    /// Where it is. The device has said that, so it can be any address.
    Address(String),
}

/// A device that other apps see.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InOtherApps {
    /// The key of its [`Row`].
    pub row: String,
    /// What people call it in the hub.
    pub name: String,
}

/// The same as [`OtherApps`], and the devices by the keys of their rows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OtherAppsNow {
    #[serde(flatten)]
    pub now: OtherApps,
    #[serde(default)]
    pub rows: Vec<String>,
}

/// The floors and rooms of the home, as people have named them in the hub.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rooms {
    #[serde(flatten)]
    pub layout: Layout,
    /// Which room each part of a device is in, by the key of its [`Row`].
    pub places: BTreeMap<String, Uuid>,
}

/// Which software a device has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Software {
    pub device: Uuid,
    /// The numbers of its maker and of the product.
    pub made: (u16, u16),
    /// A higher one is newer.
    pub version: u32,
}

/// Newer software for a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub device: Uuid,
    pub number: u32,
    pub new: NewFirmware,
}

/// What the smart home says by itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "news", rename_all = "snake_case")]
pub enum News {
    /// All there is. Comes first.
    All { rows: Vec<Row> },
    /// These are new or have changed.
    Changed { rows: Vec<Row> },
    /// These are gone, by their keys.
    Gone { keys: Vec<String> },
    /// Something is new about a device that is only in [`Ask::Look`]. Not more often than once a second.
    Said { device: Uuid },
    /// Something is new in [`Ask::Network`], or it was asked a while ago. Comes once after each time that it was asked.
    Network,
    /// How far the device is that is being added. None if there is none.
    Adding { adding: Option<Adding> },
    /// Something is new in [`Ask::Nearby`].
    Nearby,
    /// Something is new in [`Ask::OtherApps`].
    OtherApps,
    /// Something is new in [`Ask::RulesNow`] about these files. Not more often than once a second.
    Rules { files: Vec<String> },
    /// Something is different about guests that only the smart home knows.
    Guests { guests: Vec<GuestNow> },
    /// An automation wants a guest to do something. The hub answers with [`Ask::Did`], which has the same number.
    Wish { wish: u64, device: Uuid, command: Command },
    /// A rule has something to say to somebody at home, or to everyone if it names nobody. It is told once.
    Message { file: String, whom: String, words: String },
    #[serde(other)]
    Other,
}

/// A part of a device as the hub shows it, such as one of two sockets. It becomes a
/// [`Device`](hub_protocol::house::Device) there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    /// Stays the same for good: the id of the device in the smart home, and then which part of it.
    pub key: String,
    pub name: String,
    pub kind: DeviceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// Where it was in the home that it comes from. That counts until somebody says something else in the hub.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor: Option<Floor>,
    /// The same for something that an automation makes, which knows the rooms of the hub.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub details: DeviceDetails,
    pub can: Vec<String>,
    pub careful: Vec<String>,
    pub reachable: bool,
}

/// The floor that a room is on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Floor {
    pub name: String,
    /// How high it is, from 0 for the one on the ground.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
}

/// A device of another service in Home Assistant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OldDevice {
    /// What the service calls it.
    pub name: String,
    /// What people called it there, if they did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub called: Option<String>,
    /// The name of the room that it was in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
}

/// A device that the hub reaches in another way, such as through a plugin. Automations use it like all others.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guest {
    /// Its id in the hub, which stays the same for good.
    pub id: Uuid,
    /// As the hub shows it.
    pub row: Row,
    /// What the hub reaches it with, such as `Home Assistant`.
    pub through: String,
}

/// How much electricity a part of a device used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Used {
    /// The one of its [`Row`].
    pub key: String,
    /// In kilowatt-hours, for each column. Nothing where nobody knows it.
    pub used: Vec<Option<f64>>,
}

impl Guest {
    /// The only part of each. What has several in its own system comes as several devices.
    pub const PART: u16 = 1;

    /// What its row is called in the smart home.
    pub fn key(id: Uuid) -> String {
        format!("{id}/{}", Self::PART)
    }
}

/// A lamp, a heater or something else that isn't smart itself, and what works it. The smart home makes a [`Row`] of how its
/// parts are, and has them do what somebody wants from it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appliance {
    /// Its id in the hub, which stays the same for good.
    pub id: Uuid,
    pub name: String,
    pub kind: DeviceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// The keys of the rows that it is made of.
    pub parts: Vec<String>,
}

impl Appliance {
    /// What its row is called in the smart home.
    pub fn key(id: Uuid) -> String {
        Guest::key(id)
    }
}

/// What the smart home knows about a [`Guest`] and the hub doesn't.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuestNow {
    pub id: Uuid,
    /// The value that says most about it over time, by its key in [`Ask::Graph`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<String>,
    /// Somebody set it by hand while an automation wants something else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_hand: Option<ByHand>,
    /// What somebody has planned for it. None if nothing can be, because it does nothing or the smart home is older.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub later: Option<Vec<Later>>,
}

/// A file with rules, as the smart home runs it. The hub has checked it and made JavaScript of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleFile {
    pub name: String,
    /// Another one for each change of the file.
    pub version: String,
    pub code: String,
    /// The other files that it uses, by name.
    pub imports: Vec<String>,
    /// The devices that it uses, by their names in code.
    pub devices: Vec<String>,
    /// The rooms and floors that it uses, in the same way.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub floors: Vec<String>,
    /// It belongs to somebody at home, and others don't learn of what it makes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_private: bool,
    /// Who that is. Files with the same belong to each other.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_by: Option<String>,
    /// The names of what it gives to other files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<String>,
}

impl RuleFile {
    /// Who may hear of what it makes. None is everyone at home.
    pub fn audience(&self) -> Option<&str> {
        // An older hub doesn't say whose it is, and then it's for nobody else.
        self.is_private.then(|| self.seen_by.as_deref().unwrap_or(&self.name))
    }
}

/// What the rules would have done with the last days, the way they are and with other files.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesPreview {
    pub from: Timestamp,
    pub to: Timestamp,
    /// It took too long, and there is nothing after this moment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<Timestamp>,
    pub rows: Vec<PreviewRow>,
    pub messages: Vec<PreviewMessage>,
    /// What went wrong in the files that somebody wants to change.
    pub problems: Vec<String>,
}

/// A part of a device that the files do something with, or that is different because of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewRow {
    pub key: String,
    pub name: String,
    pub kind: DeviceKind,
    pub unit: Option<String>,
    pub before: Vec<PreviewStep>,
    pub after: Vec<PreviewStep>,
}

/// How the tests of some files went.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesTried {
    pub tests: Vec<TriedTest>,
    /// Files that don't even start, with the reason.
    pub broken: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TriedTest {
    pub file: String,
    /// The sentence that says what should happen.
    pub words: String,
    /// Where in the code that runs, such as `rules/evening:12:3`.
    pub place: Option<String>,
    /// None if it has passed.
    pub problem: Option<TestProblem>,
}

/// Why a test didn't pass.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TestProblem {
    pub words: String,
    pub place: Option<String>,
    /// What the clocks in the test showed then, such as `21:05`.
    pub clock: String,
    /// What had happened until then, such as `21:00: Hall lamp: on`.
    pub happened: Vec<String>,
}

/// What the rules are doing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesNow {
    pub files: Vec<FileNow>,
    /// What they did last, the newest last.
    pub lines: Vec<RuleLine>,
}

/// What a file is doing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileNow {
    pub file: String,
    /// Why it doesn't run.
    pub problem: Option<String>,
    /// Each `whenever`, `once` and `keep` in it, and what it waits for, see `RuleNow` in `packages/home`.
    pub rules: Vec<Value>,
    /// What a private file makes, because nobody else learns of it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<Row>,
}

/// Something that a rule did, wrote down or failed with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleLine {
    pub at: Timestamp,
    pub file: Option<String>,
    /// Where in the code that runs, such as `rules/evening:12:3`.
    pub place: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_problem: bool,
    pub words: String,
    /// The part of a device that it told to do something, and what.
    pub row: Option<String>,
    pub command: Option<Command>,
}

/// How the devices are called in code.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InCode {
    pub names: BTreeMap<Uuid, String>,
    /// How code gets at each part of them, such as `powerStrip.plug1`, by the key of its [`Row`].
    pub parts: BTreeMap<String, String>,
    /// The module `devices`, for the check of the types.
    pub types: String,
    /// The same for rooms and floors. There, the hub knows the rest itself.
    pub rooms: BTreeMap<Uuid, String>,
    pub floors: BTreeMap<Uuid, String>,
}

/// What was in a backup and isn't a device, now with the devices that are here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Imported {
    Automations(Vec<OldAutomation>),
    /// Everything new in here has to be optional.
    All {
        #[serde(default)]
        automations: Vec<OldAutomation>,
        #[serde(default)]
        appliances: Vec<OldAppliance>,
    },
}

impl Imported {
    pub fn into_parts(self) -> (Vec<OldAutomation>, Vec<OldAppliance>) {
        match self {
            Self::Automations(automations) => (automations, Vec::new()),
            Self::All { automations, appliances } => (automations, appliances),
        }
    }
}

/// What goes over the line from the hub.
#[derive(Debug, Serialize, Deserialize)]
struct Asked {
    /// The answer has the same number.
    id: u64,
    /// As it is, because it can be something that only a newer hub asks.
    #[serde(flatten)]
    ask: Value,
}

/// What goes over the line from the smart home.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Told {
    Answer {
        id: u64,
        /// Why it didn't work, in words for people.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
        #[serde(default)]
        answer: Value,
    },
    News(News),
}
