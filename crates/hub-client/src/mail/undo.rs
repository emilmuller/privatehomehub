//! Undoing what somebody did with conversations. What takes a change back has to be known before anything changes.

use hub_protocol::mail::{Change, Folder, FolderRole, Place, ThreadLine};
use uuid::Uuid;

use crate::{Error, Session};

/// How conversations were before a change. Empty if the change makes no difference.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MailBefore(Vec<(Vec<Uuid>, Change)>);

impl MailBefore {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn add(&mut self, thread: Uuid, change: Change) {
        match self.0.iter_mut().find(|(_, one)| *one == change) {
            Some((threads, _)) => threads.push(thread),
            None => self.0.push((vec![thread], change)),
        }
    }
}

impl Session {
    /// How these conversations are now, as far as `change` is about to change it. They are seen in `place`. Whatever the
    /// app does not have among its `known` lines, the hub says.
    pub async fn mail_before(
        &self,
        threads: &[Uuid],
        change: Change,
        place: Place,
        known: &[ThreadLine],
    ) -> Result<MailBefore, Error> {
        let mut before = MailBefore::default();
        match change {
            Change::Vouch(on) => threads.iter().for_each(|id| before.add(*id, Change::Vouch(!on))),
            Change::Move(_) | Change::MoveTo(_) => self.mail_folders(threads, place, &mut before).await?,
            Change::Mute(true) => {
                threads.iter().for_each(|id| before.add(*id, Change::Mute(false)));
                self.mail_folders(threads, place, &mut before).await?;
            }
            _ => {
                for id in threads {
                    let back = match known.iter().find(|line| line.id == *id) {
                        Some(line) => back(line, change),
                        None => back(&self.mail_thread(*id).await?.line, change),
                    };
                    if let Some(back) = back {
                        before.add(*id, back);
                    }
                }
            }
        }
        Ok(before)
    }

    /// Makes conversations as they were before.
    pub async fn undo_mail(&self, before: MailBefore) -> Result<(), Error> {
        for (threads, change) in before.0 {
            self.change_mail(threads, change).await?;
        }
        Ok(())
    }

    /// Where conversations are now.
    async fn mail_folders(&self, threads: &[Uuid], place: Place, before: &mut MailBefore) -> Result<(), Error> {
        let back = match place {
            Place::Inbox(_) => Change::Move(FolderRole::Inbox),
            Place::Archive => Change::Move(FolderRole::Archive),
            Place::Spam => Change::Move(FolderRole::Spam),
            Place::Trash => Change::Move(FolderRole::Trash),
            Place::Folder(folder) => Change::MoveTo(folder),
            // These show conversations from many folders.
            Place::ToAnswer
            | Place::ToDo
            | Place::Flagged
            | Place::Snoozed
            | Place::Awaiting
            | Place::Sent
            | Place::Label(_)
            | Place::Everywhere => {
                let mailboxes = self.mailboxes().await?;
                let folders: Vec<&Folder> = mailboxes.iter().flat_map(|mailbox| &mailbox.folders).collect();
                for id in threads {
                    let there = self.mail_thread(*id).await?.folders;
                    if let Some(folder) = main_folder(&folders, &there) {
                        before.add(*id, folder.role.map_or(Change::MoveTo(folder.id), Change::Move));
                    }
                }
                return Ok(());
            }
        };
        threads.iter().for_each(|id| before.add(*id, back));
        Ok(())
    }
}

/// The one that a conversation comes back to. What somebody sent stays where it is, whatever happens to the rest, and so
/// do labels.
fn main_folder<'a>(folders: &[&'a Folder], there: &[Uuid]) -> Option<&'a Folder> {
    let moves = |folder: &&&Folder| {
        folder.label.is_none() && !matches!(folder.role, Some(FolderRole::Sent | FolderRole::Drafts))
    };
    let all: Vec<_> = folders.iter().filter(|folder| there.contains(&folder.id)).filter(moves).collect();
    all.iter().find(|folder| folder.role == Some(FolderRole::Inbox)).or(all.first()).map(|folder| **folder)
}

/// What takes back a change that is about a conversation itself, and not about where it is. Nothing if it is like that
/// already.
fn back(line: &ThreadLine, change: Change) -> Option<Change> {
    let is_done = line.to_do.as_ref().is_some_and(|to_do| to_do.is_done);
    match change {
        Change::Read(on) => (line.unread == on).then_some(Change::Read(!on)),
        Change::Flag(on) => (line.flagged != on).then_some(Change::Flag(!on)),
        Change::ToAnswer(on) => (line.to_answer != on).then_some(Change::ToAnswer(!on)),
        Change::Done(on) => (is_done != on).then_some(Change::Done(!on)),
        Change::NoToDo(on) => (line.to_do.is_none() != on).then_some(Change::NoToDo(!on)),
        Change::Mute(on) => (line.muted != on).then_some(Change::Mute(!on)),
        Change::Label { label, on } => (line.labels.contains(&label) != on).then_some(Change::Label { label, on: !on }),
        Change::Vouch(on) => Some(Change::Vouch(!on)),
        Change::Sort(_) => Some(Change::Sort(line.kind)),
        Change::Snooze(_) => Some(Change::Snooze(line.snoozed_until)),
        Change::Remind(_) => Some(Change::Remind(line.reminder.as_ref().map(|reminder| reminder.at))),
        Change::Move(_) | Change::MoveTo(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::Kind;
    use jiff::Timestamp;

    use super::*;

    fn line() -> ThreadLine {
        let line = serde_json::json!({
            "id": Uuid::from_u128(1), "mailbox": Uuid::nil(), "subject": "Boat", "people": [], "beginning": "",
            "at": Timestamp::UNIX_EPOCH, "mails": 1, "unread": true, "flagged": false, "has_files": false,
            "kind": "for_you", "to_answer": true, "to_remember": false,
        });
        serde_json::from_value(line).unwrap()
    }

    #[test]
    fn only_what_changes_is_taken_back() {
        let line = line();
        assert_eq!(back(&line, Change::Read(true)), Some(Change::Read(false)));
        assert_eq!(back(&line, Change::Read(false)), None, "it is unread already");
        assert_eq!(back(&line, Change::Flag(true)), Some(Change::Flag(false)));
        assert_eq!(back(&line, Change::ToAnswer(true)), None);
        assert_eq!(back(&line, Change::NoToDo(true)), None, "there was none");
        assert_eq!(back(&line, Change::Sort(Kind::News)), Some(Change::Sort(Kind::ForYou)));
        assert_eq!(back(&line, Change::Snooze(Some(Timestamp::now()))), Some(Change::Snooze(None)));
    }

    #[test]
    fn a_conversation_comes_back_to_the_inbox_first() {
        let folder = |id, role, label: Option<Uuid>| Folder {
            id: Uuid::from_u128(id),
            name: String::new(),
            role,
            unread: 0,
            label,
        };
        let all = [
            folder(1, Some(FolderRole::Sent), None),
            folder(2, None, Some(Uuid::nil())),
            folder(3, None, None),
            folder(4, Some(FolderRole::Inbox), None),
        ];
        let folders: Vec<&Folder> = all.iter().collect();
        let found = |there: &[u128]| {
            let there: Vec<Uuid> = there.iter().copied().map(Uuid::from_u128).collect();
            main_folder(&folders, &there).map(|folder| folder.id.as_u128())
        };
        assert_eq!(found(&[1, 2, 3, 4]), Some(4));
        assert_eq!(found(&[1, 2, 3]), Some(3));
        assert_eq!(found(&[1, 2]), None, "what somebody sent stays where it is");
    }

    #[test]
    fn those_with_the_same_change_go_together() {
        let mut before = MailBefore::default();
        (1..=3).for_each(|id| before.add(Uuid::from_u128(id), Change::Flag(id == 2)));
        assert_eq!(before.0.len(), 2);
        assert_eq!(before.0[0].0, [Uuid::from_u128(1), Uuid::from_u128(3)]);
    }
}
