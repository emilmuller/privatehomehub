//! What people do with conversations: how the lines look at once, and what the app says about it.

use hub_protocol::mail::{Change, Folder, FolderRole, Label, Mailbox, Place, Reminder, ThreadLine};
use hub_words::{Region, listed};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

/// What happened, in the line that offers to take it back.
pub fn done(change: Change, count: usize, now: &ZonedDateTime, region: &Region) -> Option<String> {
    let what = |one: &str| if count == 1 { one.to_owned() } else { format!("{one}: {count} conversations") };
    let until_said = |at: Timestamp| region.until(at, now);
    match change {
        Change::Move(FolderRole::Archive) => Some(what("Archived")),
        Change::Move(FolderRole::Trash) => Some(what("Moved to trash")),
        Change::Move(FolderRole::Spam) => Some(what("Marked as spam")),
        Change::Move(FolderRole::Inbox) => Some(what("Moved to inbox")),
        Change::Move(_) | Change::MoveTo(_) => Some(what("Moved")),
        Change::Sort(to) => Some(format!("New mail from this sender will show up in “{}”", to.name())),
        Change::Snooze(Some(until)) => Some(format!("{} until {}", what("Snoozed"), until_said(until))),
        Change::Snooze(None) => Some(what("Unsnoozed")),
        Change::Remind(Some(at)) => Some(format!("{} for {}", what("Reminder set"), until_said(at))),
        Change::Remind(None) => Some(what("Reminder removed")),
        Change::Mute(true) => Some(what("Muted")),
        Change::Mute(false) => Some(what("Unmuted")),
        Change::Vouch(true) => Some(what("Marked as safe")),
        Change::Done(true) => Some(what("Marked as done")),
        Change::NoToDo(true) => Some(what("To-do removed")),
        Change::Read(_)
        | Change::Flag(_)
        | Change::ToAnswer(_)
        | Change::Done(false)
        | Change::NoToDo(false)
        | Change::Vouch(false)
        | Change::Label { .. } => None,
    }
}

/// Adds what happens to so many tasks that these conversations have in To-do.
pub fn and_tasks(done: String, change: Change, tasks: usize) -> String {
    let what = if tasks == 1 { "The to-do".to_owned() } else { format!("{tasks} to-dos") };
    match change {
        _ if tasks == 0 => done,
        Change::Move(FolderRole::Archive) => {
            format!("{done}. {what} {} in To-do", if tasks == 1 { "stays" } else { "stay" })
        }
        Change::Move(FolderRole::Trash | FolderRole::Spam) => {
            format!("{done}. {what} {} removed too", if tasks == 1 { "was" } else { "were" })
        }
        _ => done,
    }
}

/// The same for a label.
pub fn labeled(name: &str, on: bool, count: usize) -> String {
    let what = if on { format!("Labeled “{name}”") } else { format!("Removed “{name}”") };
    if count == 1 { what } else { format!("{what}: {count} conversations") }
}

/// What it means to delete mail permanently. `what` begins the sentence, and `from` has the services.
pub fn erases(what: &str, from: &[String]) -> String {
    let from = if from.is_empty() { "your email provider".to_owned() } else { listed(from) };
    format!(
        "{what} deleted from the hub and from {from}. You can't undo this. Older backups of the hub can keep a copy for \
         up to a year."
    )
}

/// Whether a conversation leaves the place it is seen in when somebody does this.
pub fn leaves(place: Place, change: Change) -> bool {
    match (place, change) {
        (Place::Everywhere, Change::Move(to)) => matches!(to, FolderRole::Spam | FolderRole::Trash),
        (Place::Archive, Change::Move(to)) => to != FolderRole::Archive,
        (Place::Spam, Change::Move(to)) => to != FolderRole::Spam,
        (Place::Trash, Change::Move(to)) => to != FolderRole::Trash,
        (Place::Inbox(_), Change::Move(to)) => to != FolderRole::Inbox,
        (Place::Snoozed, Change::Move(_) | Change::MoveTo(_) | Change::Snooze(None) | Change::Mute(true)) => true,
        (Place::Awaiting, Change::Remind(None) | Change::Mute(true)) => true,
        (Place::Inbox(_) | Place::ToAnswer | Place::ToDo, Change::Snooze(until)) => until.is_some(),
        (Place::Inbox(_) | Place::ToAnswer | Place::ToDo, Change::Mute(on)) => on,
        (Place::Label(here), Change::Label { label, on }) => here == label && !on,
        (
            Place::Flagged | Place::Awaiting | Place::ToAnswer | Place::ToDo | Place::Sent | Place::Label(_),
            Change::Move(to),
        ) => matches!(to, FolderRole::Spam | FolderRole::Trash),
        (Place::Folder(_), Change::Move(_)) => true,
        (Place::Folder(here), Change::MoveTo(to)) => here != to,
        (Place::Inbox(_) | Place::Archive | Place::Spam | Place::Trash, Change::MoveTo(_)) => true,
        (Place::Inbox(Some(here)), Change::Sort(to)) => here != to,
        (Place::Flagged, Change::Flag(on)) | (Place::ToAnswer, Change::ToAnswer(on)) => !on,
        (Place::ToAnswer | Place::ToDo, Change::Done(on) | Change::NoToDo(on)) => on,
        _ => false,
    }
}

/// What a rule does, in a few words.
pub fn does(change: Change, mailboxes: &[Mailbox], labels: &[Label]) -> String {
    let folder = |id: Uuid| {
        let is_it = |folder: &&Folder| folder.id == id;
        mailboxes.iter().flat_map(|mailbox| &mailbox.folders).find(is_it).map_or("a folder", |folder| &folder.name)
    };
    match change {
        Change::Read(true) => "mark as read".into(),
        Change::Read(false) => "keep unread".into(),
        Change::Flag(true) => "flag".into(),
        Change::Flag(false) => "remove the flag".into(),
        Change::Move(FolderRole::Archive) => "archive".into(),
        Change::Move(FolderRole::Trash) => "move to trash".into(),
        Change::Move(FolderRole::Spam) => "move to spam".into(),
        Change::Move(_) => "keep in the inbox".into(),
        Change::MoveTo(id) => format!("move to “{}”", folder(id)),
        Change::Sort(kind) => format!("show in “{}”", kind.name()),
        Change::ToAnswer(true) => "mark as needs reply".into(),
        Change::ToAnswer(false) => "never ask for a reply".into(),
        Change::Done(_) => "mark as done".into(),
        Change::NoToDo(_) => "remove the to-do".into(),
        Change::Label { label, on } => {
            let name = labels.iter().find(|one| one.id == label).map_or("a label", |label| &label.name);
            if on { format!("label “{name}”") } else { format!("remove “{name}”") }
        }
        Change::Mute(_) => "mute".into(),
        Change::Snooze(_) => "snooze".into(),
        Change::Remind(_) => "set a reminder".into(),
        Change::Vouch(_) => "mark as safe".into(),
    }
}

/// Shows a change in a line before the hub says the same.
pub fn change_line(line: &mut ThreadLine, change: Change) {
    match change {
        Change::Read(on) => (line.unread, line.read_by_assistant) = (!on, false),
        Change::Flag(on) => line.flagged = on,
        Change::ToAnswer(on) => line.to_answer = on,
        Change::Done(on) => {
            line.to_answer &= !on;
            if let Some(to_do) = &mut line.to_do {
                to_do.is_done = on;
            }
        }
        Change::NoToDo(true) => line.to_do = None,
        // Only the hub knows what it was.
        Change::NoToDo(false) => {}
        Change::Sort(kind) => line.kind = kind,
        Change::Snooze(until) => line.snoozed_until = until,
        Change::Remind(at) => {
            let before = line.reminder.take();
            let (sent_at, why) = before.map_or((line.at, None), |before| (before.sent_at, before.why));
            line.reminder = at.map(|at| Reminder { at, is_due: false, sent_at, why });
        }
        Change::Label { label, on } => {
            line.labels.retain(|known| *known != label);
            if on {
                line.labels.push(label);
            }
        }
        Change::Mute(on) => line.muted = on,
        Change::Vouch(on) => line.is_doubtful = !on,
        Change::Move(_) | Change::MoveTo(_) => {}
    }
}

/// What to show once these are gone from a list: the one behind them, or the one before.
pub fn next_of(listed: &[Uuid], gone: &[Uuid]) -> Option<Uuid> {
    let at = listed.iter().position(|id| gone.contains(id))?;
    let stays = |id: &&Uuid| !gone.contains(id);
    listed[at..].iter().find(stays).or(listed[..at].iter().rfind(stays)).copied()
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::Kind;

    use super::*;

    #[test]
    fn whoever_moves_an_email_hears_what_becomes_of_the_task() {
        let said = |to, tasks| and_tasks("Archived".into(), Change::Move(to), tasks);
        assert_eq!(said(FolderRole::Archive, 0), "Archived");
        assert_eq!(said(FolderRole::Archive, 1), "Archived. The to-do stays in To-do");
        assert_eq!(said(FolderRole::Trash, 2), "Archived. 2 to-dos were removed too");
    }

    #[test]
    fn what_is_done_with_leaves_the_place_it_was_in() {
        let inbox = Place::Inbox(Some(Kind::ForYou));
        assert!(leaves(inbox, Change::Move(FolderRole::Archive)) && leaves(inbox, Change::Sort(Kind::News)));
        assert!(!leaves(inbox, Change::Read(true)) && !leaves(Place::ToAnswer, Change::Move(FolderRole::Archive)));
        let label = Uuid::from_u128(1);
        assert!(leaves(Place::Label(label), Change::Label { label, on: false }));
        assert!(!leaves(Place::Label(label), Change::Label { label: Uuid::nil(), on: false }));
        assert!(leaves(Place::Snoozed, Change::Snooze(None)) && !leaves(inbox, Change::Snooze(None)));
        assert!(leaves(Place::Awaiting, Change::Remind(None)) && !leaves(Place::Sent, Change::Remind(None)));
        assert!(leaves(Place::ToAnswer, Change::ToAnswer(false)) && !leaves(Place::Everywhere, Change::Flag(false)));
    }

    #[test]
    fn after_deleting_somebody_sees_the_next_one() {
        let all: Vec<Uuid> = (1..=4).map(Uuid::from_u128).collect();
        assert_eq!(next_of(&all, &all[1..2]), Some(all[2]));
        assert_eq!(next_of(&all, &all[1..]), Some(all[0]), "there is none behind them");
        assert_eq!(next_of(&all, &[all[0], all[2]]), Some(all[1]));
        assert_eq!(next_of(&all, &all), None);
    }
}
