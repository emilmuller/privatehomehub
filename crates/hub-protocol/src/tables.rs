//! The tables of the databases, as the wiki shows them.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, Person, wiki::WikiSource};

/// A table without its rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCard {
    pub of: Audience,
    /// As the database calls it, such as `boiler_services`.
    pub name: String,
    /// The same for people.
    pub title: String,
    /// What it is for. Empty if nobody has said that.
    pub about: String,
    /// Not exact if there are very many.
    pub rows: u64,
    /// Every hub has it, and an app of its own to change what is in there, such as the calendar for events.
    pub is_from_hub: bool,
    /// The page of the wiki that says how to use it.
    #[serde(default)]
    pub page: Option<Uuid>,
}

impl TableCard {
    /// What people read instead of the name of a table or a column: `next_service` is “Next service”.
    pub fn title_of(name: &str) -> String {
        let words = name.replace('_', " ");
        let mut letters = words.trim().chars();
        letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
    }
}

/// A part of a table, with everything that somebody needs to change it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRows {
    pub card: TableCard,
    pub columns: Vec<TableColumn>,
    pub rows: Vec<TableRow>,
    /// How many there are with what somebody looks for, on all pages.
    pub count: u64,
    pub can_change: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    pub name: String,
    pub title: String,
    /// What it means. Empty if nobody has said that.
    pub about: String,
    pub kind: ColumnKind,
    /// A new row needs something here.
    pub is_required: bool,
    /// The database fills it in, and nobody can change it.
    pub is_fixed: bool,
    /// The database fills it in if nobody does.
    #[serde(default)]
    pub has_default: bool,
    /// What can stand here, if there are only a few things. For a [`Thing`](ColumnKind::Thing) there can be others too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<TableCell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Text,
    Number,
    YesOrNo,
    Date,
    Time,
    /// A date with a time.
    Moment,
    /// A person or another thing of the home, by its id.
    Thing,
    /// Something that only a program would write, such as JSON.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    /// What tells it from all others. Empty if nothing does, and then nobody can change it.
    pub key: Vec<String>,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCell {
    /// As the database writes it. Nothing if nobody knows it.
    pub is: Option<String>,
    /// As people read it, if that is different.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads: Option<String>,
    /// This is only its beginning, because it is very long.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_cut: bool,
}

impl TableCell {
    pub fn reads(&self) -> &str {
        self.reads.as_deref().or(self.is.as_deref()).unwrap_or_default()
    }
}

/// Where some values of a row are from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowOrigin {
    /// The columns with these values, as people read them. Empty if it is all of the row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    /// What says so. Nothing if nobody has named anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<WikiSource>,
    /// The words there that say it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    /// Who wrote it into the table, or for whom the assistant did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Person>,
    #[serde(default)]
    pub by_assistant: bool,
    pub at: Timestamp,
}

/// Which rows of a table somebody wants to see.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableView {
    /// The rows before these.
    #[serde(default)]
    pub from: u64,
    /// Only those with these words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub find: String,
    /// The column that they are in the order of. The newest come first otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default)]
    pub descending: bool,
    /// How many of them, up to [`MOST_TABLE_ROWS`]. Otherwise it is [`TABLE_ROWS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<u64>,
}

/// How many rows come at once.
pub const TABLE_ROWS: u64 = 100;

/// Somebody who has gone far down in a table gets as many again when something in it changes.
pub const MOST_TABLE_ROWS: u64 = 2_000;

/// One change to a table by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum TableChange {
    /// What is left out gets what the database says.
    Add {
        cells: Vec<NewCell>,
    },
    /// Changes some values of a row.
    Set {
        key: Vec<String>,
        cells: Vec<ChangedCell>,
    },
    Remove {
        key: Vec<String>,
    },
    /// What a column means, or the whole table without one.
    Explain {
        column: Option<String>,
        about: String,
    },
}

/// What came of a change by hand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableChanged {
    /// To undo it. A new meaning has none, and is changed back like any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deed: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewCell {
    pub column: String,
    /// The way somebody has written it. Nothing if nobody knows it. For a thing, this is its id or its name.
    pub is: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedCell {
    /// What stood there, so that nothing gets lost that somebody else wrote in the meantime.
    pub was: Option<String>,
    #[serde(flatten)]
    pub now: NewCell,
}
