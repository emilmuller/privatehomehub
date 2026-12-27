//! What the assistant does with files that somebody uploaded without choosing a place, and where they are afterwards.

use std::collections::{HashMap, HashSet};

use hub_protocol::{
    Audience, Became, File, FileKind,
    ai::{ConversationState, TaskRun, handling::Handling},
};
use hub_words::{listed, many};
use uuid::Uuid;

use super::places::Where;

/// So many names say what is in a place. The rest is counted.
const NAMED: usize = 3;

/// Files that were put away together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch {
    /// `None` until the assistant begins.
    pub run: Option<TaskRun>,
    /// How each was called when it was uploaded.
    names: HashMap<Uuid, String>,
    /// As they are now. What is gone for good is missing.
    pub files: Vec<File>,
    /// How many were uploaded.
    count: usize,
    /// Files that were there already and that something uploaded has become.
    became: HashMap<Uuid, Became>,
    /// How many of those that were uploaded are such a file now.
    joined: usize,
}

/// How far it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Working,
    /// The assistant waits for an answer.
    Asks,
    Done,
    Failed,
    Undone,
}

/// Where some of them are.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Spot {
    Folder(Where),
    /// Photos that are in no folder are on the wall and not among the files.
    Photos(Audience),
    Trash,
}

/// The files of one batch that are in the same place.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed<'a> {
    pub spot: Spot,
    pub space: Audience,
    pub files: Vec<&'a File>,
}

/// What became of these files, the newest first. Those that the assistant does not know of yet are a batch of their own.
pub fn batches(handling: &Handling, ids: &[Uuid]) -> Vec<Batch> {
    let now: HashMap<Uuid, &File> = handling.files.iter().map(|file| (file.id, file)).collect();
    let mut wanted: HashSet<Uuid> = ids.iter().copied().collect();
    let mut all: Vec<Batch> = Vec::new();
    for one in &handling.handled {
        if !wanted.remove(&one.id) {
            continue;
        }
        // Somebody wants it to be organized once more, and what was done before no longer counts.
        let is_new = now.get(&one.id).is_some_and(|file| file.unsorted);
        let run = one.run.as_ref().filter(|run| !is_new || run.state == ConversationState::Working);
        let talk = run.map(|run| run.conversation);
        let known = all.iter().position(|batch| batch.run.as_ref().map(|run| run.conversation) == talk);
        let place = known.unwrap_or_else(|| {
            all.push(Batch { run: run.cloned(), ..Batch::default() });
            all.len() - 1
        });
        let batch = &mut all[place];
        batch.count += 1;
        batch.names.insert(one.id, one.title.clone());
        let Some(file) = now.get(&one.id) else { continue };
        match file.became.and_then(|became| Some((became, now.get(&became.file)?))) {
            Some((became, other)) => {
                batch.joined += 1;
                if batch.became.insert(other.id, became).is_none() {
                    batch.files.push((*other).clone());
                }
            }
            None => batch.files.push((*file).clone()),
        }
    }
    if !wanted.is_empty() {
        match all.iter_mut().find(|batch| batch.run.is_none()) {
            Some(batch) => batch.count += wanted.len(),
            None => all.insert(0, Batch { count: wanted.len(), ..Batch::default() }),
        }
    }
    all
}

/// The files that the assistant still has something to do with, or a question about, for whoever opens the app again.
pub fn unfinished(handling: &Handling) -> Vec<Uuid> {
    let waits = |id: Uuid| handling.files.iter().any(|file| file.id == id && file.unsorted);
    let open = handling.handled.iter().filter(|one| match &one.run {
        Some(run) => matches!(run.state, ConversationState::Working | ConversationState::Waiting),
        None => waits(one.id),
    });
    open.map(|one| one.id).collect()
}

impl Batch {
    pub fn ids(&self) -> Vec<Uuid> {
        self.names.keys().copied().collect()
    }

    pub fn stage(&self) -> Stage {
        match &self.run {
            // Whatever was said about it was deleted.
            None if self.known() == self.count && self.files.iter().all(|file| !file.unsorted) => Stage::Done,
            None => Stage::Working,
            Some(run) if run.undone => Stage::Undone,
            Some(run) => match run.state {
                ConversationState::Waiting => Stage::Asks,
                ConversationState::Working => Stage::Working,
                ConversationState::Failed => Stage::Failed,
                ConversationState::Idle => Stage::Done,
            },
        }
    }

    /// How many of those that were uploaded are still there, on their own or as a version of another one.
    fn known(&self) -> usize {
        self.files.len() - self.became.len() + self.joined
    }

    pub fn title(&self) -> String {
        let files = many(self.count, "file", "files");
        match self.stage() {
            Stage::Working => format!("Organizing {files}"),
            Stage::Asks | Stage::Done => format!("Organized {files}"),
            Stage::Failed => format!("Couldn't organize {files}"),
            Stage::Undone => "Undone".into(),
        }
    }

    /// Whether the assistant has already put away some of them.
    pub fn has_begun(&self) -> bool {
        self.run.is_some() && self.files.iter().any(|file| file.parent.is_some())
    }

    /// Where they are, in the order in which they were uploaded. What is in no folder comes after all others, and what was
    /// deleted at the end.
    pub fn places(&self) -> Vec<Placed<'_>> {
        let mut all: Vec<Placed<'_>> = Vec::new();
        for file in &self.files {
            let spot = spot_of(file);
            match all.iter_mut().find(|placed| placed.spot == spot) {
                Some(placed) => placed.files.push(file),
                None => all.push(Placed { spot, space: file.space, files: vec![file] }),
            }
        }
        all.sort_by_key(|placed| match placed.spot {
            Spot::Photos(_) | Spot::Folder(Where::Folder(_)) => 0,
            Spot::Folder(_) => 1,
            Spot::Trash => 2,
        });
        all
    }

    /// What to say beside the name of a file: that it was there before, or how it was called when it was uploaded.
    pub fn aside(&self, file: &File) -> Option<String> {
        match self.became.get(&file.id) {
            Some(became) if became.was_same => Some("already there".into()),
            Some(_) => Some("new version".into()),
            None => {
                let name = self.names.get(&file.id).filter(|name| **name != file.name)?;
                Some(format!("was {name}"))
            }
        }
    }
}

fn spot_of(file: &File) -> Spot {
    match file.kind {
        _ if file.trashed_at.is_some() => Spot::Trash,
        FileKind::Photo | FileKind::Video if file.parent.is_none() => Spot::Photos(file.space),
        _ => Spot::Folder(Where::around(file)),
    }
}

/// What is in one place, by name as far as there is room.
pub fn names(files: &[&File]) -> String {
    let more = files.len().saturating_sub(NAMED);
    // One more takes no more room than saying that there is one.
    let named = if more <= 1 { files.len() } else { NAMED };
    let mut names: Vec<String> = files[..named].iter().map(|file| file.name.clone()).collect();
    if named < files.len() {
        names.push(format!("{} more", files.len() - named));
    }
    listed(&names)
}

#[cfg(test)]
mod tests {
    use hub_protocol::{
        ai::handling::{Handled, Outcome, Reading},
        notices::{Thing, ThingKind},
    };
    use jiff::Timestamp;

    use super::{super::tests::file, *};

    fn handled(file: &File, name: &str, run: Option<&TaskRun>) -> Handled {
        Handled {
            id: file.id,
            thing: Thing::new(ThingKind::File, file.id),
            from: String::new(),
            title: name.into(),
            at: Timestamp::UNIX_EPOCH,
            outcome: Outcome::Work,
            why: String::new(),
            model: None,
            request: None,
            told: None,
            is_announced: false,
            reading: Reading::Untouched,
            run: run.cloned(),
        }
    }

    fn run(state: ConversationState) -> TaskRun {
        TaskRun {
            conversation: Uuid::new_v4(),
            at: Timestamp::UNIX_EPOCH,
            state,
            summary: String::new(),
            did: Vec::new(),
            saved: Vec::new(),
            can_undo: true,
            undone: false,
            question: None,
            approval: None,
        }
    }

    #[test]
    fn what_was_uploaded_together_is_shown_by_place() {
        let bills = Uuid::new_v4();
        let mut bill = File { parent: Some(bills), ..file("Power bill May.pdf", FileKind::File) };
        let other = File { parent: Some(bills), ..file("Water.pdf", FileKind::File) };
        let copy = File { trashed_at: Some(Timestamp::UNIX_EPOCH), ..file("copy.pdf", FileKind::File) };
        let photo = File { space: Audience::Private, ..file("IMG_1.jpg", FileKind::Photo) };
        let before = file("old.txt", FileKind::File);
        let deleted = file("chat.txt", FileKind::File);
        let (now, earlier) = (run(ConversationState::Waiting), run(ConversationState::Idle));
        let handling = Handling {
            handled: vec![
                handled(&copy, "copy.pdf", Some(&now)),
                handled(&bill, "scan_1.pdf", Some(&now)),
                handled(&photo, "IMG_1.jpg", Some(&now)),
                handled(&other, "Water.pdf", Some(&now)),
                handled(&before, "old.txt", Some(&earlier)),
                handled(&deleted, "chat.txt", None),
            ],
            files: [&photo, &copy, &bill, &other, &before, &deleted].map(File::clone).into(),
            ..Handling::default()
        };
        assert_eq!(unfinished(&handling), [copy.id, bill.id, photo.id, other.id]);
        let waits = Uuid::new_v4();
        let all = batches(&handling, &[bill.id, copy.id, photo.id, other.id, waits]);
        assert_eq!(all.iter().map(Batch::title).collect::<Vec<_>>(), ["Organizing 1 file", "Organized 4 files"]);
        assert_eq!((all[0].stage(), all[1].stage()), (Stage::Working, Stage::Asks));
        assert_eq!(batches(&handling, &[deleted.id])[0].stage(), Stage::Done);
        let places = all[1].places();
        let spots: Vec<_> = places.iter().map(|placed| (placed.spot.clone(), names(&placed.files))).collect();
        assert_eq!(
            spots,
            [
                (Spot::Folder(Where::Folder(bills)), "Power bill May.pdf and Water.pdf".into()),
                (Spot::Photos(Audience::Private), "IMG_1.jpg".into()),
                (Spot::Trash, "copy.pdf".into()),
            ]
        );
        assert_eq!(all[1].aside(&bill), Some("was scan_1.pdf".into()));
        assert_eq!(all[1].aside(&other), None);
        bill.name = "scan_1.pdf".into();
        assert_eq!(all[1].aside(&bill), None);
    }

    #[test]
    fn a_newer_version_is_shown_where_the_older_one_was() {
        let trips = Uuid::new_v4();
        let ticket = File { parent: Some(trips), ..file("Tickets to Lisbon.pdf", FileKind::File) };
        let joins = |name: &str, was_same: bool| File {
            trashed_at: Some(Timestamp::UNIX_EPOCH),
            became: Some(Became { file: ticket.id, was_same }),
            ..file(name, FileKind::File)
        };
        for (new, says) in [(joins("changed.pdf", false), "new version"), (joins("again.pdf", true), "already there")] {
            let handling = Handling {
                handled: vec![handled(&new, &new.name, Some(&run(ConversationState::Idle)))],
                files: vec![new.clone(), ticket.clone()],
                ..Handling::default()
            };
            let all = batches(&handling, &[new.id]);
            assert_eq!((all[0].title(), all[0].stage()), ("Organized 1 file".into(), Stage::Done));
            let places = all[0].places();
            assert_eq!((places.len(), &places[0].spot), (1, &Spot::Folder(Where::Folder(trips))));
            assert_eq!((places[0].files[0].id, all[0].aside(places[0].files[0])), (ticket.id, Some(says.into())));
        }
    }

    #[test]
    fn many_names_are_cut_short() {
        let files: Vec<File> = (1..=6).map(|n| file(&format!("{n}.pdf"), FileKind::File)).collect();
        let files: Vec<&File> = files.iter().collect();
        assert_eq!(names(&files[..4]), "1.pdf, 2.pdf, 3.pdf and 4.pdf");
        assert_eq!(names(&files), "1.pdf, 2.pdf, 3.pdf and 3 more");
    }
}
