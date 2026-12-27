//! What is attached to something in the hub: files, photos, emails, pages and whatever else it keeps, and pages on the web.
//!
//! An attachment only refers to something. It is no copy, and lets nobody see more than they could without it.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Audience,
    search::{Found, Named},
};

/// What an app hears of in [`crate::Changed`] when something is attached or removed.
pub const ATTACHMENTS: &str = "attachments";

/// As many can be attached to one thing.
pub const MOST_ATTACHMENTS: usize = 200;

/// Something that can be attached. Whatever is attached once is not attached again.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Attachable {
    /// Something that the hub keeps. If it is renamed, moved or shared, or a newer version takes its place, this is still
    /// it.
    Thing(Named),
    /// A page on the web.
    Web {
        address: String,
        /// What it is called. Empty if nobody knows, and it makes no other page of it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        title: String,
    },
}

impl Attachable {
    pub fn file(id: Uuid) -> Self {
        Self::Thing(Named::file(id))
    }
}

/// What to attach to something, and what to remove from it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeAttachments {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<Attachable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<Attachable>,
}

impl ChangeAttachments {
    pub fn add(add: impl IntoIterator<Item = Attachable>) -> Self {
        Self { add: add.into_iter().collect(), remove: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }

    /// Undoes it.
    pub fn back(self) -> Self {
        Self { add: self.remove, remove: self.add }
    }
}

/// What whoever asks can see around something.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Attachments {
    /// In the order in which they were added.
    pub attachments: Vec<Attachment>,
    /// What it is attached to itself.
    #[serde(default)]
    pub attached_to: Vec<Found>,
}

/// Something that has attachments, for whoever takes their things along.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WithAttachments {
    pub thing: Found,
    /// In the order in which they were added.
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub what: Attached,
    /// Who can see that it is attached there: whoever sees both.
    pub audience: Audience,
    /// The person who added it, or for whom the assistant did.
    pub by: Option<Uuid>,
    #[serde(default)]
    pub by_assistant: bool,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Attached {
    /// What it is called now and who can see it.
    Thing(Box<Found>),
    Web {
        address: String,
        #[serde(default)]
        title: String,
    },
}

impl Attached {
    /// The same for attaching it somewhere else, or for removing it.
    pub fn itself(&self) -> Attachable {
        match self {
            Self::Thing(found) => Attachable::Thing(Named { source: found.source.clone(), id: found.id }),
            Self::Web { address, title } => Attachable::Web { address: address.clone(), title: title.clone() },
        }
    }

    /// Nothing for a page on the web.
    pub fn thing(&self) -> Option<&Found> {
        match self {
            Self::Thing(found) => Some(found),
            Self::Web { .. } => None,
        }
    }

    /// What it is called, or its address if nobody knows.
    pub fn name(&self) -> &str {
        match self {
            Self::Thing(found) => &found.title,
            Self::Web { address, title } if title.is_empty() => address,
            Self::Web { title, .. } => title,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_says_what_it_is() {
        let id = Uuid::from_u128(7);
        let file = serde_json::json!({ "type": "thing", "source": "files", "id": id });
        assert_eq!(serde_json::to_value(Attachable::file(id)).unwrap(), file);
        let page = serde_json::json!({ "type": "web", "address": "https://example.com" });
        let page: Attachable = serde_json::from_value(page).unwrap();
        assert_eq!(page, Attachable::Web { address: "https://example.com".into(), title: String::new() });
    }
}
