//! Looking for anything in the hub, whichever part of it keeps it.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// What somebody looks for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Find {
    pub text: String,
    /// Only these kinds, such as `event` or `mail`. All of them if there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// Only what happens or was written in this time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// How many of the best to leave out, because somebody has seen them.
    #[serde(skip_serializing_if = "is_zero")]
    pub skip: u32,
    pub most: u32,
    /// The last word may not be complete, and the answer has to be quick.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_typing: bool,
}

fn is_zero(number: &u32) -> bool {
    *number == 0
}

/// A page of what was found, the best first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Finds {
    pub finds: Vec<Found>,
    /// How many there are on all pages.
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// The part of the hub that keeps it, such as `files`. Together with the id it says which thing it is.
    pub source: String,
    pub id: Uuid,
    /// What it is, such as `event`.
    pub kind: String,
    pub title: String,
    /// Where it belongs, such as the name of the calendar, or who wrote it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub within: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
    /// The page of a document, counted from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// What this part of it is called, or who wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The id of this part, such as the message in a conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<Uuid>,
    /// The words around what was found.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Where in the text the words of the question are, as bytes from and to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<(u32, u32)>,
    /// Only this person can see it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// How good it is, from 0 to 1.
    pub score: f32,
}
