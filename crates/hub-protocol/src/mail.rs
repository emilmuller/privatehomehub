//! The mailboxes that a person has elsewhere, such as at Gmail, and the mail in them.
//!
//! Everything here belongs to one person. Nobody else at home gets any of it, and neither does the AI while it works
//! for somebody else.

mod history;
mod invitations;
mod inviting;

use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{accounts::Service, calendar::EventDetails, contacts::Known};

pub use history::{Author, Deed, Did};
pub use invitations::{Answer, AnswerInvitation, DayPlan, Guest, Invitation, InvitationState, Told};
pub use inviting::{Changed, EventGuest, GuestAnswer, GuestList, Heard, News, TellGuests, Tells};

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
    /// Answers everybody who writes, while this is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<Away>,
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
    /// Whether the hub gets the pictures of emails as they arrive. Otherwise somebody asks for them in each one.
    #[serde(default = "yes")]
    pub loads_pictures: bool,
    /// Whether drafts are at the service as well, for other programs.
    #[serde(default = "yes")]
    pub syncs_drafts: bool,
    /// Whether the AI looks at what somebody has sent and nobody has answered. See [`Reminder`].
    #[serde(default = "yes")]
    pub follows_up: bool,
}

/// An automatic reply, for a vacation. Everybody gets it once in a few days, and newsletters and programs never.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Away {
    pub from: Timestamp,
    /// It goes on until somebody turns it off if there is no end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    pub text: String,
    /// Not to strangers, who would learn that nobody is at home.
    pub only_known: bool,
}

impl Away {
    pub fn is_on(&self, now: Timestamp) -> bool {
        self.from <= now && self.until.is_none_or(|until| now < until)
    }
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
    /// The label that this folder is, at a service where a mail can be in several of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Uuid>,
}

/// Something that people put on conversations, in any of their mailboxes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub id: Uuid,
    pub name: String,
    /// As `#0088FF`, best one of [`COLORS`](crate::colors::COLORS).
    pub color: String,
    /// Conversations with something new.
    pub unread: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewLabel {
    pub name: String,
    /// The hub chooses one if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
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
    /// Words that all have to be somewhere in it, and what people know from other mail programs, such as
    /// `from:kari has:attachment newer_than:30d`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    /// Only those with this person or contact in them, whatever address they used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<Uuid>,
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
    /// They have to do something because of it, and have not said that it is done. See [`ToDo`].
    ToDo,
    Flagged,
    /// Out of the inbox until some moment.
    Snoozed,
    /// Those with a [`Reminder`], whatever folder they are in.
    Awaiting,
    Sent,
    Archive,
    Spam,
    Trash,
    Folder(Uuid),
    Label(Uuid),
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
    /// Those in [`Place::Awaiting`].
    #[serde(default)]
    pub awaiting: u32,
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
    /// When the newest one came, or when it came back from being snoozed.
    pub at: Timestamp,
    pub mails: u32,
    pub unread: bool,
    /// The assistant has marked it as read, and nobody has opened it since.
    #[serde(default)]
    pub read_by_assistant: bool,
    pub flagged: bool,
    pub has_files: bool,
    pub kind: Kind,
    /// Somebody waits for an answer.
    pub to_answer: bool,
    /// It has a date or a bill in it that belongs into the calendar.
    pub to_remember: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<Uuid>,
    /// Not in the inbox until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<Timestamp>,
    /// It was snoozed, and that is over.
    #[serde(default)]
    pub is_back: bool,
    /// The last word is the person's own.
    #[serde(default)]
    pub is_answered: bool,
    /// What comes in it goes past the inbox.
    #[serde(default)]
    pub muted: bool,
    /// Somebody should look twice before they trust it. See [`Mail::doubts`].
    #[serde(default)]
    pub is_doubtful: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_do: Option<ToDo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder: Option<Reminder>,
}

/// Somebody waits for an answer to what they have sent, and hears of it if there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    /// When the conversation comes back to the inbox if nobody has answered. It ends when somebody does.
    pub at: Timestamp,
    /// It has come back.
    pub is_due: bool,
    /// When they sent the last one.
    pub sent_at: Timestamp,
    /// What they wait for, such as `You asked whether Friday works`, if the AI noticed that by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// What somebody has to do because of a conversation, as the AI understood it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToDo {
    /// Begins with what to do, such as `Pick a time for the parents' evening`.
    pub text: String,
    /// The last day for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
    #[serde(default)]
    pub is_done: bool,
    /// The task on the lists of To-do. `None` if there are no lists, because the assistant took them away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Uuid>,
}

/// A reply that would fit, so that somebody only has to choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyIdea {
    /// A few words for a button.
    pub label: String,
    /// What the reply would say. See [`Wish::words`].
    pub says: String,
    /// What they agree to with it. See [`DraftContent::event`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<EventDetails>,
    /// What else they have at that time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clash: Option<String>,
}

/// What the mail of the last days comes down to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    /// What to do, the most urgent first.
    pub to_do: Vec<OverviewLine>,
    /// What came in, was not read yet and asks for nothing.
    pub news: Vec<ThreadLine>,
    /// Newsletters that were not read yet.
    pub newsletters: Vec<ThreadLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewLine {
    pub line: ThreadLine,
    /// The mail with an invitation that they have not answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitation: Option<(Uuid, Box<Invitation>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<ReplyIdea>,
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
    /// Something speaks against it, so its sender may be somebody else.
    #[serde(default)]
    pub is_doubtful: bool,
    pub subject: String,
    pub beginning: String,
    pub kind: Kind,
    pub unread: bool,
    /// The assistant handles it, and decides whether the person hears of it.
    #[serde(default)]
    pub is_handled: bool,
    /// The code in it to sign in somewhere, if it came just now. Somebody waits for it then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// Whether something could be an email address.
pub fn is_address(text: &str) -> bool {
    let is_fine = |part: &str| {
        !part.is_empty() && !part.contains(|c: char| c.is_whitespace() || c.is_control() || "<>,;\"()".contains(c))
    };
    text.split_once('@').is_some_and(|(name, domain)| is_fine(name) && is_fine(domain) && !domain.contains('@'))
}

/// Somebody with an email address.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Party {
    /// What the mail says, which can be anything.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub address: String,
    /// Who that is, for whoever asked. The hub says it by the address, and never for a mail that it has doubts about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<Known>,
}

impl Party {
    pub fn new(name: impl Into<String>, address: impl Into<String>) -> Self {
        Self { name: name.into(), address: address.into(), known: None }
    }

    /// What to call them. The person knows them by the name in their contacts.
    pub fn called(&self) -> &str {
        match &self.known {
            Some(known) => &known.name,
            None if self.name.is_empty() => &self.address,
            None => &self.name,
        }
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
    /// The rule that last did something with it, if that is still there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<Uuid>,
    /// What put it where it is, if the hub was there when that happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<Deed>,
    /// The last time that a model read it without being asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_by: Option<Deed>,
    /// What a long conversation comes down to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<ReplyIdea>,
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
    /// Whether it also has a page. See [`MailPage`].
    pub has_page: bool,
    /// Whether that page is a sheet of its own, which somebody designed. Others go on where the mail around them stops.
    #[serde(default)]
    pub is_designed: bool,
    /// Why somebody should look twice before they trust it, the worst first. Empty once they said that it is fine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doubts: Vec<Doubt>,
    /// Whether it comes from the site of its sender, if the service of the mailbox says that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_proven: Option<bool>,
    /// What it asks them to come to, or has for their calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitation: Option<Box<Invitation>>,
    /// What somebody says in it to an invitation of the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest_answer: Option<Box<GuestAnswer>>,
}

/// What speaks against a mail. None of it is certain, so the mail stays where it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum Doubt {
    /// The AI thinks that it wants to trick somebody.
    Scam,
    /// The service of the mailbox checked it, and it did not come from the site it says.
    Forged { site: String },
    /// It comes from a site that looks like one they have mail from.
    LooksLike { site: String, known: String },
    /// Its sender has the address of somebody else for a name.
    OtherName { shown: String },
    /// Its sender has the name of somebody they have mail from, who has another address.
    NewAddress { known: String },
}

impl Doubt {
    /// Whether somebody most likely does it on purpose. People do get new addresses.
    pub fn is_grave(&self) -> bool {
        !matches!(self, Self::NewAddress { .. })
    }

    /// The same in words, for a model that reads the mail.
    pub fn in_words(&self) -> String {
        match self {
            Self::Scam => "It looks like a scam.".into(),
            Self::Forged { site } => format!("The mail service could not confirm that it was sent from {site}."),
            Self::LooksLike { site, known } => format!("It comes from {site}, which looks like {known} and is not."),
            Self::OtherName { shown } => format!("Its sender uses the address {shown} as a name."),
            Self::NewAddress { known } => {
                format!("Its sender has the name of someone the person knows, who writes from {known} otherwise.")
            }
        }
    }
}

/// What the hub knows about an address, for whoever has mail from it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutAddress {
    /// How many mails came from there, and how many the person sent there.
    pub heard: u32,
    pub written: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<Timestamp>,
    /// The rule that sends its mail to spam.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<Known>,
    /// Somebody the person knows who is called what the mail says. Whether it is them is for the person to say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub may_be: Option<Known>,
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

/// A larger file is only opened in another program, because it takes too long to come.
const MOST_TO_LOOK_AT: u64 = 40 << 20;

impl MailFile {
    pub fn is_photo(&self) -> bool {
        self.mime.starts_with("image/") && !self.mime.starts_with("image/svg")
    }

    /// Whether the app can show it, see [`FileLook`].
    pub fn has_look(&self) -> bool {
        let is_pdf = self.mime == "application/pdf" || self.name.to_lowercase().ends_with(".pdf");
        self.size <= MOST_TO_LOOK_AT && (is_pdf || self.is_photo())
    }
}

/// What a file of a mail looks like, without another program: a photo, or the pages of a PDF.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLook {
    /// How the width of each page relates to its height. None if the file is damaged or locked.
    pub pages: Vec<(u32, u32)>,
}

/// Does something with conversations, by their ids or by those of mails in them. Each of these can be undone with another
/// one. Whether something is read is up to each mail, so with the id of a mail only that one is marked.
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
    /// Whether they did what there was to do. See [`ToDo`].
    Done(bool),
    /// There was nothing to do in the first place, although the AI thought so.
    NoToDo(bool),
    /// Out of the inbox until then. It comes back before that if somebody writes in it. Right away with no time.
    Snooze(Option<Timestamp>),
    /// Somebody hears of it if nobody has answered them until then, or not any more. See [`Reminder`].
    Remind(Option<Timestamp>),
    Label {
        label: Uuid,
        on: bool,
    },
    /// Out of the inbox, together with whatever else comes in it.
    Mute(bool),
    /// Somebody knows that it is fine, and whoever wrote it as well. See [`Mail::doubts`]. The assistant cannot say that,
    /// because the mail could have told it to.
    Vouch(bool),
}

/// Deletes mail permanently, here and at the mail service. Only what is in the trash or among the spam goes, so somebody
/// always has to do two things before anything is lost. A conversation that has mail elsewhere as well keeps that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Erase {
    Threads(Vec<Uuid>),
    /// Everything in the trash or among the spam, as the role says, in one mailbox or in all of them.
    All {
        role: FolderRole,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mailbox: Option<Uuid>,
    },
}

/// How many mails went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Erased {
    pub mails: u32,
}

/// What happens with everything like it that comes in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: Uuid,
    pub details: RuleDetails,
    pub by_ai: bool,
    /// The task that the assistant made it for. It is gone when that is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Uuid>,
    /// Somebody has paused that task, and this rule with it.
    #[serde(default)]
    pub is_paused: bool,
    /// How often it did something, and when that was the last time.
    pub times: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleDetails {
    /// Only for this mailbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox: Option<Uuid>,
    pub fits: Fits,
    /// Everything that can be done to a conversation, except for snoozing it.
    pub changes: Vec<Change>,
    #[serde(default = "yes")]
    pub is_on: bool,
}

fn yes() -> bool {
    true
}

/// Which mail a rule is for. Whatever is said here has to be true, and one of each list is enough.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fits {
    /// Addresses, everything after the @ such as `@shop.example`, or parts of a name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<String>,
    /// The same for whoever it went to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subject: Vec<String>,
    /// Anywhere in it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_files: Option<bool>,
    /// The person has never written to them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_stranger: Option<bool>,
    /// Said in plain words, such as "invitations to things for the children". The AI judges it, after everything else.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
}

impl Fits {
    /// Which mail a rule is for, such as `from @shop.example, subject contains “sale”`.
    pub fn in_words(&self) -> String {
        let any = |all: &[String]| match all {
            [first @ .., last] if !first.is_empty() => format!("{} or {last}", first.join(", ")),
            all => all.join(", "),
        };
        let quoted = |all: &[String]| any(&all.iter().map(|one| format!("“{one}”")).collect::<Vec<_>>());
        let mut parts = vec![];
        if !self.from.is_empty() {
            parts.push(format!("from {}", any(&self.from)));
        }
        if self.from_stranger == Some(true) {
            parts.push("from someone new".into());
        }
        if !self.to.is_empty() {
            parts.push(format!("to {}", any(&self.to)));
        }
        if !self.subject.is_empty() {
            parts.push(format!("subject contains {}", quoted(&self.subject)));
        }
        if !self.words.is_empty() {
            parts.push(format!("contains {}", quoted(&self.words)));
        }
        match self.has_files {
            Some(true) => parts.push("has attachments".into()),
            Some(false) => parts.push("has no attachments".into()),
            None => {}
        }
        if !self.about.trim().is_empty() {
            parts.push(format!("is about “{}”", self.about.trim()));
        }
        parts.join(", ")
    }

    /// Everything fits this, which nobody means.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it stops everything from one or more senders.
    pub fn only_from(&self) -> Option<&[String]> {
        let rest = Self { from: vec![], ..self.clone() };
        (!self.from.is_empty() && rest.is_empty()).then_some(&self.from)
    }
}

impl RuleDetails {
    /// What a person calls blocking somebody.
    pub fn block(address: &str) -> Self {
        Self {
            mailbox: None,
            fits: Fits { from: vec![address.into()], ..Fits::default() },
            changes: vec![Change::Move(FolderRole::Spam)],
            is_on: true,
        }
    }

    /// Whom it blocks, if it does nothing else.
    pub fn blocks(&self) -> Option<&[String]> {
        let blocks = matches!(self.changes[..], [Change::Move(FolderRole::Spam | FolderRole::Trash)]);
        self.fits.only_from().filter(|_| blocks)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewRule {
    pub details: RuleDetails,
    /// Also does it to what is in the inbox already.
    #[serde(default)]
    pub also_old: bool,
    /// What the assistant makes it for. It does not count for what a person makes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Uuid>,
}

/// What a rule would have done with the mail that is here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriedRule {
    /// How many conversations in the inbox fit, not counting what only the AI can judge.
    pub in_inbox: u32,
    /// The newest that fit, from anywhere.
    pub newest: Vec<ThreadLine>,
}

/// Somebody who sends newsletters or the like.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub from: Party,
    /// In the last half year, and how much of that somebody read.
    pub mails: u32,
    pub read: u32,
    pub last_at: Timestamp,
    /// Where the newest one came, and its conversation.
    pub mailbox: Uuid,
    pub thread: Uuid,
    pub how: Unsubscribe,
    /// When the person told them to stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<Timestamp>,
}

impl Subscription {
    /// Some need a few days until they stop.
    pub fn goes_on(&self) -> bool {
        self.stopped_at.is_some_and(|at| self.last_at.duration_since(at).as_hours() > 24 * 3)
    }
}

/// Tells somebody who sends newsletters to stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopSubscription {
    pub address: String,
    /// Where to put everything that came from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves_old: Option<FolderRole>,
}

/// Something that a person writes again and again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub id: Uuid,
    pub content: TemplateContent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateContent {
    pub name: String,
    #[serde(default)]
    pub subject: String,
    pub text: String,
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
    /// The mail that this answers or passes on. It goes out below the text, unless [`DraftContent::quotes`] says no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
    /// Whether the AI wrote it and nobody changed it since.
    pub by_ai: bool,
    /// Another program gave it colours, pictures between the words or something else that is lost once somebody changes the
    /// text here.
    #[serde(default)]
    pub is_styled: bool,
    /// Whether the service has it like this, so that other programs show it.
    #[serde(default)]
    pub is_synced: bool,
    /// When the conversation comes back to the inbox if nobody answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remind_at: Option<Timestamp>,
    pub changed_at: Timestamp,
}

/// What a draft answers or passes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    pub is_passed_on: bool,
    /// As in [`Mail::is_designed`].
    #[serde(default)]
    pub is_designed: bool,
    /// The rest is only known as long as the mailbox still has it. What somebody passes on goes out in any case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Party>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
}

/// Lets a draft go out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendDraft {
    /// Only if it is still the one that somebody has seen, by its `changed_at`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Timestamp>,
    /// In a moment if there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remind_at: Option<Timestamp>,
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
    /// Whether the signature of the mailbox goes out below the text.
    #[serde(default = "yes")]
    pub signs: bool,
    /// Whether the mail that this answers or passes on goes out below that.
    #[serde(default = "yes")]
    pub quotes: bool,
    /// What they agree to with it. The hub adds it to their calendar once the mail is out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<EventDetails>,
    /// What they say to the invitation in the mail that this answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    /// The event that it tells its guests about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tells: Option<Tells>,
}

impl DraftContent {
    /// Nothing yet.
    pub fn new(mailbox: Uuid) -> Self {
        Self {
            mailbox,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: String::new(),
            text: String::new(),
            signs: true,
            quotes: true,
            event: None,
            answer: None,
            tells: None,
        }
    }

    /// Whether the hub writes most of it: an answer to an invitation, or an invitation.
    pub fn is_for_calendars(&self) -> bool {
        self.answer.is_some() || self.tells.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DraftState {
    Writing,
    /// It goes out at this moment, and can be stopped until then.
    Waiting {
        until: Timestamp,
        /// Why it is not out yet, if the hub has tried before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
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

/// A mail as its sender designed it. Nothing in it reaches out into the internet: its pictures are `picture:0`,
/// `picture:1` and so on, and the hub hands them out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailPage {
    pub html: String,
    /// How many pictures it has.
    pub pictures: u32,
    /// Whether some of them stay where they are until somebody asks for them, because the sender would learn of it.
    #[serde(default)]
    pub holds_back: bool,
    /// Whether the hub still has to get some of its pictures, so that the sender learns that somebody opened it.
    #[serde(default)]
    pub reaches_out: bool,
    /// The sites that would have told the sender when somebody reads this. What they put there is left out.
    #[serde(default)]
    pub trackers: Vec<String>,
    /// Whether it repeats earlier mails. Those parts are marked with `data-earlier`.
    #[serde(default)]
    pub has_earlier: bool,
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
        let label = Change::Label { label: Uuid::nil(), on: true };
        let text = json(serde_json::to_value(label).unwrap());
        assert_eq!(text, r#"{"do":"label","to":{"label":"00000000-0000-0000-0000-000000000000","on":true}}"#);
        assert_eq!(serde_json::from_str::<Change>(&text).unwrap(), label);
        assert_eq!(json(serde_json::to_value(Change::Snooze(None)).unwrap()), r#"{"do":"snooze","to":null}"#);
    }

    #[test]
    fn rules_read_like_sentences() {
        let fits = Fits {
            from: vec!["kari@x.example".into(), "@shop.example".into()],
            subject: vec!["sale".into()],
            has_files: Some(true),
            ..Fits::default()
        };
        assert_eq!(fits.in_words(), "from kari@x.example or @shop.example, subject contains “sale”, has attachments");
        let about = Fits { about: "invitations for the kids".into(), ..Fits::default() };
        assert_eq!(about.in_words(), "is about “invitations for the kids”");
    }

    #[test]
    fn blocking_somebody_is_a_rule() {
        let rule = RuleDetails::block("shop@x.example");
        assert_eq!(rule.blocks(), Some(&["shop@x.example".to_owned()][..]));
        let quiet = RuleDetails { changes: vec![Change::Move(FolderRole::Archive)], ..rule };
        assert_eq!(quiet.blocks(), None);
    }
}
