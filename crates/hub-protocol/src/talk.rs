//! What people say about something, such as a photo or a post: hearts and comments, the same everywhere.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The topic of what people say, whatever it is about.
pub const TALK: &str = "talk";

/// Characters in a comment.
pub const LONGEST_COMMENT: usize = 2000;

/// Somebody who says something, here or in another home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Who {
    /// What this hub knows them by, also if they live elsewhere.
    pub id: Uuid,
    pub name: String,
    /// What their home is called, if it is not this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
}

impl Who {
    /// What people at home call them.
    pub fn first_name(&self) -> &str {
        self.name.split_whitespace().next().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Talk {
    /// Who loves it.
    pub hearts: Vec<Who>,
    /// The oldest first.
    pub comments: Vec<Comment>,
    /// Other homes that see what is said from now on, by their names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub homes: Vec<String>,
}

impl Talk {
    pub fn is_loved_by(&self, person: Uuid) -> bool {
        self.hearts.iter().any(|who| who.id == person)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: Uuid,
    pub author: Who,
    pub text: String,
    pub at: Timestamp,
    /// Whether whoever asks can remove it: their own, and any about something that they shared.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removable: bool,
    /// It has not reached the other home yet. It goes there by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewComment {
    /// Chosen by the app, so that sending it twice makes one comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub text: String,
}

/// A comment that somebody wants to hear about, because it is about something of theirs or because they said something
/// there too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    /// What it is about.
    pub thing: Uuid,
    /// Whether that is theirs.
    pub is_mine: bool,
    pub comment: Comment,
}

/// What was said since some moment, and the moment to ask from the next time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaidSince {
    pub said: Vec<Said>,
    pub now: Timestamp,
}
