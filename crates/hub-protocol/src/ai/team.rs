//! Who works on something together, and when each of them did what.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Helper;

/// A conversation with its helpers, and with the other conversations that it exchanged messages with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Team {
    /// The conversation itself comes first, then its helpers in the order in which it started them, then the others.
    pub members: Vec<Member>,
    /// What they said to each other, the oldest first.
    pub messages: Vec<Passed>,
    /// The clock of the hub, which all of these times are from. The one of a computer can be wrong.
    pub now: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    /// How far it is, also of a conversation that is nobody's helper.
    pub is: Helper,
    /// The last that it said, in short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// Its plan, the way that a [`WorkPlan`](crate::plan::WorkPlan) is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// The oldest first. Only the last one can still go on.
    #[serde(default)]
    pub spans: Vec<Span>,
}

/// What a member of a [`Team`] did for a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub what: SpanKind,
    /// What it did then. Several can run at the same time. Empty while it thinks or writes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<SpanStep>,
    pub from: Timestamp,
    /// None while it goes on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// Where it is in the conversation. None until that is written down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpanStep {
    /// The name of the tool.
    pub tool: String,
    /// For people, such as `Reading Contract.pdf`.
    pub title: String,
    /// What it opened, up to the first slash, such as `mail` or `https:`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    /// Its model decides what comes next.
    Thinks,
    /// Its model writes an answer.
    Writes,
    /// It uses tools.
    Works,
    /// The same, and one of them failed.
    Fails,
    /// It waits for a person.
    Waits,
    #[serde(other)]
    Other,
}

/// A message from one member of a [`Team`] to another one: a task, a word on the way, or what came out of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passed {
    /// The conversation that sent it. None if the person wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Uuid>,
    pub to: Uuid,
    pub at: Timestamp,
    /// The beginning of it.
    pub text: String,
    /// Where it is in the conversation that got it.
    pub entry: Uuid,
}
