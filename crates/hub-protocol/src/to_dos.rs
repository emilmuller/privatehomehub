//! What somebody has to do. It is on a list of the page To-do, and whatever else shows it looks there. So a tick counts
//! everywhere at once.

use jiff::civil::{Date, Time};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::{Audience, calendar::TaskRepeat, notices::Thing, screens::Turns};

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
    /// The page that shows it. The same page can also fill a calendar, see [`fills`](crate::screens::fills).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<Uuid>,
    /// What is on it anyway, such as `milk`, and with a space at the end the words before that, such as `buy `. Whoever
    /// types one of these means this list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// The names of the tasks that are or were on it, in lower case. The same task belongs there again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<String>,
    /// The names of everything on it that is not done yet, in lower case.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
    /// It is for one trip. Only whoever asks for packing lists as well gets these.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_for_packing: bool,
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
    /// When on that day, for something that somebody wants to be reminded of then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<Time>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<TaskRepeat>,
    /// What else matters for it, such as where to pay.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Who has to do it. Only a list that everyone at home sees has a use for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<Uuid>,
    /// The same for more than one person, in the order in which they take turns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<Turns>,
    /// One of the [`TaskList`]s. `None` for the first one that only whoever adds it sees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// A list that is not there yet, with what is on it from the beginning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewList {
    pub audience: Audience,
    pub name: String,
    #[serde(default)]
    pub kind: NewListKind,
    /// The name alone is enough for each of them.
    #[serde(default, deserialize_with = "tasks", skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<NewTask>,
    /// For a packing list: the trip in the calendar, which says when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Uuid>,
    /// The day they leave, if the trip is not in the calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts: Option<Date>,
    /// The day they come back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<Date>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewListKind {
    #[default]
    Tasks,
    Shopping,
    Packing,
}

fn tasks<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<NewTask>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Given {
        Name(String),
        Task(NewTask),
    }
    let all = Vec::<Given>::deserialize(from)?;
    let task = |given| match given {
        Given::Name(name) => NewTask { name, ..NewTask::default() },
        Given::Task(task) => task,
    };
    Ok(all.into_iter().map(task).collect())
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
