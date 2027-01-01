//! What happened at home and why: what people changed, what the assistant did, and what the hub does automatically.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, Person, ai::Made, changes::Change};

/// What an app hears of in [`crate::Changed`] when there is something new, besides [`crate::changes::CHANGES`].
pub const ACTIVITY: &str = "activity";

/// A part of all that happened, with the newest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub items: Vec<Item>,
    /// Ask for what was before this. `None` if there is no more.
    pub next: Option<Timestamp>,
}

/// Which part of it somebody wants to see.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    #[default]
    Everything,
    People,
    Assistant,
    Hub,
    /// Only what was sent outside of the home.
    Outside,
}

/// An app, for whoever only wants to see what happened there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Calendar,
    ToDo,
    People,
    Mail,
    /// Photos too.
    Files,
    Posts,
    Wiki,
    /// What the assistant goes by: the instructions and the skills.
    Assistant,
    /// What the house does automatically.
    SmartHome,
    /// The app itself: its pages, and those that the assistant made.
    App,
}

impl Area {
    pub const ALL: [Self; 10] = [
        Self::Calendar,
        Self::ToDo,
        Self::People,
        Self::Mail,
        Self::Files,
        Self::Posts,
        Self::Wiki,
        Self::Assistant,
        Self::SmartHome,
        Self::App,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Calendar => "Calendar",
            Self::ToDo => "To-do",
            Self::People => "People",
            Self::Mail => "Mail",
            Self::Files => "Files and photos",
            Self::Posts => "Posts",
            Self::Wiki => "Wiki",
            Self::Assistant => "Instructions and skills",
            Self::SmartHome => "Smart home",
            Self::App => "Pages of the app",
        }
    }

    /// As it is in an address.
    pub fn id(self) -> &'static str {
        match self {
            Self::Calendar => "calendar",
            Self::ToDo => "to_do",
            Self::People => "people",
            Self::Mail => "mail",
            Self::Files => "files",
            Self::Posts => "posts",
            Self::Wiki => "wiki",
            Self::Assistant => "assistant",
            Self::SmartHome => "smart_home",
            Self::App => "app",
        }
    }
}

/// One thing that happened. What happens again and again is one of them for each day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: Uuid,
    /// The last time.
    pub at: Timestamp,
    /// The first time that day. An older hub does not say it.
    #[serde(default)]
    pub began: Option<Timestamp>,
    pub by: By,
    /// Who did it, or for whom the assistant did it.
    pub person: Option<Person>,
    /// Empty if it is nothing but the changes.
    pub title: String,
    /// How often it happened that day.
    pub times: u32,
    /// How many there were of what it is about, all in all.
    #[serde(default)]
    pub amount: Option<Amount>,
    pub state: State,
    /// What went wrong, or what it waits for.
    pub status: Option<String>,
    /// When it goes on by itself.
    pub next_at: Option<Timestamp>,
    pub reason: Option<String>,
    /// Who sees this. What it changed can be visible to others.
    pub audience: Audience,
    pub sources: Vec<String>,
    pub changes: Vec<Change>,
    /// Each with everything that it was asked for this.
    pub models: Vec<Made>,
    /// `None` if nobody knows, such as for what people do themselves.
    pub sent: Option<Vec<Sent>>,
    /// The chat with the assistant in which it happened.
    pub conversation: Option<Uuid>,
    /// How many requests to a model can be looked at, see [`ModelRequest`].
    pub requests: u32,
}

/// How many there are of something, with the words for one and for more, such as `photo` and `photos`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Amount {
    pub number: u64,
    pub one: String,
    pub more: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Person,
    Assistant,
    Hub,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    /// Goes on when somebody answers, or at a certain time.
    Waiting,
    #[default]
    Done,
    Failed,
}

/// Something that left the home.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Sent {
    /// Such as `anthropic.com`, or the address of an email.
    pub to: String,
    /// Such as `The question “…”`.
    pub what: String,
}

/// What a model got to read for one request, exactly as it was sent, and what it answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRequest {
    pub at: Timestamp,
    pub made: Made,
    pub input: Vec<InputPart>,
    pub output: String,
}

/// A part of what a model got to read, such as its instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputPart {
    pub title: String,
    pub text: String,
}
