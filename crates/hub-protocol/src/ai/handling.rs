//! What the assistant takes care of by itself when something comes in, such as a new email.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{AiChoice, TaskRun};
use crate::{File, notices::Thing};

/// How the assistant handles what comes in at one place, such as a mailbox.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Handling {
    pub is_on: bool,
    /// What came in before that is left alone.
    #[serde(default)]
    pub since: Option<Timestamp>,
    /// Why it has stopped by itself.
    #[serde(default)]
    pub problem: Option<String>,
    /// What it has cost in the last 30 days.
    #[serde(default)]
    pub dollars: f64,
    /// Who gets to read what comes in: the model that decides about it, and the one that does the work. Empty without an AI.
    #[serde(default)]
    pub models: Vec<AiChoice>,
    /// What has come in lately, the newest first.
    #[serde(default)]
    pub handled: Vec<Handled>,
    /// The files among them, as they are now, so that people see where each one is. Those that are gone for good are
    /// missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
}

/// Something that came in, and what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handled {
    pub id: Uuid,
    /// What opens when somebody wants to see it.
    pub thing: Thing,
    pub from: String,
    pub title: String,
    pub at: Timestamp,
    pub outcome: Outcome,
    /// Why the assistant decided that, for the person.
    pub why: String,
    /// The model that decided it. None if the hub did, or if nobody has yet.
    #[serde(default)]
    pub model: Option<AiChoice>,
    /// What the model got to read for that, for whoever wants to see it.
    #[serde(default)]
    pub request: Option<Uuid>,
    /// What the person was told because of it.
    #[serde(default)]
    pub told: Option<Told>,
    /// The assistant could not be reached in time, so the hub said that it came, like without the assistant.
    #[serde(default)]
    pub is_announced: bool,
    #[serde(default)]
    pub reading: Reading,
    /// What the assistant did with it, if there was something to do.
    #[serde(default)]
    pub run: Option<TaskRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The assistant has not looked at it yet.
    Waiting,
    /// Nothing that the person has to hear of right away.
    Nothing,
    /// The person was told, and there was nothing else to do.
    Told,
    /// The assistant works on it, or has done so.
    Work,
}

/// Whether it still looks new where it came in, such as an email that is unread.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    /// The assistant has left that to the person.
    #[default]
    Untouched,
    /// The assistant has marked it as read.
    Marked,
    /// It did, but the person marked it as unread again. It leaves similar ones unread from then on.
    UnreadAgain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    pub title: String,
    pub text: String,
}

/// What a notification is about, if it is about something that came in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameFrom {
    pub thing: Thing,
    /// Who it is from.
    pub from: String,
}
