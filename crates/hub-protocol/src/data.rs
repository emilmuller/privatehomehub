//! A copy of everything that is in a database, for whoever takes their things out of the hub, and for the hub that they
//! bring them to.
//!
//! The people and the assistant decide what tables there are, so a copy says how each of them is made.
//!
//! An export has everything twice: in files that people and other programs can open, and once more in the folder
//! [`FOR_ANOTHER_HUB`], where nothing gets lost. `hub-export` writes both, and `hub-import` reads the second.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::{
    Audience, Bytes, History,
    mail::{Label, Rule, Template},
};

/// Grows when a hub that only knows the ones before could not read a copy any more.
pub const DATA_FORMAT: u32 = 1;

/// The folder in an export that only another hub reads.
pub const FOR_ANOTHER_HUB: &str = "For another hub";

/// What is in that folder: a [`DataCopy`] for each group of people in the folder [`DATA`], a [`ChatCopy`] for each chat
/// with the assistant in the folder [`ASSISTANT`], [`FilesCopy`], a list of [`WikiPage`](crate::wiki::WikiPage)s, what
/// belongs to a page as a list of [`WikiFileCopy`](crate::wiki::WikiFileCopy)s for each in the folder [`WIKI_FILES`], a
/// list of [`Post`](crate::Post)s, a list of [`Schedule`](crate::ai::Schedule)s, a [`MailCopy`], a list of
/// [`MessagesCopy`]s, and a list of everything [`WithAttachments`](crate::attachments::WithAttachments).
pub const DATA: &str = "Data";
pub const ASSISTANT: &str = "Assistant";
pub const FILES: &str = "Files.json";
pub const WIKI: &str = "Wiki.json";
pub const WIKI_FILES: &str = "Wiki files";
pub const POSTS: &str = "Posts.json";
pub const TASKS: &str = "Scheduled tasks.json";
pub const MAIL: &str = "Mail.json";
pub const MESSAGES: &str = "Messages.json";
pub const ATTACHED: &str = "Attachments.json";

/// The files of an export, with what the hub knows about them that they do not say themselves.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FilesCopy {
    /// The folder at the top with what only this person could see.
    pub own: String,
    pub folders: Vec<FolderCopy>,
    pub files: Vec<FileCopy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderCopy {
    /// From the folder of the export on, with `/` between folders. The first one says who could see it.
    pub path: String,
    /// See [`NewFolder`](crate::NewFolder).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_out_of_photos: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileCopy {
    /// Its id in the hub that it comes from. Other things refer to it.
    pub id: Uuid,
    pub path: String,
    /// Set for what is among the photos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<History>,
}

/// What one database holds, such as that of everyone at home.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataCopy {
    pub format: u32,
    /// Whose copy it is. In another hub, this is whoever brings it.
    pub person: Uuid,
    /// Who could see it.
    pub audience: Audience,
    /// Statements that make what the tables are made of: functions and lists of words.
    #[serde(default)]
    pub parts: Vec<String>,
    pub tables: Vec<TableCopy>,
    /// Statements that make what is made of the tables, such as views.
    #[serde(default)]
    pub on_top: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableCopy {
    pub name: String,
    /// What it is for, for people and for the assistant.
    #[serde(default)]
    pub about: String,
    pub columns: Vec<ColumnCopy>,
    /// Statements that say what has to be true of its rows. Only for a hub that does not have this table.
    #[serde(default)]
    pub rules: Vec<String>,
    /// Each as an object. They stay the text that PostgreSQL wrote, because numbers can have more digits than Rust keeps.
    pub rows: Vec<Box<RawValue>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnCopy {
    pub name: String,
    /// The same as PostgreSQL says it, such as `"due" date`.
    pub made: String,
}

/// A chat with the assistant as it is now. Earlier versions of it stay behind, and so do the instructions, which are
/// those of the hub that it is in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatCopy {
    pub format: u32,
    /// Stays the same in another hub, which knows by it what it has already.
    pub id: Uuid,
    pub title: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Uuid>,
    /// For a helper, the calls that gave it something to do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    /// For a helper that began with everything that its chat knew, the last entry of that. It is in the chat, or in what
    /// stayed behind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knows_until: Option<Uuid>,
    /// The oldest first.
    pub entries: Vec<EntryCopy>,
    /// What was too large for the entries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<KeptCopy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<ChatCopy>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryCopy {
    pub id: Uuid,
    pub at: Timestamp,
    /// The way the hub stores it.
    pub body: Box<RawValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptCopy {
    pub id: Uuid,
    pub media_type: String,
    pub content: Bytes,
}

/// What a file with messages does not say. It is written for people and other programs, in a format that others made up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagesCopy {
    /// From the folder of the export on.
    pub path: String,
    pub title: String,
    pub is_group: bool,
    /// Where people wrote them, such as `WhatsApp`.
    pub service: String,
}

/// What somebody has set up for their email. The email itself stays with whoever they have their mailboxes at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailCopy {
    pub labels: Vec<Label>,
    /// In the order in which they were made.
    pub rules: Vec<Rule>,
    pub templates: Vec<Template>,
    /// Rules know mailboxes and folders by ids that mean nothing in another hub.
    pub mailboxes: Vec<MailboxCopy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxCopy {
    pub id: Uuid,
    pub address: String,
    #[serde(default)]
    pub folders: BTreeMap<Uuid, String>,
}

/// What came of bringing a [`DataCopy`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroughtData {
    /// Rows that are new here.
    pub new: u64,
    /// What stayed behind, in words for the person.
    #[serde(default)]
    pub left_out: Vec<String>,
}

/// What came of bringing a [`MailCopy`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroughtMail {
    /// Labels, rules and templates that are new here.
    pub new: u64,
    #[serde(default)]
    pub left_out: Vec<LeftOut>,
}

/// Something that stayed behind, in words for the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub what: String,
    pub why: String,
}
