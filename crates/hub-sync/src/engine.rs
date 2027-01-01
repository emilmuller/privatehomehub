//! Does what the rules in [`plan`](crate::plan) say, one round after the other, until the hub and the disk are the same.
//!
//! Everything can stop at any point: the hub goes away, the computer loses its power. What was done is seen on the disk
//! and on the hub the next time, so nothing has to be remembered about half-done steps.

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
    time::{Duration, SystemTime},
};

use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use hub_client::{
    Error, Session, fingerprint,
    protocol::{
        ChangeFile, Destination, File, FileKind, NewFolder, NewUpload, ProblemCode, Replaces, SameName, Seen, Tree,
        TreeItem, split_name,
    },
};
use jiff::{Timestamp, ZonedDateTime};
use tokio::time::Instant;
use uuid::Uuid;

use crate::{
    books::{Books, BooksError},
    disk::{Disk, Entry, Facts, Version, join, moved, name, parent},
    place::{Node, Print, Spot, Tag, is_clutter},
    plan::{Local, Meanwhile, Placed, Step, Who, Work, plan},
};

/// How many files are read or sent at the same time.
const HANDS: usize = 4;

/// Deleting more than this for everybody needs a word from the person.
pub const MANY: u64 = 100;

/// Whoever deletes a lot may take their time. What follows within this time belongs together.
const AT_ONCE: Duration = Duration::from_secs(60);

/// What the hub does for us.
pub trait Remote: Clone + Send + Sync + 'static {
    fn tree(&self, since: Option<String>) -> impl Future<Output = Result<Tree, Error>> + Send;
    fn add_folder(&self, folder: NewFolder) -> impl Future<Output = Result<File, Error>> + Send;
    fn change(&self, id: Uuid, change: ChangeFile) -> impl Future<Output = Result<(), Error>> + Send;
    fn trash(&self, id: Uuid, seen: Seen) -> impl Future<Output = Result<(), Error>> + Send;
    fn send(&self, file: std::fs::File, new: NewUpload) -> impl Future<Output = Result<File, Error>> + Send;
}

impl Remote for Session {
    async fn tree(&self, since: Option<String>) -> Result<Tree, Error> {
        Self::tree(self, since.as_deref()).await
    }

    async fn add_folder(&self, folder: NewFolder) -> Result<File, Error> {
        self.create_folder(&folder).await
    }

    async fn change(&self, id: Uuid, change: ChangeFile) -> Result<(), Error> {
        self.change_file(id, &change).await.map(drop)
    }

    async fn trash(&self, id: Uuid, seen: Seen) -> Result<(), Error> {
        self.move_to_trash_if(id, seen).await
    }

    async fn send(&self, file: std::fs::File, new: NewUpload) -> Result<File, Error> {
        self.send_file(&mut tokio::fs::File::from_std(file), &new, |_| {}).await
    }
}

/// Why nothing goes on until something else happens.
#[derive(Debug, thiserror::Error)]
pub enum Halt {
    #[error(transparent)]
    Hub(#[from] Error),
    #[error(transparent)]
    Books(#[from] BooksError),
    #[error("the folder cannot be read: {0}")]
    Disk(io::Error),
}

/// What somebody deleted here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Gone {
    pub files: u64,
    pub folders: u64,
}

impl Gone {
    pub fn all(self) -> u64 {
        self.files + self.folders
    }
}

/// What people may want to know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// How many files are on their way to the hub, or wait for it.
    pub busy: usize,
    /// Set if so much was deleted here that somebody should say whether it is meant for everybody.
    pub deletes: Option<Gone>,
    pub troubles: Vec<Problem>,
}

/// One thing that does not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub name: String,
    pub why: Why,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The hub says so, in words for people.
    Refused(String),
    /// It was moved back to where it was, because the hub did not allow the move.
    PutBack(String),
    Disk(String),
}

struct Trouble {
    problem: Problem,
    tries: u32,
    again: Instant,
}

struct Running {
    spot: Option<Spot>,
    arrives: Option<(Destination, String)>,
}

struct Done {
    work: Work,
    /// What the hub had when the work began.
    against: Option<Print>,
    result: Result<Outcome, Error>,
}

enum Outcome {
    Sent {
        id: Uuid,
        content: Print,
        version: Version,
    },
    /// Nothing was sent. This is what the file is.
    Read {
        content: Option<Print>,
        version: Version,
    },
}

type Job = futures::future::BoxFuture<'static, Done>;

pub struct Engine<R, D> {
    remote: R,
    disk: Arc<D>,
    books: Books,
    local: Local,
    /// Folders on the disk to look at again.
    stale: HashSet<String>,
    /// Whether the hub may have news.
    ask: bool,
    jobs: FuturesUnordered<Job>,
    running: HashMap<Who, Running>,
    /// What is finished but waits until we have heard from the hub what it made of it.
    done: Vec<Done>,
    troubles: HashMap<Who, Trouble>,
    refused: HashSet<Node>,
    /// What this computer changed on the hub, and how it should be there now.
    made: HashMap<Uuid, TreeItem>,
    put_back: Vec<Problem>,
    deletes: Option<Gone>,
    may_delete: bool,
    /// Something seemed to be deleted but was only moved meanwhile, so everything is looked at once more.
    looks_again: bool,
    /// How much was deleted for everybody lately, and when the last of it was.
    deleted: Option<(u64, Instant)>,
    waiting: usize,
    /// Whose edits these are, for the names of copies.
    who: String,
}

impl<R: Remote, D: Disk> Engine<R, D> {
    pub fn new(remote: R, disk: Arc<D>, books: Books, who: String) -> Self {
        Self {
            remote,
            disk,
            books,
            local: Local::default(),
            stale: HashSet::from([String::new()]),
            ask: true,
            jobs: FuturesUnordered::new(),
            running: HashMap::new(),
            done: Vec::new(),
            troubles: HashMap::new(),
            refused: HashSet::new(),
            made: HashMap::new(),
            put_back: Vec::new(),
            deletes: None,
            may_delete: false,
            looks_again: false,
            deleted: None,
            waiting: 0,
            who,
        }
    }

    pub fn state(&self) -> State {
        // Something in use is nothing to worry about until it goes on for a while.
        let lasting = self.troubles.values().filter(|trouble| trouble.tries >= 4);
        let mut troubles: Vec<_> = lasting.map(|t| t.problem.clone()).chain(self.put_back.iter().cloned()).collect();
        troubles.sort_by(|a, b| a.name.cmp(&b.name));
        State { busy: self.waiting + self.running.len(), deletes: self.deletes, troubles }
    }

    /// The hub may have something new.
    pub fn hub_has_news(&mut self) {
        self.ask = true;
    }

    /// Something happened in this folder. `None` if it is not known where.
    pub fn disk_has_news(&mut self, folder: Option<&str>) {
        match folder {
            // One that we don't know is seen when its parent is looked at.
            Some(folder) => {
                let mut folder = folder;
                while !folder.is_empty() && !self.local.0.contains_key(folder) {
                    folder = parent(folder);
                }
                self.stale.insert(folder.into());
            }
            None => {
                self.local = Local::default();
                self.stale.insert(String::new());
            }
        }
    }

    /// Everything that was deleted here may be deleted for everybody.
    pub fn delete_them(&mut self) {
        self.may_delete = true;
    }

    /// Everything that was deleted here comes back.
    pub fn bring_them_back(&mut self) -> Result<(), Halt> {
        let plan = self.plan();
        let mut nodes = Vec::new();
        for step in plan.steps {
            let Step::Trash { id, .. } = step else { continue };
            let mut next = vec![id];
            while let Some(id) = next.pop() {
                nodes.push(Node::Item(id));
                next.extend(self.books.items.values().filter(|item| item.parent == Some(id)).map(|item| item.id));
            }
        }
        self.books.note(vec![], &nodes)?;
        self.deletes = None;
        Ok(())
    }

    /// The person has read them.
    pub fn forget_notices(&mut self) {
        self.put_back.clear();
    }

    /// Tries everything again that did not work.
    pub fn try_again(&mut self) {
        let now = Instant::now();
        for trouble in self.troubles.values_mut() {
            trouble.again = now;
        }
    }

    /// When something should be tried again.
    pub fn next_try(&self) -> Option<Instant> {
        self.troubles.values().map(|trouble| trouble.again).min()
    }

    /// Waits for files that are being read or sent. `false` if there are none.
    pub async fn next_done(&mut self) -> bool {
        match self.jobs.next().await {
            Some(done) => {
                self.finished(done);
                true
            }
            None => false,
        }
    }

    fn finished(&mut self, done: Done) {
        // Whatever came of it, the hub knows more about it now.
        self.ask |= !matches!(done.result, Ok(Outcome::Read { .. }));
        self.done.push(done);
    }

    /// One round. `true` if there may be more to do right away.
    pub async fn round(&mut self) -> Result<bool, Halt> {
        while let Some(Some(done)) = self.jobs.next().now_or_never() {
            self.finished(done);
        }
        if self.ask {
            let tree = self.remote.tree(self.books.cursor.clone()).await?;
            let lost = self.books.learn(tree)?;
            // The hub did not say that somebody deleted these. What is still here in full goes back to the hub.
            let lost: Vec<Node> = lost.into_iter().map(Node::Item).collect();
            self.books.note(self.own_news(), &lost)?;
            self.made.clear();
            self.ask = false;
        }
        self.look()?;
        // One by one, so that the others are still there if the hub goes away.
        while !self.done.is_empty() {
            let done = self.done.remove(0);
            self.finish(done)?;
            self.look()?;
        }
        if !self.look_at_twins()? {
            return Ok(true);
        }

        let plan = self.plan();
        self.refused.retain(|node| {
            let settled = plan.settled.iter().any(|(settled, _)| settled == node);
            !settled && self.books.placed.contains_key(node)
        });
        if !plan.forgotten.is_empty() {
            let gone = self.really_gone(plan.forgotten)?;
            self.books.note(plan.settled, &gone)?;
            return Ok(true);
        }
        self.books.note(plan.settled, &[])?;
        self.waiting = plan.steps.iter().filter(|step| matches!(step, Step::Work(_))).count();

        let gone = self.gone(&plan.steps);
        let deleted = gone.all();
        // A question that somebody has not answered yet does not answer itself with time.
        if self.deletes.is_none() {
            self.deleted = self.deleted.filter(|(_, last)| last.elapsed() < AT_ONCE);
        }
        let lately = self.deleted.map_or(0, |(count, _)| count);
        let is_too_much = deleted > 0 && lately + deleted > MANY && !self.may_delete;
        // Nobody should be asked about something that is only being moved.
        if is_too_much && self.deletes.is_none() && !self.looks_again {
            let mut trash =
                plan.steps.iter().filter_map(|step| if let Step::Trash { id, .. } = step { Some(*id) } else { None });
            if trash.any(|id| self.is_still_here(id).unwrap_or(true)) {
                self.looks_again = true;
                self.disk_has_news(None);
                return Ok(true);
            }
        }
        self.looks_again = false;
        self.deletes = is_too_much.then_some(gone);
        if self.may_delete && deleted == 0 && plan.steps.is_empty() {
            self.may_delete = false;
            self.deleted = None;
        }

        // What went wrong and is not wanted any more is no trouble.
        let (now, wanted) = (Instant::now(), plan.steps.iter().map(Step::who).collect::<HashSet<_>>());
        self.troubles.retain(|who, trouble| trouble.again > now || wanted.contains(who));

        let mut goes_on = false;
        let mut files: HashMap<String, Vec<(Who, String, Tag, Facts)>> = HashMap::new();
        for step in plan.steps {
            if self.deletes.is_some() && matches!(step, Step::Trash { .. }) {
                continue;
            }
            tracing::debug!(?step);
            let who = step.who();
            let called = step.name(&self.books.items).to_owned();
            let result = match step {
                Step::MakeFile { id, folder, name } => {
                    if let Some((tag, facts)) = self.facts(id) {
                        files.entry(folder).or_default().push((who, name, tag, facts));
                    }
                    continue;
                }
                Step::Work(work) => {
                    if self.running.len() < HANDS {
                        self.waiting -= 1;
                        goes_on |= self.begin(work);
                    }
                    continue;
                }
                step => self.take(step).await,
            };
            match result {
                Ok(()) => {
                    self.troubles.remove(&who);
                    goes_on = true;
                }
                Err(error) => {
                    self.trouble(who, called, error)?;
                    goes_on = true;
                }
            }
        }
        for (folder, files) in files {
            self.stale.insert(folder.clone());
            for some in files.chunks(500) {
                let new: Vec<_> = some.iter().map(|(_, name, tag, facts)| (name.clone(), *tag, *facts)).collect();
                let results = self.disk.make_files(&folder, &new);
                for ((who, name, ..), result) in some.iter().zip(results) {
                    goes_on = true;
                    match result {
                        Ok(()) => _ = self.troubles.remove(who),
                        Err(error) => self.trouble(*who, name.clone(), error.into())?,
                    }
                }
            }
        }
        Ok(goes_on || self.ask)
    }

    /// What this computer changed itself is nothing new to it. So somebody may delete it here right afterwards.
    fn own_news(&self) -> Vec<(Node, Placed)> {
        let mut known = Vec::new();
        for (id, made) in &self.made {
            let (Some(item), Some(placed)) = (self.books.items.get(id), self.books.placed.get(&Node::Item(*id))) else {
                continue;
            };
            if *item == (TreeItem { revision: item.revision, ..made.clone() }) {
                known.push((Node::Item(*id), Placed { revision: item.revision, ..placed.clone() }));
            }
        }
        known
    }

    fn plan(&self) -> crate::plan::Plan {
        let now = Instant::now();
        let troubled = self.troubles.iter().filter(|(_, trouble)| trouble.again > now).map(|(who, _)| *who);
        let meanwhile = Meanwhile {
            skip: self.running.keys().copied().chain(troubled).collect(),
            arriving: self.running.values().filter_map(|running| running.arrives.clone()).collect(),
            refused: self.refused.clone(),
        };
        plan(&self.books.items, &self.books.spaces, &self.books.placed, &self.local, &meanwhile)
    }

    /// What these steps would delete for everybody.
    fn gone(&self, steps: &[Step]) -> Gone {
        let trash =
            steps.iter().filter_map(|step| if let Step::Trash { id, seen } = step { Some((id, seen)) } else { None });
        let mut gone = Gone::default();
        let mut inside: Option<HashMap<Uuid, Vec<Uuid>>> = None;
        for (id, seen) in trash {
            let is_folder = |item: &TreeItem| item.kind == FileKind::Folder;
            if !self.books.items.get(id).is_some_and(is_folder) {
                gone.files += seen.things;
                continue;
            }
            let inside = inside.get_or_insert_with(|| {
                let mut inside = HashMap::<_, Vec<_>>::new();
                for item in self.books.items.values().filter(|item| is_folder(item)) {
                    if let Some(parent) = item.parent {
                        inside.entry(parent).or_default().push(item.id);
                    }
                }
                inside
            });
            // No more often than there are things, in case folders are in each other.
            let (mut folders, mut next) = (0, vec![*id]);
            while let Some(id) = next.pop().filter(|_| folders < seen.things) {
                folders += 1;
                next.extend(inside.get(&id).into_iter().flatten());
            }
            gone.folders += folders;
            gone.files += seen.things - folders;
        }
        gone
    }

    /// Reads the folders that may have changed.
    fn look(&mut self) -> Result<(), Halt> {
        let mut folders: Vec<String> = std::mem::take(&mut self.stale).into_iter().collect();
        while let Some(folder) = folders.pop() {
            let entries = match self.disk.list(&folder) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound && !folder.is_empty() => {
                    self.drop_folder(&folder);
                    folders.push(parent(&folder).into());
                    continue;
                }
                // Something that cannot be read is not something that is not there.
                Err(error) => {
                    let error = io::Error::new(error.kind(), format!("“{folder}”: {error}"));
                    self.stale.insert(folder);
                    self.stale.extend(folders);
                    return Err(Halt::Disk(error));
                }
            };
            let before: HashMap<String, u64> = self
                .local
                .0
                .get(&folder)
                .into_iter()
                .flatten()
                .filter(|entry| entry.is_dir)
                .map(|entry| (entry.name.clone(), entry.key))
                .collect();
            let now: HashMap<&str, u64> =
                entries.iter().filter(|entry| entry.is_dir).map(|entry| (entry.name.as_str(), entry.key)).collect();
            for (name, key) in &before {
                if now.get(name.as_str()) != Some(key) {
                    self.drop_folder(&join(&folder, name));
                }
            }
            for name in now.keys() {
                let path = join(&folder, name);
                if !self.local.0.contains_key(&path) {
                    folders.push(path);
                }
            }
            self.local.0.insert(folder, entries);
        }
        Ok(())
    }

    /// What somebody moved while the folders were read may be in two of them. Then one was read too early. `false` if
    /// somebody still does.
    fn look_at_twins(&mut self) -> Result<bool, Halt> {
        for _ in 0..10 {
            let mut seen: HashMap<u64, &String> = HashMap::new();
            let mut twins = HashSet::new();
            for (folder, entries) in &self.local.0 {
                for entry in entries {
                    if let Some(other) = seen.insert(entry.key, folder) {
                        twins.extend([other.clone(), folder.clone()]);
                    }
                }
            }
            if twins.is_empty() {
                return Ok(true);
            }
            self.stale.extend(twins);
            self.look()?;
        }
        Ok(false)
    }

    /// Whether this, or anything that goes with it, is in the folder although nobody saw it there.
    fn is_still_here(&self, id: Uuid) -> io::Result<bool> {
        let mut inside: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        if self.books.items.get(&id).is_some_and(|item| item.kind == FileKind::Folder) {
            for item in self.books.items.values() {
                if let Some(parent) = item.parent {
                    inside.entry(parent).or_default().push(item.id);
                }
            }
        }
        let mut next = vec![id];
        while let Some(id) = next.pop() {
            next.extend(inside.remove(&id).into_iter().flatten());
            if self.is_unseen(Node::Item(id))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Without what is only being moved. If that was forgotten, it would be made a second time.
    fn really_gone(&mut self, nodes: Vec<Node>) -> Result<Vec<Node>, Halt> {
        let mut gone = Vec::new();
        let mut others = Vec::new();
        for node in nodes {
            match self.is_unseen(node) {
                Ok(false) => gone.push(node),
                Ok(true) => others.push((node, None)),
                Err(error) => others.push((node, Some(error.into()))),
            }
        }
        for (node, error) in others {
            let error = error.unwrap_or_else(|| self.look_again());
            let name = self.books.placed.get(&node).map(|placed| placed.spot.name.clone()).unwrap_or_default();
            self.trouble(Who::Known(node), name, error)?;
        }
        Ok(gone)
    }

    fn is_unseen(&self, node: Node) -> io::Result<bool> {
        let Some(placed) = self.books.placed.get(&node).filter(|placed| placed.key != 0) else { return Ok(false) };
        // Where only programs put things, nobody looks, and what lost its tag is something else now.
        Ok(self.disk.find(placed.key)?.is_some_and(|path| !path.split('/').any(is_clutter))
            && self.find(|entry| entry.key == placed.key).is_none())
    }

    fn look_again(&mut self) -> Error {
        self.disk_has_news(None);
        io::Error::other("Someone is moving it.").into()
    }

    fn drop_folder(&mut self, folder: &str) {
        let below = format!("{folder}/");
        self.local.0.retain(|path, _| path != folder && !path.starts_with(&below));
    }

    fn facts(&self, id: Uuid) -> Option<(Tag, Facts)> {
        let item = self.books.items.get(&id)?;
        let modified = SystemTime::try_from(item.edited_at.unwrap_or(item.taken_at)).unwrap_or(SystemTime::UNIX_EPOCH);
        Some((Tag { node: Node::Item(id), content: Print::of(item) }, Facts { size: item.size, modified }))
    }

    async fn take(&mut self, step: Step) -> Result<(), Error> {
        match step {
            Step::MakeFolder { node, at } => {
                self.stale.insert(parent(&at).into());
                self.disk.make_folder(&at, &Tag { node, content: None })?;
            }
            Step::PutTag { at, tag, key } => {
                self.stale.insert(parent(&at).into());
                // Something new may be where it was, but only takes its place if it is gone.
                if self.is_unseen(tag.node)? {
                    return Err(self.look_again());
                }
                if let Some(mut placed) = self.books.placed.get(&tag.node).cloned() {
                    placed.key = key;
                    self.books.note(vec![(tag.node, placed)], &[]).map_err(io::Error::other)?;
                }
                self.disk.put_tag(&at, key, &tag, None)?;
            }
            Step::TakeTag { node, at, key } => {
                self.stale.insert(parent(&at).into());
                self.forget(node)?;
                self.disk.take_tag(&at, key)?;
            }
            Step::MoveHere { node, key, from, to, spot } => {
                self.stale.extend([parent(&from).into(), parent(&to).into()]);
                self.disk.rename(&from, key, &to)?;
                self.drop_folder(&from);
                self.note_spot(node, spot)?;
            }
            Step::GiveBack { key, from, to } => {
                self.stale.insert(parent(&from).into());
                self.disk.rename(&from, key, &to)?;
                self.drop_folder(&from);
            }
            Step::MoveThere { id, name, to, spot } => {
                self.ask = true;
                let change = ChangeFile { name, move_to: to, ..Default::default() };
                self.remote.change(id, change.clone()).await?;
                let node = Node::Item(id);
                // If somebody else moves it before we hear about it, that was later, and is what counts.
                self.note_spot(node, spot)?;
                if let (Some(item), Some(placed)) = (self.books.items.get(&id), self.books.placed.get(&node))
                    && item.revision == placed.revision
                {
                    let mut made = item.clone();
                    made.name = change.name.unwrap_or(made.name);
                    (made.space, made.parent) = to.map_or((made.space, made.parent), |to| (to.space, to.parent));
                    self.made.insert(id, made);
                }
            }
            Step::AddFolder { at, key, to, spot } => {
                self.ask = true;
                self.stale.insert(parent(&at).into());
                let new = NewFolder {
                    space: to.space,
                    parent: to.parent,
                    name: spot.name.clone(),
                    keep_out_of_photos: false,
                };
                let folder = self.remote.add_folder(new).await?;
                let node = Node::Item(folder.id);
                self.disk.put_tag(&at, key, &Tag { node, content: None }, None)?;
                let placed = Placed { spot, key, revision: 0, content: None, is_newer: false };
                self.books.note(vec![(node, placed)], &[]).map_err(io::Error::other)?;
                let made = TreeItem {
                    id: folder.id,
                    space: folder.space,
                    parent: folder.parent,
                    kind: folder.kind,
                    name: folder.name,
                    size: folder.size,
                    content: None,
                    taken_at: folder.taken_at,
                    edited_at: None,
                    revision: 0,
                };
                self.made.insert(folder.id, made);
            }
            Step::Renew { id, at, key } => {
                self.stale.insert(parent(&at).into());
                if let Some((tag, facts)) = self.facts(id) {
                    self.disk.renew(&at, key, &tag, facts)?;
                }
            }
            Step::RemoveFile { node, at, key } => {
                self.stale.insert(parent(&at).into());
                self.note_removal(node)?;
                self.disk.remove_file(&at, key)?;
            }
            Step::RemoveShell { at, key } => {
                self.stale.insert(parent(&at).into());
                self.disk.remove_file(&at, key)?;
            }
            Step::RemoveFolder { node, at, key } => {
                self.stale.insert(parent(&at).into());
                self.note_removal(node)?;
                self.disk.remove_folder(&at, key)?;
            }
            Step::Trash { id, seen } => {
                if self.is_still_here(id)? {
                    return Err(self.look_again());
                }
                self.ask = true;
                self.remote.trash(id, seen).await?;
                let lately = self.deleted.map_or(0, |(count, _)| count);
                self.deleted = Some((lately + seen.things, Instant::now()));
            }
            Step::MakeFile { .. } | Step::Work(_) => {}
        }
        Ok(())
    }

    fn note_spot(&mut self, node: Node, spot: Spot) -> Result<(), Error> {
        if let Some(mut placed) = self.books.placed.get(&node).cloned() {
            placed.spot = spot;
            self.books.note(vec![(node, placed)], &[]).map_err(io::Error::other)?;
        }
        Ok(())
    }

    /// We are the ones who remove it, so if it is on the hub again before the books are up to date, nobody deleted it
    /// here. With another revision it looks like something that changed there, and comes back.
    fn note_removal(&mut self, node: Node) -> Result<(), Error> {
        if let Some(mut placed) = self.books.placed.get(&node).cloned() {
            placed.revision = 0;
            self.books.note(vec![(node, placed)], &[]).map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn forget(&mut self, node: Node) -> Result<(), Error> {
        Ok(self.books.note(vec![], &[node]).map_err(io::Error::other)?)
    }

    /// Something did not work. It is tried again later, and everything else goes on.
    fn trouble(&mut self, who: Who, name: String, error: Error) -> Result<(), Halt> {
        let why = match error {
            Error::Refused(problem) => {
                // The next round knows more, and does something else if it should.
                self.ask = true;
                let moved = match who {
                    Who::Known(node) => self.is_moved(node).then_some(node),
                    Who::New(_) => None,
                };
                if let Some(node) = moved
                    && (problem.code == ProblemCode::NotAllowed
                        || self.troubles.get(&who).is_some_and(|t| t.tries >= 2))
                {
                    self.troubles.remove(&who);
                    self.refused.insert(node);
                    self.put_back.push(Problem { name, why: Why::PutBack(problem.title) });
                    return Ok(());
                }
                Why::Refused(problem.title)
            }
            Error::Disk(error) => Why::Disk(error.to_string()),
            // Then nothing works.
            error => {
                self.ask = true;
                return Err(error.into());
            }
        };
        tracing::debug!(?who, name, ?why, "this did not work");
        let trouble = self.troubles.entry(who).or_insert_with(|| Trouble {
            problem: Problem { name: String::new(), why: why.clone() },
            tries: 0,
            again: Instant::now(),
        });
        trouble.problem = Problem { name, why };
        trouble.again = Instant::now() + Duration::from_millis(500 << trouble.tries.min(9));
        trouble.tries += 1;
        Ok(())
    }

    /// Whether somebody moved or renamed it here and the hub does not know yet.
    fn is_moved(&self, node: Node) -> bool {
        let Some((path, _)) = self.find(|entry| entry.tag.is_some_and(|tag| tag.node == node)) else { return false };
        let Some(placed) = self.books.placed.get(&node) else { return false };
        self.spot(&path) != Some(placed.spot.clone())
    }

    fn find(&self, is_it: impl Fn(&Entry) -> bool) -> Option<(String, &Entry)> {
        self.local.0.iter().find_map(|(folder, entries)| {
            entries.iter().find(|entry| is_it(entry)).map(|entry| (join(folder, &entry.name), entry))
        })
    }

    fn spot(&self, path: &str) -> Option<Spot> {
        let folder = parent(path);
        let parent = match folder {
            "" => Node::Root,
            folder => {
                let entries = self.local.0.get(parent(folder))?;
                entries.iter().find(|entry| entry.name == name(folder))?.tag?.node
            }
        };
        Some(Spot { parent, name: name(path).into() })
    }

    // Files on their way

    /// `false` if there is nothing to do any more.
    fn begin(&mut self, work: Work) -> bool {
        let at = work.at().to_owned();
        let (Work::Add { key, .. } | Work::Push { key, .. } | Work::Check { key, .. }) = work;
        let spot = self.spot(&at);
        let mut running = Running { spot, arrives: None };
        let mut against = None;
        let mut new = NewUpload {
            space: hub_client::protocol::Audience::Private,
            parent: None,
            name: name(&at).into(),
            mime: String::new(),
            size: 0,
            content: Vec::new().into(),
            modified_at: None,
            replaces: None,
            history: None,
            unsorted: false,
            same_name: SameName::Both,
        };
        // What the file is known to be already.
        let mut before = None;
        match &work {
            Work::Add { to, name, .. } => {
                (new.space, new.parent) = (to.space, to.parent);
                running.arrives = Some((*to, name.clone()));
            }
            Work::Push { id, .. } | Work::Check { id, .. } => {
                let Some(item) = self.books.items.get(id) else { return false };
                against = Print::of(item);
                new.space = item.space;
                if let (Work::Push { .. }, Some(content)) = (&work, against) {
                    new.replaces = Some(Replaces { file: *id, content: content.bytes() });
                    before = Some(content);
                }
            }
        }
        let only_look = matches!(work, Work::Check { .. });
        let their_size = match &work {
            Work::Check { id, .. } => self.books.items.get(id).map(|item: &TreeItem| item.size),
            _ => None,
        };
        let (remote, disk) = (self.remote.clone(), self.disk.clone());
        self.running.insert(work.who(), running);
        let job = async move {
            let result = async {
                // Opening may wait for the hub, if part of the file is still there.
                let opened = tokio::task::spawn_blocking(move || disk.open(&at));
                let (file, version) = opened.await.map_err(io::Error::other)??;
                if version.key != key {
                    // The one that was meant is somewhere else, and seen there in the next round.
                    return Err(moved().into());
                }
                let meta = file.metadata()?;
                if their_size.is_some_and(|size| size != meta.len()) {
                    return Ok(Outcome::Read { content: None, version });
                }
                let mut file = tokio::fs::File::from_std(file);
                let content = Print(*fingerprint(&mut file).await?.as_bytes());
                if only_look || before == Some(content) {
                    return Ok(Outcome::Read { content: Some(content), version });
                }
                new.size = meta.len();
                new.content = content.bytes();
                new.modified_at = meta.modified().ok().and_then(|time| Timestamp::try_from(time).ok());
                let sent = remote.send(file.into_std().await, new).await?;
                Ok(Outcome::Sent { id: sent.id, content, version })
            }
            .await;
            Done { work, against, result }
        };
        self.jobs.push(job.boxed());
        true
    }

    fn finish(&mut self, done: Done) -> Result<(), Halt> {
        let who = done.work.who();
        let running = self.running.remove(&who);
        let called = name(done.work.at()).to_owned();
        // It may have been moved in the meantime.
        self.stale.insert(parent(done.work.at()).into());
        self.look()?;
        let found = match &done.work {
            Work::Add { key, .. } => self.find(|entry| entry.key == *key),
            Work::Push { id, key, .. } | Work::Check { id, key, .. } => self
                .find(|entry| entry.key == *key)
                .or_else(|| self.find(|entry| entry.tag.is_some_and(|tag| tag.node == Node::Item(*id)))),
        };
        let found = found.map(|(path, entry)| (path, entry.key, entry.tag));
        let result = match done.result {
            Ok(outcome) => self.note_work(&done.work, done.against, outcome, found, running.and_then(|r| r.spot)),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => _ = self.troubles.remove(&who),
            Err(error) => self.trouble(who, called, error)?,
        }
        Ok(())
    }

    fn note_work(
        &mut self,
        work: &Work,
        against: Option<Print>,
        outcome: Outcome,
        found: Option<(String, u64, Option<Tag>)>,
        spot: Option<Spot>,
    ) -> Result<(), Error> {
        if let Some((path, ..)) = &found {
            self.stale.insert(parent(path).into());
        }
        match outcome {
            Outcome::Sent { id, content, version } => {
                let node = Node::Item(id);
                if let Some((path, key, _)) = &found {
                    self.disk.put_tag(path, *key, &Tag { node, content: Some(content) }, Some(version))?;
                }
                // What was moved, replaced or deleted since is seen by comparing with where it was then.
                let spot = self.books.placed.get(&node).map(|placed| placed.spot.clone()).or(spot);
                if let Some(spot) = spot {
                    // Somebody else may have changed it again since.
                    let is_ours = |item: &&TreeItem| Print::of(item) == Some(content);
                    let revision = self.books.items.get(&id).filter(is_ours).map_or(0, |item| item.revision);
                    let placed = Placed { spot, key: version.key, revision, content: Some(content), is_newer: false };
                    self.books.note(vec![(node, placed)], &[]).map_err(io::Error::other)?;
                }
            }
            Outcome::Read { content, version } => {
                let (Work::Push { id, .. } | Work::Check { id, .. }, Some((path, key, tag))) = (work, found) else {
                    return Ok(());
                };
                let theirs = self.books.items.get(id).and_then(Print::of);
                let ours = tag.and_then(|tag| tag.content);
                let node = Node::Item(*id);
                if content.is_some() && (content == theirs || content == ours) {
                    // The same after all, or only touched.
                    self.disk.put_tag(&path, key, &Tag { node, content }, Some(version))?;
                } else if theirs == against {
                    // Two people changed it, or two files have the same name. Both stay.
                    self.forget(node)?;
                    if self.disk.version(&path)? != version {
                        return Ok(());
                    }
                    let aside = self.keep_both(&path, key)?;
                    if tag.is_some() {
                        self.disk.take_tag(&aside, key)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Gives a file here another name, which says whose version it is.
    fn keep_both(&self, path: &str, key: u64) -> io::Result<String> {
        let (stem, ending) = split_name(name(path), false);
        let now = ZonedDateTime::now();
        for n in 1..100 {
            let number = if n == 1 { String::new() } else { format!(" {n}") };
            let mark = format!(" ({}, {}{number})", self.who, now.strftime("%-d %b %Y %H.%M"));
            // File systems allow 255.
            let room = 255usize.saturating_sub(mark.len() + ending.len());
            let stem = stem[..stem.floor_char_boundary(room)].trim_end();
            let aside = join(parent(path), &format!("{stem}{mark}{ending}"));
            match self.disk.rename(path, key, &aside) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Ok(()) => return Ok(aside),
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Whether everything here is on the hub, so that nothing is lost if the folder goes away.
    pub fn is_settled(&self) -> bool {
        let plan = self.plan();
        tracing::debug!(?plan, running = self.running.len(), done = self.done.len(), "is it settled?");
        self.running.is_empty()
            && self.done.is_empty()
            && self.troubles.is_empty()
            && plan.steps.is_empty()
            && plan.forgotten.is_empty()
            && !plan.waits
    }

    #[cfg(feature = "pretend")]
    pub fn inside(&self) -> (&Books, &Local) {
        (&self.books, &self.local)
    }
}
