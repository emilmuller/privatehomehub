//! What the numbers of Matter mean.
//!
//! A device says that its attribute 0 of cluster 0x402 is 2150. [`Standard`] knows that this is the measured value of a
//! temperature measurement, and [`Cluster::read`] makes 21.5 °C out of it. All of the standard is in here, so a device
//! of any type can be shown and used, also one that nobody has thought of. What isn't in the standard keeps its
//! numbers.
//!
//! The data is in `standard.json`, which `tools/matter-standard` makes.

mod meaning;
mod unit;
mod value;

use std::{collections::BTreeMap, sync::LazyLock};

use serde::Deserialize;

pub use meaning::{Meaning, split, words};
pub use unit::{Scale, Unit};
pub use value::Value;

/// All that the standard has.
#[derive(Debug, Deserialize)]
#[serde(from = "File")]
pub struct Standard {
    clusters: BTreeMap<u32, Cluster>,
    types: BTreeMap<String, Parts>,
    device_types: BTreeMap<u32, DeviceType>,
    tags: BTreeMap<u8, Tags>,
}

#[derive(Deserialize)]
struct File {
    clusters: Vec<Cluster>,
    types: BTreeMap<String, Parts>,
    device_types: Vec<DeviceType>,
    tags: Vec<Tags>,
}

impl From<File> for Standard {
    fn from(file: File) -> Self {
        Self {
            clusters: file.clusters.into_iter().map(|one| (one.id, one)).collect(),
            types: file.types,
            device_types: file.device_types.into_iter().map(|one| (one.id, one)).collect(),
            tags: file.tags.into_iter().map(|one| (one.id, one)).collect(),
        }
    }
}

impl Standard {
    pub fn get() -> &'static Self {
        static STANDARD: LazyLock<Standard> = LazyLock::new(|| {
            #[expect(clippy::expect_used, reason = "The file is part of the program, and a test reads it")]
            serde_json::from_str(include_str!("standard.json")).expect("the standard can be read")
        });
        &STANDARD
    }

    pub fn cluster(&self, id: u32) -> Option<&Cluster> {
        self.clusters.get(&id)
    }

    pub fn clusters(&self) -> impl Iterator<Item = &Cluster> {
        self.clusters.values()
    }

    /// The choices, flags or fields that a [`Kind::OneOf`] has.
    pub fn parts(&self, name: &str) -> Option<&Parts> {
        self.types.get(name)
    }

    pub fn device_type(&self, id: u32) -> Option<&DeviceType> {
        self.device_types.get(&id)
    }

    pub fn device_types(&self) -> impl Iterator<Item = &DeviceType> {
        self.device_types.values()
    }

    /// What a part of a device says it is for, such as the left or the right one of two buttons.
    pub fn tag(&self, namespace: u8, tag: u8) -> Option<&str> {
        self.tags.get(&namespace)?.tags.get(&tag).map(String::as_str)
    }
}

/// Something that a part of a device can do, such as being switched, with everything that belongs to it.
#[derive(Debug, Deserialize)]
pub struct Cluster {
    pub id: u32,
    pub name: String,
    /// It is there to run the device or the network, and not for people.
    #[serde(default)]
    pub is_utility: bool,
    #[serde(default)]
    pub features: Vec<Flag>,
    pub attributes: Vec<Field>,
    pub commands: Vec<Command>,
    pub events: Vec<Event>,
}

impl Cluster {
    pub fn attribute(&self, id: u32) -> Option<&Field> {
        self.attributes.iter().find(|one| one.id == id)
    }

    pub fn command(&self, id: u32) -> Option<&Command> {
        self.commands.iter().find(|one| one.id == id)
    }

    pub fn event(&self, id: u32) -> Option<&Event> {
        self.events.iter().find(|one| one.id == id)
    }

    /// Whether some of its values change without the device saying so.
    pub fn has_silent(&self) -> bool {
        self.attributes.iter().any(|attribute| attribute.is_silent)
    }

    /// What the value of an attribute means.
    pub fn read(&self, attribute: u32, value: &Value) -> Meaning {
        let kind = self.attribute(attribute).map_or(&Kind::Anything, |attribute| &attribute.kind);
        Meaning::read(kind, value)
    }
}

/// An attribute, or a part of a command, an event or a bigger value.
#[derive(Debug, Deserialize)]
pub struct Field {
    pub id: u32,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    /// It can be negative, and devices want such numbers written in another way.
    #[serde(default)]
    pub is_signed: bool,
    #[serde(default)]
    pub can_be_null: bool,
    #[serde(default)]
    pub is_optional: bool,
    /// Only for attributes: it can be written, or stays the same for as long as the device has this version.
    #[serde(default)]
    pub can_be_changed: bool,
    #[serde(default)]
    pub is_fixed: bool,
    /// Only for attributes: it changes without the device saying so, as a counter does.
    #[serde(default)]
    pub is_silent: bool,
    /// What values are allowed, in the words of the standard, such as `0 to 254`. The numbers are those that are sent.
    pub limits: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Command {
    pub id: u32,
    pub name: String,
    pub fields: Vec<Field>,
    /// It has to be confirmed at once, so that nobody can keep it and send it later. Locks want that.
    #[serde(default)]
    pub is_timed: bool,
    /// What the device says to it, if it's more than that it has worked.
    pub answer: Option<Vec<Field>>,
}

#[derive(Debug, Deserialize)]
pub struct Event {
    pub id: u32,
    pub name: String,
    pub fields: Vec<Field>,
}

/// What a value is.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    YesOrNo,
    Whole,
    Number,
    Text,
    Bytes,
    Measured(Unit, Scale),
    Time(Since),
    NumberOf(Thing),
    /// Has [`Parts`].
    OneOf(String),
    List(Box<Self>),
    Anything,
}

/// What a point in time is counted from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Since {
    #[serde(rename = "seconds_since_2000")]
    SecondsSince2000,
    #[serde(rename = "microseconds_since_2000")]
    MicrosecondsSince2000,
    #[serde(rename = "milliseconds_since_1970")]
    MillisecondsSince1970,
}

/// What a number can stand for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Thing {
    Cluster,
    DeviceType,
    Part,
    Device,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Parts {
    /// It is one of these.
    Choices(BTreeMap<u32, String>),
    /// Any of these can be so at the same time.
    Flags(Vec<Flag>),
    Fields(Vec<Field>),
}

#[derive(Debug, Deserialize)]
pub struct Flag {
    pub bit: u8,
    /// The last bit, if it has more than one and is a number.
    pub to: Option<u8>,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct DeviceType {
    pub id: u32,
    pub name: String,
    /// Says something about a device that has another type as well, such as that it has a battery.
    #[serde(default)]
    pub is_utility: bool,
    /// The clusters that belong to it. A device doesn't need to have all of them.
    pub clusters: Vec<u32>,
}

#[derive(Debug, Deserialize)]
struct Tags {
    id: u8,
    tags: BTreeMap<u8, String>,
}
