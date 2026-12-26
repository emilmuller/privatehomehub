//! Pages that homes send each other as a copy.
//!
//! A home can also share a page that keeps running where it is. An add-on is the other way: the program goes along and
//! runs in the home that gets it, with what is there. Nothing of what the first home has kept with it goes along.
//!
//! Homes can also tell each other what they would like to have, see [`HomeRequest`]. Whoever builds it can send a copy.

use std::fmt;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{Audience, features::PrivateWord};

/// What hubs say they know when they can take an add-on.
pub const ADD_ONS: &str = "add-ons";

/// The newest way to write a [`Package`] that this hub knows.
pub const FORMAT: u32 = 1;

/// In bytes, as it travels.
pub const LARGEST_PACKAGE: usize = 512 * 1024;
pub const LONGEST_NOTE: usize = 1000;

/// A page the way it goes from home to home. It says how its tables look in words of its own, and never as commands for a
/// database, so whoever gets it decides what is made of that.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Package {
    /// See [`FORMAT`].
    pub format: u32,
    /// The same one for every version of a page.
    pub id: Uuid,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub program: String,
    #[serde(default)]
    pub elements: Vec<PackedElement>,
    #[serde(default)]
    pub tables: Vec<PackedTable>,
    /// What it calls its own things in `entities`.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// What it uses that is not its own.
    #[serde(default)]
    pub needs: Vec<Need>,
    /// What its programs import from npm, such as `three`, one list for each of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<Vec<String>>,
}

/// An element that a page uses, such as `<boarding-pass>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackedElement {
    pub name: String,
    pub tag: String,
    pub program: String,
    #[serde(default)]
    pub example: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackedTable {
    pub name: String,
    pub columns: Vec<PackedColumn>,
    /// The columns of the primary key.
    #[serde(default)]
    pub key: Vec<String>,
    #[serde(default)]
    pub unique: Vec<Vec<String>>,
    #[serde(default)]
    pub indexes: Vec<Vec<String>>,
    #[serde(default)]
    pub refers: Vec<Refers>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackedColumn {
    pub name: String,
    pub holds: Holds,
    /// It holds a list of these.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub many: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_first: Option<AtFirst>,
    /// The only texts that it can have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub one_of: Vec<String>,
}

/// What stands in a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Holds {
    Text,
    Integer,
    BigInteger,
    Numeric,
    Float,
    Boolean,
    Date,
    Time,
    /// A day and a time as clocks show it.
    DateTime,
    Moment,
    Interval,
    Id,
    Json,
}

/// What stands in a column if nobody says anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AtFirst {
    Now,
    Today,
    NewId,
    /// The next number.
    Counts,
    /// This, as PostgreSQL would write it.
    This(String),
}

/// Columns that name a row of another table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refers {
    pub columns: Vec<String>,
    /// One of the package, or one that every home has.
    pub table: String,
    pub to: Vec<String>,
    #[serde(default)]
    pub when_deleted: WhenDeleted,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhenDeleted {
    /// The row that is named cannot be deleted.
    #[default]
    Refuse,
    DeleteToo,
    Forget,
}

/// What an add-on can ask for. Everything else stays closed to it, and it doesn't find out that it is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    /// Their names.
    People,
    Birthdays,
    Calendar,
    ToDos,
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

/// Something that a page uses although it belongs to the home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Need {
    pub area: Area,
    /// Whether it also adds, changes and deletes.
    #[serde(default)]
    pub changes: bool,
}

/// Whether a page that needs this only works for everyone at home, because the people at home are not in what somebody has
/// for themselves.
pub fn is_for_everyone(needs: &[Need]) -> bool {
    needs.iter().any(|need| matches!(need.area, Area::People | Area::Birthdays))
}

/// What it is, for the middle of a sentence.
impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::People => "the names of the people at home",
            Self::Birthdays => "birthdays",
            Self::Calendar => "events in the calendar",
            Self::ToDos => "to-do lists",
            Self::Unknown => "something that this version of the hub doesn't have",
        })
    }
}

/// Such as “View and edit to-do lists”.
impl fmt::Display for Need {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", if self.changes { "View and edit" } else { "View" }, self.area)
    }
}

/// An add-on for whoever thinks about sending it, or about adding it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contents {
    pub name: String,
    pub icon: String,
    pub about: String,
    pub needs: Vec<Need>,
    /// The tables that it keeps, and what is in each of them.
    pub tables: Vec<TableWords>,
    /// What else it saves, such as plants.
    pub kinds: Vec<String>,
    /// The libraries that it comes with, such as `three`. The hub gets them from npm when somebody tries or adds it.
    #[serde(default)]
    pub libraries: Vec<String>,
    /// The code, for those who want to read it.
    pub program: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableWords {
    pub name: String,
    pub columns: Vec<String>,
}

/// What would leave the home.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sendable {
    pub contents: Contents,
    pub to: Vec<Recipient>,
    /// What only belongs in this home and is in there somewhere, such as a name.
    pub private: Vec<PrivateWord>,
    /// Says what this was, for [`SendAddOn`].
    pub mark: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    pub id: Uuid,
    pub name: String,
    /// Whether its hub knows what an add-on is.
    pub can_take_it: bool,
}

/// Sends a copy of a page to another home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendAddOn {
    pub screen: Uuid,
    pub home: Uuid,
    #[serde(default)]
    pub note: String,
    /// The one of the [`Sendable`] that somebody has looked at. Nothing else is sent.
    pub mark: String,
}

/// All add-ons of this home that somebody can see.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AddOns {
    /// The newest first.
    pub arrived: Vec<Arrived>,
    pub added: Vec<Added>,
}

/// One that another home has sent and that nobody has decided about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arrived {
    pub id: Uuid,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub from: String,
    pub note: String,
    pub at: Timestamp,
    pub needs: Vec<Need>,
    /// Why it cannot run here, in words for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The page on which this person is trying it, and since when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<Trial>,
    /// The add-on that it is a newer version of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates: Option<Updates>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    pub screen: Uuid,
    /// With a copy of what these people have.
    pub audience: Audience,
    pub since: Timestamp,
}

/// What a newer version would change here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Updates {
    pub screen: Uuid,
    pub audience: Audience,
    /// What it did not need before.
    pub new_needs: Vec<Need>,
    /// Somebody here has changed the page, and that would be replaced.
    pub is_changed_here: bool,
}

/// One that has arrived, for whoever decides about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub arrived: Arrived,
    pub contents: Contents,
    /// What it calls its own although things with this name are here already. It would see those, too.
    #[serde(default)]
    pub known_kinds: Vec<String>,
}

/// One that somebody has added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Added {
    pub screen: Uuid,
    pub name: String,
    pub icon: String,
    pub from: String,
    pub audience: Audience,
    pub needs: Vec<Need>,
    pub at: Timestamp,
}

/// Adds it for these people, or lets one person try it with what these people have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddAddOn {
    pub audience: Audience,
}
/// Something that another home would like to have. People there wrote it, and nobody here has checked it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeRequest {
    pub id: Uuid,
    /// The name of the home.
    pub from: String,
    pub title: String,
    /// What cannot be done there today. Can be empty.
    pub missing: String,
    /// How it could work. Can be empty.
    pub idea: String,
    pub at: Timestamp,
}

/// What other homes would like to have, and where a feature request of this home can go.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeRequests {
    pub arrived: Vec<HomeRequest>,
    pub to: Vec<Recipient>,
    /// What should not be in one of ours by accident, see [`crate::features::private_in`].
    pub private: Vec<PrivateWord>,
}

/// The text that somebody has read and wants to send.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendHomeRequest {
    pub home: Uuid,
    /// The feature request that it is about, so that a newer text takes the place of an older one there.
    pub request: Uuid,
    pub title: String,
    #[serde(default)]
    pub missing: String,
    #[serde(default)]
    pub idea: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismissHomeRequest {
    pub is_dismissed: bool,
}
