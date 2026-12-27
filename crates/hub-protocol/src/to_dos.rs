//! What somebody has to do. It is on a list of the page To-do, and whatever else shows it looks there. So a tick counts
//! everywhere at once.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, notices::Thing};

/// How a task is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
    pub is_done: bool,
}

/// A task with its place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub id: Uuid,
    #[serde(flatten)]
    pub task: Task,
    /// Who has to do it. Nobody in particular if it is empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub who: Vec<Uuid>,
    pub list: String,
    pub audience: Audience,
    /// What it is about, for whoever asked for the tasks of a [`Thing`]. It can be a part of that, such as one message in a
    /// conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<Thing>,
    /// The hub found it there by itself, so it can be wrong. Also only for whoever asked for the tasks of a thing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_found: bool,
}

/// A list that somebody can add to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskList {
    pub id: Uuid,
    pub name: String,
    pub kind: ListKind,
    pub audience: Audience,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Tasks,
    Shopping,
}

/// What a task is about, so that people can go back to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub thing: Thing,
    /// What people know it by, such as who sent the email or the name of the file.
    pub title: String,
    /// Who can open it. Others who see the task do not hear of it.
    pub audience: Audience,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewTask {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
    /// What else matters for it, such as where to pay.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Who has to do it. Only a list that everyone at home sees has a use for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<Uuid>,
    /// One of the [`TaskList`]s. `None` for the first one that only whoever adds it sees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// Says that something the hub found is nothing to do, or that it is after all.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct JudgeTask {
    pub is_wrong: bool,
}

/// Marks a task as done, or not any more.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TickTask {
    pub is_done: bool,
}
