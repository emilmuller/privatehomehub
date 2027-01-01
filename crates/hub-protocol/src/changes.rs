//! What people and the assistant have changed lately.

use jiff::{
    Timestamp,
    civil::{Date, DateTime},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use hub_words::Region;

use crate::{Audience, Person};

/// What an app hears of in [`crate::Changed`] when there is a new one.
pub const CHANGES: &str = "changes";

/// A part of all changes, with the newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes {
    pub changes: Vec<Change>,
    /// Ask for the ones before this. `None` if there are no more.
    pub next: Option<Timestamp>,
}

/// Everything that somebody changed at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub id: Uuid,
    pub at: Timestamp,
    /// Who did it, or for whom the assistant did it. `None` for somebody in another home, and for what the assistant does
    /// for everyone.
    pub by: Option<Person>,
    pub by_assistant: bool,
    /// What their home is called, for somebody in another one.
    #[serde(default)]
    pub home: Option<String>,
    /// Whether only this person sees it.
    pub audience: Audience,
    /// What matters most comes first.
    pub things: Vec<ChangedThing>,
    /// How many there are besides those.
    pub more: usize,
    pub undone: Option<UndoneBy>,
    /// Whether this person can undo it, or do it again.
    pub can_undo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoneBy {
    pub by: Option<Person>,
    pub at: Timestamp,
}

/// What the hub answers when somebody deletes something that they can restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedBy {
    /// Undoing it restores everything.
    pub change: Uuid,
}

/// Something that is there now, or was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedThing {
    pub id: Option<Uuid>,
    /// Such as `event`, or whatever the assistant made up.
    pub kind: String,
    /// Empty if it has none.
    pub name: String,
    pub how: How,
    pub fields: Vec<Field>,
}

impl ChangedThing {
    pub fn new(how: How, kind: &str, id: Uuid, name: impl Into<String>) -> Self {
        Self { id: Some(id), kind: kind.into(), name: name.into(), how, fields: Vec::new() }
    }

    /// The part of the hub that keeps it. Together with the id it says which thing it is. Everything that the hub has no
    /// other place for is in the databases of the home.
    pub fn source(&self) -> &'static str {
        match self.kind.as_str() {
            "file" | "folder" | "photo" | "video" | "album" => "files",
            "mail" | "rule" | "label" | "template" => "mail",
            "wiki" | "skill" | "instructions" => "wiki",
            "memo" => "memos",
            "post" | "note" | "comment" => "posts",
            "conversation" => "conversations",
            "scheduled_task" => "tasks",
            _ => "home",
        }
    }

    /// What is different about it, unless nothing is.
    pub fn with(mut self, name: &str, was: impl Into<Option<Said>>, became: impl Into<Option<Said>>) -> Self {
        let field = Field { name: name.into(), was: was.into(), became: became.into() };
        self.fields.extend((field.was != field.became).then_some(field));
        self
    }
}

/// Whether the hub can read such a thing out to whoever wants to see all that there is about it. Everything that people or
/// the assistant write down has that. These are only kept: they can have a page of their own in the app, or none.
pub fn has_entry(source: &str, kind: &str) -> bool {
    !matches!(
        (source, kind),
        ("home", "automation" | "page" | "app menu") | ("mail", "rule" | "label" | "template") | ("posts", "comment")
    )
}

impl From<&str> for Said {
    fn from(text: &str) -> Self {
        Self::Text(text.into())
    }
}

impl From<String> for Said {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Added,
    Changed,
    Deleted,
}

/// What it says now, and what it said before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// For people, such as `Start`.
    pub name: String,
    pub was: Option<Said>,
    /// Neither is there if it cannot be said in a few words.
    pub became: Option<Said>,
}

impl Field {
    /// All of it in one line, such as `Start: 6 January at 14:15 → 7 January at 10:00`.
    pub fn told(&self, region: &Region) -> String {
        let name = &self.name;
        match (&self.was, &self.became) {
            (Some(was), Some(became)) => format!("{name}: {} → {}", was.told(region), became.told(region)),
            (None, Some(became)) => format!("{name}: {}", became.told(region)),
            (Some(was), None) => format!("{name}: {} (removed)", was.told(region)),
            (None, None) => format!("{name} changed"),
        }
    }
}

/// Something that people can read, the way they want to see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Said {
    Text(String),
    Day(Date),
    /// In the time zone of whoever asked.
    Time(DateTime),
}

impl Said {
    pub fn told(&self, region: &Region) -> String {
        match self {
            Self::Text(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
            Self::Day(day) => day.strftime("%-d %B %Y").to_string(),
            Self::Time(at) => format!("{} at {}", at.strftime("%-d %B"), region.time(at.time())),
        }
    }
}

/// What came of undoing something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reverted {
    /// How many parts of it stayed, because somebody has changed them since.
    pub stayed: usize,
}
