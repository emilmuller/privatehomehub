//! The places in which mail is: the inbox with its parts, folders, and what the hub gathers.

use hub_protocol::mail::{FolderRole, Kind, Mailbox, Place};

/// Services, by their ids in `hub-accounts`.
const GOOGLE: &str = "google";

const OTHER: &str = "other";

/// The parts of the inbox, in the order in which people see them.
pub const KINDS: [Kind; 3] = [Kind::ForYou, Kind::Updates, Kind::News];

pub fn place_name(place: Place) -> &'static str {
    match place {
        Place::Inbox(_) => "Inbox",
        Place::ToAnswer => "Needs reply",
        Place::ToDo => "To do",
        Place::Flagged => "Flagged",
        Place::Snoozed => "Snoozed",
        Place::Awaiting => "Awaiting reply",
        Place::Label(_) => "Label",
        Place::Sent => "Sent",
        Place::Archive => "Archive",
        Place::Spam => "Spam",
        Place::Trash => "Trash",
        Place::Folder(_) => "Folder",
        Place::Everywhere => "All mail",
    }
}

/// Says that there is nothing, in a way that fits where that is.
pub fn nothing(place: Place) -> (&'static str, &'static str) {
    match place {
        Place::Inbox(Some(Kind::Updates)) => ("No updates", "Receipts, deliveries and notifications."),
        Place::Inbox(Some(Kind::News)) => ("No newsletters", "Newsletters and promotions."),
        Place::Inbox(_) => ("All caught up", "No new mail."),
        Place::ToAnswer => ("No emails need a reply", "Emails that need a reply show up here."),
        Place::ToDo => ("Nothing to do", "Emails that ask you to do something show up here."),
        Place::Flagged => ("No flagged emails", "Flag emails to find them here."),
        Place::Snoozed => ("No snoozed emails", "Snoozed emails come back to the inbox at the time you choose."),
        Place::Awaiting => ("Not waiting for replies", "Emails with a reminder show up here until someone replies."),
        Place::Label(_) => ("No emails with this label", "Drag emails here, or press L to label them."),
        Place::Sent => ("No sent emails", ""),
        Place::Archive => ("The archive is empty", "Archived emails show up here."),
        Place::Spam => ("No spam", ""),
        Place::Trash => ("The trash is empty", ""),
        Place::Folder(_) => ("This folder is empty", ""),
        Place::Everywhere => ("No results", "Try fewer or different words."),
    }
}

/// Where else the mail of a mailbox is, by the name that people know.
pub fn service(mailbox: &Mailbox) -> &str {
    match mailbox.service.id.as_str() {
        GOOGLE => "Gmail",
        OTHER => "your email provider",
        _ => &mailbox.service.name,
    }
}

/// How long mail stays in the trash or among the spam. What other services do is up to them and changes.
pub fn stays<'a>(role: FolderRole, mailboxes: impl Iterator<Item = &'a Mailbox>) -> &'static str {
    let mut mailboxes = mailboxes.peekable();
    let is_gmail = mailboxes.peek().is_some() && mailboxes.all(|mailbox| mailbox.service.id == GOOGLE);
    match (is_gmail, role) {
        (true, _) => "Gmail deletes emails after 30 days here.",
        (false, FolderRole::Spam) => "Spam stays here until you or your email provider deletes it.",
        (false, _) => "Emails stay here until you or your email provider deletes them.",
    }
}
