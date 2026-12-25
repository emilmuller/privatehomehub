//! Letters, invoices, invitations and whatever else says that something has to be remembered.

use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, Bytes, calendar::EventDetails, notices::Thing};

/// Something that somebody handed to the hub to sort. It belongs to that person alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paper {
    pub id: Uuid,
    pub state: PaperState,
    /// What it is, in a few words. The name of the file until it has been read.
    pub title: String,
    /// Who it is from, if it says so.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sender: String,
    /// What it says, in a sentence or two.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// The date on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<Date>,
    pub added_at: Timestamp,
    /// The originals, such as the photos of two pages. Those that were deleted in the meantime are left out.
    pub originals: Vec<Original>,
    /// In the order they come up in it.
    pub proposals: Vec<Proposal>,
    /// Where somebody finds it with its proposals, such as the conversation with the assistant that it came up in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Thing>,
}

impl Paper {
    /// Whether somebody still has to look at it.
    pub fn waits(&self) -> bool {
        match self.state {
            PaperState::Reading => false,
            PaperState::Failed { .. } => true,
            PaperState::Read => self.proposals.iter().any(|proposal| proposal.state == ProposalState::Waiting),
        }
    }

    /// Whether everybody at home can open the originals.
    pub fn is_shared(&self) -> bool {
        !self.originals.is_empty() && self.originals.iter().all(|original| original.space == Audience::Home)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PaperState {
    /// The hub is reading it, or about to.
    Reading,
    Read,
    /// Says why, for people.
    Failed {
        reason: String,
    },
}

/// A file that a paper consists of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    pub file: Uuid,
    pub name: String,
    pub mime: String,
    pub space: Audience,
}

/// What the hub looks at when it reads a paper, whatever kind of file it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Page {
    /// A JPEG, such as a photo or a page of a PDF. `shape` is its width divided by its height, so that there can be a
    /// place for it before it is drawn.
    Picture { picture: Bytes, shape: f32 },
    /// Something that was text to begin with, such as an email.
    Text { text: String },
}

/// Something the hub would add because of a paper. Nothing happens until somebody says yes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: Uuid,
    /// What would be added, ready to be changed first.
    pub what: Suggested,
    /// How it repeats, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeats: Option<String>,
    /// The words in the paper that it comes from.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    /// What somebody should check, such as a date that is not on the weekday the paper says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doubt: Option<String>,
    /// Something like it that is in a calendar already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub already: Option<String>,
    pub state: ProposalState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Suggested {
    /// Something that takes place.
    Event(EventDetails),
    /// Something to do before a day is over, such as paying or answering. It is kept in a calendar, which reminds of it.
    Reminder(EventDetails),
    /// Something for the list of chores, which everybody at home sees.
    Chore(NewChore),
}

impl Suggested {
    pub fn title(&self) -> &str {
        match self {
            Self::Event(details) | Self::Reminder(details) => &details.title,
            Self::Chore(chore) => &chore.title,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewChore {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<Uuid>,
    /// The last day to do it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProposalState {
    Waiting,
    /// It is there now, as this event or chore.
    Added {
        thing: Uuid,
    },
    Dismissed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPaper {
    /// Files that belong together, in order. They are in the place that the hub names for them.
    pub files: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Thing>,
}

/// Says yes to a proposal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Accept {
    pub proposal: Uuid,
    /// Set if somebody changed it first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Suggested>,
}
