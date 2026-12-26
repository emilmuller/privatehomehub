//! A copy of everything that is in a database, for whoever takes their things out of the hub, and for the hub that they
//! bring them to.
//!
//! The people and the assistant decide what tables there are, so a copy says how each of them is made.
//!
//! An export has everything twice: in files that people and other programs can open, and once more in the folder
//! [`FOR_ANOTHER_HUB`], where nothing gets lost. `hub-export` writes both, and `hub-import` reads the second.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::{Audience, History};

/// Grows when a hub that only knows the ones before could not read a copy any more.
pub const DATA_FORMAT: u32 = 1;

/// The folder in an export that only another hub reads.
pub const FOR_ANOTHER_HUB: &str = "For another hub";

/// What is in that folder: a [`DataCopy`] for each group of people in the folder [`DATA`], [`FilesCopy`], a list of
/// [`WikiPage`](crate::wiki::WikiPage)s, and a list of
/// [`Post`](crate::Post)s.
pub const DATA: &str = "Data";
pub const FILES: &str = "Files.json";
pub const WIKI: &str = "Wiki.json";
pub const POSTS: &str = "Posts.json";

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

/// What came of bringing a copy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroughtData {
    /// Rows that are new here.
    pub new: u64,
    /// What stayed behind, in words for the person.
    #[serde(default)]
    pub left_out: Vec<String>,
}
