//! What happened to a conversation, by whom and why. Nobody should have to guess why a mail is where it is, or who has read
//! it.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Answer, Fits, FolderRole, Kind};
use crate::ai::AiChoice;

/// Something that happened to a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deed {
    pub at: Timestamp,
    pub by: Author,
    /// Everything that was done at once, such as all that a rule does.
    pub did: Vec<Did>,
    /// In words for the person, if there is more to say than what was done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The model that read the conversation for this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<AiChoice>,
    /// What exactly that model got to read, see [`crate::activity::ModelRequest`]. The hub keeps that for a month.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Uuid>,
}

/// What happened to all the mail of somebody without them, the newest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MailActivity {
    pub deeds: Vec<MailDeed>,
    /// Ask for what was before this. `None` if there is no more.
    pub next: Option<i64>,
}

/// One of them, with the conversation it happened to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailDeed {
    pub thread: Uuid,
    pub mailbox: Uuid,
    pub subject: String,
    pub deed: Deed,
}

/// Who did something to a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "who", rename_all = "snake_case")]
pub enum Author {
    /// Whose mail it is, in an app of the hub.
    Person,
    /// The assistant, because the person asked for it.
    Assistant,
    /// The AI, which looks at new mail without being asked.
    Sorter,
    /// A rule, with what it was for at that time.
    Rule { id: Uuid, fits: Box<Fits> },
    /// The hub, without any AI.
    Hub,
    /// The mail service, before the mail came to the hub.
    Service,
    /// Another program or phone, or the mail service later on. The hub cannot tell them apart.
    Elsewhere,
    /// Whoever changed the task in To-do.
    ToDo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "did", content = "what", rename_all = "snake_case")]
pub enum Did {
    /// Read it, and there was nothing to do.
    Looked,
    /// Read it to help the person with something.
    Opened,
    Sorted(Kind),
    NeedsReply(bool),
    /// Found something that the person has to do.
    ToDo(String),
    /// Wrote down the points of it.
    Summarized,
    /// Came up with this many replies.
    Suggested(u32),
    Drafted,
    /// Wrote this mail of the conversation in the name of the person.
    Sent {
        mail: Uuid,
        to: String,
    },
    /// Whether it may be from somebody else than it says, or wants to trick the person.
    Suspected(bool),
    /// Said that it is safe, or not any more.
    Vouched(bool),
    MarkedRead(bool),
    Flagged(bool),
    Done(bool),
    /// Said that there was nothing to do, or that there was after all.
    NoToDo(bool),
    /// Took the task off the list.
    RemovedToDo,
    /// Gave the task another name or day.
    ChangedToDo(String),
    /// To a folder with this role, or else with this name.
    Moved {
        role: Option<FolderRole>,
        name: String,
    },
    /// Until then, or not any more.
    Snoozed(Option<Timestamp>),
    /// What was snoozed is in the inbox again.
    CameBack,
    /// Somebody hears of it if nobody has answered until then, or not any more.
    Reminds(Option<Timestamp>),
    /// It is in the inbox again, because nobody has answered.
    NoReply,
    Labeled {
        name: String,
        on: bool,
    },
    Muted(bool),
    /// Told this address to stop.
    Unsubscribed(String),
    /// Told this address that the person is away.
    RepliedAway(String),
    Answered(Answer),
    /// Looked for dates and bills in it, to put them into the calendar.
    Remembered,
    ShowedPictures,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::ForYou => "Personal",
            Self::Updates => "Updates",
            Self::News => "Newsletters",
        }
    }
}

impl FolderRole {
    pub fn name(self) -> &'static str {
        match self {
            Self::Inbox => "Inbox",
            Self::Sent => "Sent",
            Self::Drafts => "Drafts",
            Self::Archive => "Archive",
            Self::Spam => "Spam",
            Self::Trash => "Trash",
        }
    }
}

impl Did {
    /// What people and models read, such as `Moved to Trash`. `time` says when something is on the clocks of the person.
    pub fn in_words(&self, time: impl Fn(Timestamp) -> String) -> String {
        match self {
            Self::Looked => "Read it and found nothing to do".into(),
            Self::Opened => "Read the conversation".into(),
            Self::Sorted(kind) => format!("Sorted into {}", kind.name()),
            Self::NeedsReply(true) => "Marked as needs reply".into(),
            Self::NeedsReply(false) => "Marked as doesn't need a reply".into(),
            Self::ToDo(what) => format!("Added a to-do: {what}"),
            Self::Summarized => "Summarized the conversation".into(),
            Self::Suggested(1) => "Suggested a reply".into(),
            Self::Suggested(count) => format!("Suggested {count} replies"),
            Self::Drafted => "Drafted a reply".into(),
            Self::Sent { to, .. } => format!("Sent an email to {to}"),
            Self::Suspected(true) => "Marked as suspicious".into(),
            Self::Suspected(false) => "No longer suspicious".into(),
            Self::Vouched(true) => "Marked as safe".into(),
            Self::Vouched(false) => "No longer marked as safe".into(),
            Self::MarkedRead(true) => "Marked as read".into(),
            Self::MarkedRead(false) => "Marked as unread".into(),
            Self::Flagged(true) => "Flagged".into(),
            Self::Flagged(false) => "Removed the flag".into(),
            Self::Done(true) => "Marked the to-do as done".into(),
            Self::Done(false) => "Marked the to-do as not done".into(),
            Self::NoToDo(true) => "Removed the to-do because it wasn't one".into(),
            Self::NoToDo(false) => "Restored the to-do".into(),
            Self::RemovedToDo => "Deleted the to-do".into(),
            Self::ChangedToDo(what) => format!("Changed the to-do: {what}"),
            Self::Moved { role, name } => match role {
                Some(role) => format!("Moved to {}", role.name()),
                None => format!("Moved to {name}"),
            },
            Self::Snoozed(Some(until)) => format!("Snoozed until {}", time(*until)),
            Self::Snoozed(None) => "Unsnoozed".into(),
            Self::CameBack => "Moved back to Inbox after the snooze".into(),
            Self::Reminds(Some(at)) => format!("Set a reminder for {} if no one replies", time(*at)),
            Self::Reminds(None) => "Removed the reminder".into(),
            Self::NoReply => "Moved back to Inbox because no one replied".into(),
            Self::Labeled { name, on: true } => format!("Added the label {name}"),
            Self::Labeled { name, on: false } => format!("Removed the label {name}"),
            Self::Muted(true) => "Muted".into(),
            Self::Muted(false) => "Unmuted".into(),
            Self::Unsubscribed(from) => format!("Unsubscribed from {from}"),
            Self::RepliedAway(to) => format!("Sent the automatic reply to {to}"),
            Self::Answered(answer) => match answer {
                Answer::Yes => "Accepted the invitation".into(),
                Answer::Maybe => "Answered the invitation with maybe".into(),
                Answer::No => "Declined the invitation".into(),
            },
            Self::Remembered => "Looked for dates and bills to add".into(),
            Self::ShowedPictures => "Showed the pictures".into(),
        }
    }
}

impl Deed {
    /// Where it put the conversation, if it did.
    pub fn moved_to(&self) -> Option<(Option<FolderRole>, &str)> {
        self.did.iter().rev().find_map(|did| match did {
            Did::Moved { role, name } => Some((*role, &**name)),
            _ => None,
        })
    }
}
