//! The mailboxes that a person has elsewhere, such as at Gmail, and the mail in them.
//!
//! Everything here belongs to one person. Nobody else at home gets any of it, and neither does the AI while it works
//! for somebody else.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Bytes,
    accounts::{NewAccount, Service},
};

/// What changes when mail comes, goes or is sorted. The hub says it only to the person whose mail it is.
pub const MAIL: &str = "mail";
/// The same for what somebody is writing.
pub const DRAFTS: &str = "mail_drafts";

/// With an address behind it, the key of the permission to send mail there without asking each time.
pub const SENDS_TO: &str = "mail:to:";

/// What all the files of one mail may weigh together. Most services take no more.
pub const LARGEST_MAIL: u64 = 25 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mailbox {
    pub id: Uuid,
    pub service: Service,
    /// The email address.
    pub address: String,
    pub details: MailboxDetails,
    pub state: MailboxState,
    pub folders: Vec<Folder>,
}

/// What people can change about a mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxDetails {
    /// Who mail from here is from, such as "Kim Berg".
    pub name: String,
    /// Stands below everything written here.
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub access: MailAccess,
}

/// What the assistant may do with the mail in a mailbox. Each of these includes those before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailAccess {
    /// It gets to see none of it.
    Off,
    /// Finds and reads mail to answer questions.
    #[default]
    Read,
    /// Also sorts what comes in and says in a line what it is about, files it, and writes drafts.
    Organize,
    /// Also sends. It asks before every mail, except to those whom the person has allowed.
    Send,
}

impl MailAccess {
    pub const ALL: [Self; 4] = [Self::Off, Self::Read, Self::Organize, Self::Send];

    /// The name of it, in the app and in what the assistant is told.
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Read => "Read",
            Self::Organize => "Organize",
            Self::Send => "Send",
        }
    }

    /// Why the assistant cannot do something in the mailbox with this address.
    pub fn refusal(self, address: &str) -> String {
        format!(
            "The assistant's access to {address} is set to “{}”. You can change it in Mail, in the mailbox's settings",
            self.name()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MailboxState {
    /// Everything is here, and new mail arrives at once.
    Current,
    /// The hub fetches what it does not have yet.
    Fetching { done: u32, all: u32 },
    /// The service does not let the hub in any more.
    SignIn { reason: String },
    /// The hub tries again by itself.
    Trouble { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
    pub role: Option<FolderRole>,
    /// Conversations with something new.
    pub unread: u32,
}

/// What a folder is for, whatever its name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderRole {
    Inbox,
    Sent,
    Drafts,
    Archive,
    Spam,
    Trash,
}

/// Lets the hub into a mailbox with a password.
#[derive(Clone, Serialize, Deserialize)]
pub struct NewMailbox {
    /// The address in it is the server that has the mail, if somebody had to say.
    pub account: NewAccount,
    /// The server that sends mail, the same.
    #[serde(default)]
    pub sends: Option<String>,
}

/// What an email address says about where its mail is.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoundService {
    pub service: Service,
    /// The hub could not find out which servers to use.
    pub needs_servers: bool,
}

/// The parts of the inbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Written by a person, or somebody has to do something about it.
    ForYou,
    /// Receipts, parcels, notices.
    Updates,
    /// Newsletters and advertising.
    News,
}

/// Which conversations to show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindThreads {
    #[serde(default)]
    pub place: Place,
    /// Only those of one mailbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox: Option<Uuid>,
    /// Words that all have to be somewhere in it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    #[serde(default)]
    pub unread: bool,
    /// Only what comes after this one in the list, to go on where an earlier answer ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Last>,
}

/// The last conversation of a list. Many can have the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Last {
    pub at: Timestamp,
    pub id: Uuid,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "in", content = "which", rename_all = "snake_case")]
pub enum Place {
    /// The inbox, or one part of it.
    Inbox(Option<Kind>),
    /// Waiting for an answer from the person.
    ToAnswer,
    Flagged,
    Sent,
    Archive,
    Spam,
    Trash,
    Folder(Uuid),
    /// Everywhere except for spam and the trash.
    #[default]
    Everywhere,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Threads {
    /// The newest first.
    pub threads: Vec<ThreadLine>,
    pub has_more: bool,
}

/// How much of the inbox is new, by its parts, and what waits for an answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub for_you: u32,
    pub updates: u32,
    pub news: u32,
    pub to_answer: u32,
}

/// A conversation in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadLine {
    pub id: Uuid,
    pub mailbox: Uuid,
    pub subject: String,
    /// Everybody who wrote in it, the last one last. Whoever it was sent to, if nobody answered yet.
    pub people: Vec<Party>,
    /// How the newest one begins.
    pub beginning: String,
    /// What it is about in a line, if the AI said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gist: Option<String>,
    pub at: Timestamp,
    pub mails: u32,
    pub unread: bool,
    pub flagged: bool,
    pub has_files: bool,
    pub kind: Kind,
    /// Somebody waits for an answer.
    pub to_answer: bool,
    /// It has a date or a bill in it that belongs into the calendar.
    pub to_remember: bool,
}

/// Asks for mail that came lately.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindNews {
    /// What was the newest the last time. Nothing is news to whoever asks for the first time.
    #[serde(default)]
    pub after: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailNews {
    /// To ask again with.
    pub newest: Uuid,
    /// The oldest first. Neither what the person sent nor spam.
    pub mails: Vec<NewMail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewMail {
    pub thread: Uuid,
    pub from: Party,
    pub subject: String,
    pub beginning: String,
    pub kind: Kind,
    pub unread: bool,
}

/// Somebody with an email address.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Party {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub address: String,
}

impl Party {
    /// What to call them.
    pub fn called(&self) -> &str {
        if self.name.is_empty() { &self.address } else { &self.name }
    }
}

impl std::fmt::Display for Party {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.name.is_empty() { f.write_str(&self.address) } else { write!(f, "{} <{}>", self.name, self.address) }
    }
}

/// A whole conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub line: ThreadLine,
    /// The oldest first.
    pub mails: Vec<Mail>,
    /// Where it is, by the ids of folders.
    pub folders: Vec<Uuid>,
    /// Whether whoever sends this can be told to stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsubscribe: Option<Unsubscribe>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Unsubscribe {
    /// The hub can do it.
    ByHub,
    /// Only on a page of theirs.
    OnPage { address: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mail {
    pub id: Uuid,
    pub from: Party,
    pub to: Vec<Party>,
    pub cc: Vec<Party>,
    pub at: Timestamp,
    /// What it says, as Markdown without pictures.
    pub text: String,
    /// The earlier mails it repeats.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quoted: String,
    pub files: Vec<MailFile>,
    pub unread: bool,
    pub flagged: bool,
    /// Whether the person wrote it.
    pub is_mine: bool,
    /// Whether its sender designed a page that can be opened in a browser.
    pub has_page: bool,
}

/// Something that came with a mail or goes with one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailFile {
    /// Its place among the files of the mail.
    pub index: u32,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

/// Does something with conversations, by their ids or by those of mails in them. Each of these can be undone with another
/// one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeThreads {
    pub threads: Vec<Uuid>,
    pub change: Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", content = "to", rename_all = "snake_case")]
pub enum Change {
    Read(bool),
    Flag(bool),
    /// To a folder with this role. The archive keeps it out of the inbox.
    Move(FolderRole),
    /// To a folder of the same mailbox.
    MoveTo(Uuid),
    /// Into another part of the inbox, together with whatever else comes from the same address.
    Sort(Kind),
    /// Nobody waits for an answer, or somebody does.
    ToAnswer(bool),
}

/// What somebody is writing. It is on the hub, so they can go on with it on another device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: Uuid,
    pub content: DraftContent,
    pub files: Vec<MailFile>,
    /// The conversation it goes into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<Uuid>,
    pub state: DraftState,
    /// The mail that goes out below the text, because this answers it or passes it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quotes: Option<Uuid>,
    /// Whether the AI wrote it and nobody changed it since.
    pub by_ai: bool,
    pub changed_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftContent {
    pub mailbox: Uuid,
    pub to: Vec<Party>,
    #[serde(default)]
    pub cc: Vec<Party>,
    #[serde(default)]
    pub bcc: Vec<Party>,
    pub subject: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DraftState {
    Writing,
    /// It goes out at this moment, and can be stopped until then.
    Waiting {
        until: Timestamp,
    },
    /// It is on its way, and nothing can stop it any more.
    Sending,
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewDraft {
    /// The first mailbox of the person if nobody says.
    #[serde(default)]
    pub mailbox: Option<Uuid>,
    /// Begins as what somebody would write next.
    #[serde(default)]
    pub begins: Option<Begins>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Begins {
    /// To whoever wrote this mail.
    Answer(Uuid),
    /// To everybody it was between.
    AnswerAll(Uuid),
    /// With everything in it, to somebody else.
    PassOn(Uuid),
}

/// Has the AI write a draft, or write it differently.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Wish {
    /// What to say, in a few words. Empty for whatever fits best.
    #[serde(default)]
    pub words: String,
}

/// The mail as its sender designed it, and nothing in it that reaches out into the internet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailPage {
    pub html: Bytes,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_and_changes_look_simple_from_outside() {
        let json = |value: serde_json::Value| value.to_string();
        assert_eq!(
            json(serde_json::to_value(Place::Inbox(Some(Kind::ForYou))).unwrap()),
            r#"{"in":"inbox","which":"for_you"}"#
        );
        assert_eq!(
            json(serde_json::to_value(Change::Move(FolderRole::Trash)).unwrap()),
            r#"{"do":"move","to":"trash"}"#
        );
        assert_eq!(json(serde_json::to_value(Change::Read(true)).unwrap()), r#"{"do":"read","to":true}"#);
    }
}
