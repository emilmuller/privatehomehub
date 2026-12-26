//! A disk and a hub in memory, to try the rules with: people who do things at the same time, connections that break off,
//! and computers that lose their power at the worst moment.

use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Seek, Write},
    panic::panic_any,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use hub_client::{
    Error, Session,
    protocol::{
        Audience, ChangeFile, Destination, File, FileKind, NewFolder, NewUpload, Problem, ProblemCode, Seen, Tree,
        TreeItem, TreeSpace,
    },
};
use jiff::Timestamp;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::{
    disk::{Disk, Entry, Facts, Rel, Version, changed, clear, join, moved},
    drive::{self, Left, News, Place},
    engine::Remote,
    place::{Node, Print, Tag, is_litter},
};

fn lock<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a computer panics with that loses its power.
pub struct PowerCut;

/// Counts down to the moment when the power goes. Negative means never.
#[derive(Clone)]
pub struct Power(Arc<AtomicI64>);

impl Default for Power {
    fn default() -> Self {
        Self(Arc::new(AtomicI64::new(-1)))
    }
}

impl Power {
    pub fn cut_after(&self, steps: i64) {
        self.0.store(steps, Ordering::SeqCst);
    }

    fn step(&self) {
        if self.0.load(Ordering::SeqCst) >= 0 && self.0.fetch_sub(1, Ordering::SeqCst) == 0 {
            panic_any(PowerCut);
        }
    }
}

// The disk

#[derive(Debug, Clone)]
struct Thing {
    folder: u64,
    name: String,
    /// `None` for folders.
    content: Option<Vec<u8>>,
    whole: bool,
    tag: Option<Tag>,
    changed: bool,
    version: i64,
}

#[derive(Default)]
struct Things {
    all: HashMap<u64, Thing>,
    last: u64,
    /// How often the folder itself was made, and whether it is gone.
    made: u64,
    is_gone: bool,
}

impl Things {
    fn find(&self, path: &Rel) -> io::Result<u64> {
        if self.is_gone {
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut at = 0;
        for name in path.split('/').filter(|name| !name.is_empty()) {
            at = self.inside(at, name).ok_or(io::ErrorKind::NotFound)?;
        }
        Ok(at)
    }

    /// Small and large letters are the same, like on Windows.
    fn inside(&self, folder: u64, name: &str) -> Option<u64> {
        let is_it = |thing: &Thing| thing.folder == folder && thing.name.to_lowercase() == name.to_lowercase();
        self.all.iter().find(|(_, thing)| is_it(thing)).map(|(key, _)| *key)
    }

    fn room(&self, path: &Rel) -> io::Result<(u64, String)> {
        let folder = self.find(crate::disk::parent(path))?;
        if folder != 0 && self.all[&folder].content.is_some() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok((folder, crate::disk::name(path).into()))
    }

    fn add(&mut self, path: &Rel, content: Option<Vec<u8>>, tag: Option<Tag>, whole: bool) -> io::Result<u64> {
        let (folder, name) = self.room(path)?;
        if self.inside(folder, &name).is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.last += 1;
        self.all.insert(self.last, Thing { folder, name, content, whole, tag, changed: false, version: 0 });
        Ok(self.last)
    }

    fn thing(&mut self, path: &Rel) -> io::Result<&mut Thing> {
        let key = self.find(path)?;
        self.all.get_mut(&key).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// Only if it is this one.
    fn this(&mut self, path: &Rel, key: u64) -> io::Result<&mut Thing> {
        if self.find(path)? != key {
            return Err(moved());
        }
        self.thing(path)
    }

    fn put(&mut self, from: &Rel, to: &Rel) -> io::Result<()> {
        let key = self.find(from)?;
        let (folder, name) = self.room(to)?;
        if key == 0 || self.below(key).contains(&folder) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if let Some(other) = self.inside(folder, &name).filter(|other| *other != key) {
            if self.all[&other].content.is_none() || self.all[&key].content.is_none() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            self.all.remove(&other);
        }
        let thing = self.thing(from)?;
        (thing.folder, thing.name) = (folder, name);
        Ok(())
    }

    fn below(&self, key: u64) -> Vec<u64> {
        let mut all = vec![key];
        let mut next = 0;
        while next < all.len() {
            let folder = all[next];
            all.extend(self.all.iter().filter(|(_, thing)| thing.folder == folder).map(|(key, _)| *key));
            next += 1;
        }
        all
    }

    fn path(&self, key: u64) -> String {
        match self.all.get(&key) {
            Some(thing) => join(&self.path(thing.folder), &thing.name),
            None => String::new(),
        }
    }
}

type Source = Arc<dyn Fn(Uuid, Print) -> Option<Vec<u8>> + Send + Sync>;

/// What somebody does with the disk while the app is at work. Called before everything that the app does with it, for as
/// long as it says `true`.
pub type Meanwhile = Box<dyn FnMut(&PretendDisk) -> bool + Send>;

pub struct PretendDisk {
    things: Mutex<Things>,
    source: Source,
    pub power: Power,
    /// How many milliseconds it takes to remove a file. What else happens meanwhile matters.
    pub removal: AtomicU64,
    pub meanwhile: Mutex<Option<Meanwhile>>,
}

impl PretendDisk {
    /// `source` has the content of files that are not whole.
    pub fn new(source: impl Fn(Uuid, Print) -> Option<Vec<u8>> + Send + Sync + 'static) -> Self {
        Self {
            things: Mutex::default(),
            source: Arc::new(source),
            power: Power::default(),
            removal: AtomicU64::default(),
            meanwhile: Mutex::default(),
        }
    }

    // What people and programs do

    pub fn write(&self, path: &Rel, content: &[u8]) -> io::Result<()> {
        let mut things = lock(&self.things);
        if let Ok(thing) = things.thing(path) {
            if thing.content.is_none() {
                return Err(io::ErrorKind::IsADirectory.into());
            }
            thing.content = Some(content.into());
            (thing.changed, thing.whole) = (true, true);
            thing.version += 1;
            return Ok(());
        }
        things.add(path, Some(content.into()), None, true).map(drop)
    }

    pub fn make_dir(&self, path: &Rel) -> io::Result<()> {
        lock(&self.things).add(path, None, None, true).map(drop)
    }

    pub fn read(&self, path: &Rel) -> io::Result<Vec<u8>> {
        Ok(self.read_version(path)?.0)
    }

    /// Both of the same file, as with a real one that is open, even if another one takes its place at this moment.
    fn read_version(&self, path: &Rel) -> io::Result<(Vec<u8>, Version)> {
        let mut things = lock(&self.things);
        let key = things.find(path)?;
        let thing = things.thing(path)?;
        let version = Version { key, change: thing.version };
        if !thing.whole {
            let content = match thing.tag {
                Some(Tag { node: Node::Item(id), content: Some(content) }) => (self.source)(id, content),
                _ => None,
            };
            thing.content = Some(content.ok_or_else(|| io::Error::other("the hub does not have it"))?);
            thing.whole = true;
        }
        Ok((thing.content.clone().ok_or(io::ErrorKind::IsADirectory)?, version))
    }

    /// The app is about to do something, and anything may have happened before it does.
    fn step(&self) {
        self.power.step();
        self.others();
    }

    /// Time for others to do something.
    pub fn others(&self) {
        let mut meanwhile = lock(&self.meanwhile);
        if meanwhile.as_mut().is_some_and(|work| !work(self)) {
            *meanwhile = None;
        }
    }

    pub fn is_there(&self, path: &Rel) -> bool {
        lock(&self.things).find(path).is_ok()
    }

    /// Moves something, and replaces what is there if it is a file.
    pub fn put(&self, from: &Rel, to: &Rel) -> io::Result<()> {
        lock(&self.things).put(from, to)
    }

    pub fn delete(&self, path: &Rel) -> io::Result<()> {
        let mut things = lock(&self.things);
        let key = things.find(path)?;
        for key in things.below(key) {
            things.all.remove(&key);
        }
        Ok(())
    }

    /// Somebody frees up space. Only what is on the hub comes back.
    pub fn free_all(&self) {
        for thing in lock(&self.things).all.values_mut() {
            thing.whole &= thing.content.is_none() || thing.tag.is_none() || thing.changed;
        }
    }

    /// Somebody deletes the folder itself, with everything in it.
    pub fn delete_all(&self) {
        let mut things = lock(&self.things);
        things.all.clear();
        things.is_gone = true;
    }

    /// Makes the folder itself, if it is gone.
    pub fn make_all(&self) {
        let mut things = lock(&self.things);
        if std::mem::take(&mut things.is_gone) {
            things.made += 1;
        }
    }

    /// Every path, and what is in it for files.
    pub fn everything(&self) -> Vec<(String, Option<Print>, Option<Tag>)> {
        let things = lock(&self.things);
        let print = |thing: &Thing| match (&thing.content, thing.whole) {
            (Some(content), true) => Some(Print(*blake3::hash(content).as_bytes())),
            (Some(_), false) => thing.tag.and_then(|tag| tag.content),
            (None, _) => None,
        };
        let mut all: Vec<_> =
            things.all.iter().map(|(key, thing)| (things.path(*key), print(thing), thing.tag)).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }
}

impl Disk for PretendDisk {
    fn key(&self) -> io::Result<u64> {
        let things = lock(&self.things);
        things.find("").map(|_| things.made)
    }

    fn find(&self, key: u64) -> io::Result<Option<String>> {
        self.others();
        let things = lock(&self.things);
        Ok(things.all.contains_key(&key).then(|| things.path(key)))
    }

    fn list(&self, folder: &Rel) -> io::Result<Vec<Entry>> {
        self.others();
        let things = lock(&self.things);
        let at = things.find(folder)?;
        let entry = |(key, thing): (&u64, &Thing)| Entry {
            name: thing.name.clone(),
            is_dir: thing.content.is_none(),
            key: *key,
            tag: thing.tag,
            changed: thing.changed,
            whole: thing.whole,
            size: 0,
            modified: SystemTime::UNIX_EPOCH,
        };
        let mut all: Vec<_> = things.all.iter().filter(|(_, thing)| thing.folder == at).map(entry).collect();
        all.sort_by_key(|entry| entry.key);
        Ok(all)
    }

    fn make_folder(&self, at: &Rel, tag: &Tag) -> io::Result<()> {
        self.step();
        lock(&self.things).add(at, None, Some(*tag), true).map(drop)
    }

    fn make_files(&self, folder: &Rel, files: &[(String, Tag, Facts)]) -> Vec<io::Result<()>> {
        let make = |(name, tag, _): &(String, Tag, Facts)| {
            self.step();
            lock(&self.things).add(&join(folder, name), Some(vec![]), Some(*tag), false).map(drop)
        };
        files.iter().map(make).collect()
    }

    fn renew(&self, at: &Rel, key: u64, tag: &Tag, _: Facts) -> io::Result<()> {
        self.step();
        let mut things = lock(&self.things);
        let thing = things.this(at, key)?;
        if thing.changed {
            return Err(changed());
        }
        (thing.tag, thing.whole) = (Some(*tag), false);
        thing.version += 1;
        Ok(())
    }

    fn put_tag(&self, at: &Rel, key: u64, tag: &Tag, same_as: Option<Version>) -> io::Result<()> {
        self.step();
        let mut things = lock(&self.things);
        let thing = things.this(at, key)?;
        // What had no tag was never on the hub.
        let was_new = thing.tag.is_none();
        thing.tag = Some(*tag);
        thing.changed = match same_as {
            Some(version) => version != Version { key, change: thing.version },
            None => thing.content.is_some() && (was_new || thing.changed),
        };
        Ok(())
    }

    fn take_tag(&self, at: &Rel, key: u64) -> io::Result<()> {
        self.step();
        lock(&self.things).this(at, key)?.tag = None;
        Ok(())
    }

    fn rename(&self, from: &Rel, key: u64, to: &Rel) -> io::Result<()> {
        self.step();
        let mut things = lock(&self.things);
        things.this(from, key)?;
        if things.find(to).is_ok_and(|other| other != key) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        things.put(from, to)
    }

    fn remove_file(&self, at: &Rel, key: u64) -> io::Result<()> {
        self.step();
        match self.removal.load(Ordering::SeqCst) {
            0 => {}
            pause => std::thread::sleep(Duration::from_millis(pause)),
        }
        let mut things = lock(&self.things);
        let thing = things.this(at, key)?;
        if thing.changed || thing.content.is_none() {
            return Err(changed());
        }
        things.all.remove(&key);
        Ok(())
    }

    fn remove_folder(&self, at: &Rel, key: u64) -> io::Result<()> {
        self.step();
        let mut things = lock(&self.things);
        things.this(at, key)?;
        let all = things.below(key);
        if all.iter().any(|inside| *inside != key && !is_litter(&things.all[inside].name)) {
            return Err(io::ErrorKind::DirectoryNotEmpty.into());
        }
        for key in all {
            things.all.remove(&key);
        }
        Ok(())
    }

    fn open(&self, at: &Rel) -> io::Result<(std::fs::File, Version)> {
        self.others();
        let (content, version) = self.read_version(at)?;
        let mut file = tempfile::tempfile()?;
        file.write_all(&content)?;
        file.rewind()?;
        Ok((file, version))
    }

    fn version(&self, at: &Rel) -> io::Result<Version> {
        self.others();
        let mut things = lock(&self.things);
        let key = things.find(at)?;
        let thing = things.thing(at)?;
        Ok(Version { key, change: thing.version })
    }
}

// The hub

#[derive(Debug, Clone)]
pub struct Kept {
    pub item: TreeItem,
    pub owner: u32,
    pub trashed: bool,
}

#[derive(Default, Clone)]
pub struct Shelves {
    pub items: HashMap<Uuid, Kept>,
    circles: BTreeMap<Uuid, Circle>,
    /// The revision when somebody last came into a circle or went out of one.
    circled: u64,
    gone: Vec<(u64, u32, Uuid)>,
    /// Every content that ever arrived.
    pub contents: HashMap<Print, Vec<u8>>,
    /// Another one after the hub was put back from a backup.
    pub era: u32,
    /// The first revision of this era.
    pub first: u64,
    last: u64,
}

#[derive(Default, Clone)]
struct Circle {
    name: String,
    users: Vec<u32>,
}

/// The hub as one person sees it from one computer.
#[derive(Clone)]
pub struct PretendHub {
    pub shelves: Arc<Mutex<Shelves>>,
    pub user: u32,
    pub power: Power,
    /// Every so many calls the connection breaks off, before or after the hub has done something. Zero means never.
    pub breaks: Arc<AtomicI64>,
    calls: Arc<AtomicI64>,
}

fn refuse(code: ProblemCode) -> Error {
    Error::Refused(Problem { status: 400, code, title: format!("{code:?}") })
}

impl Shelves {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn sees(&self, user: u32, kept: &Kept) -> bool {
        match kept.item.space {
            Audience::Home => true,
            Audience::Private => kept.owner == user,
            Audience::Circle(id) => self.is_in(user, id),
        }
    }

    fn is_in(&self, user: u32, circle: Uuid) -> bool {
        self.circles.get(&circle).is_some_and(|circle| circle.users.contains(&user))
    }

    /// Says what a circle is called and who is in it.
    pub fn circle(&mut self, id: Uuid, name: &str, users: &[u32]) {
        self.circled = self.next();
        self.circles.insert(id, Circle { name: name.into(), users: users.into() });
    }

    fn spaces(&self, user: u32) -> Vec<TreeSpace> {
        let circles = self.circles.iter().filter(|(_, circle)| circle.users.contains(&user));
        let circles = circles.map(|(id, circle)| (Audience::Circle(*id), circle.name.as_str()));
        let own = [(Audience::Home, "Everyone at home"), (Audience::Private, "Private")];
        own.into_iter().chain(circles).map(|(space, name)| TreeSpace { space, name: name.into() }).collect()
    }

    fn get(&self, user: u32, id: Uuid) -> Result<&Kept, Error> {
        let kept = self.items.get(&id).filter(|kept| self.sees(user, kept));
        kept.ok_or_else(|| refuse(ProblemCode::NotFound))
    }

    fn folder(&self, user: u32, to: Destination) -> Result<(), Error> {
        if matches!(to.space, Audience::Circle(id) if !self.is_in(user, id)) {
            return Err(refuse(ProblemCode::NotFound));
        }
        let Some(parent) = to.parent else { return Ok(()) };
        let folder = self.get(user, parent)?;
        let fits = folder.item.kind == FileKind::Folder && !folder.trashed && folder.item.space == to.space;
        if fits { Ok(()) } else { Err(refuse(ProblemCode::NotFound)) }
    }

    pub fn below(&self, id: Uuid) -> Vec<Uuid> {
        let mut all = vec![id];
        let mut next = 0;
        while next < all.len() {
            let folder = all[next];
            all.extend(self.items.values().filter(|kept| kept.item.parent == Some(folder)).map(|kept| kept.item.id));
            next += 1;
        }
        all
    }

    fn add(
        &mut self,
        owner: u32,
        to: Destination,
        kind: FileKind,
        name: &str,
        content: Option<&[u8]>,
        at: Timestamp,
    ) -> Uuid {
        // The same every time, so that a storm can be seen again.
        let id = Uuid::from_u128(0x1000 + self.items.len() as u128);
        let print = content.map(|content| {
            let print = Print(*blake3::hash(content).as_bytes());
            self.contents.insert(print, content.into());
            print
        });
        let item = TreeItem {
            id,
            space: to.space,
            parent: to.parent,
            kind,
            name: name.into(),
            size: content.map_or(0, |content| content.len() as u64),
            content: print.map(Print::bytes),
            taken_at: at,
            edited_at: None,
            revision: self.next(),
        };
        self.items.insert(id, Kept { item, owner, trashed: false });
        id
    }
}

fn kind(name: &str) -> FileKind {
    if name.to_lowercase().ends_with(".jpg") { FileKind::Photo } else { FileKind::File }
}

fn as_file(item: &TreeItem) -> File {
    File {
        home: None,
        id: item.id,
        space: item.space,
        parent: item.parent,
        kind: item.kind,
        name: item.name.clone(),
        mime: String::new(),
        size: item.size,
        width: None,
        height: None,
        seconds: None,
        taken_at: item.taken_at,
        place: None,
        location: String::new(),
        has_preview: false,
        glimpse: None,
        inside: None,
        keep_out_of_photos: false,
        moves: false,
        motion: None,
        within: None,
        about: String::new(),
        unsorted: false,
        uploaded_by: Uuid::nil(),
        added_at: item.taken_at,
        trashed_at: None,
    }
}

impl PretendHub {
    pub fn new(shelves: Arc<Mutex<Shelves>>, user: u32) -> Self {
        Self { shelves, user, power: Power::default(), breaks: Arc::default(), calls: Arc::default() }
    }

    pub fn shelves(&self) -> MutexGuard<'_, Shelves> {
        lock(&self.shelves)
    }

    /// The hub goes back to how it was.
    pub fn restore(&self, backup: Shelves) {
        let mut shelves = self.shelves();
        let (era, first) = (shelves.era + 1, backup.last + 1);
        *shelves = Shelves { era, first, ..backup };
    }

    /// Something that happens on the way there and back.
    fn call<T>(&self, work: impl FnOnce(&mut Shelves) -> Result<T, Error>) -> Result<T, Error> {
        self.power.step();
        let breaks = self.breaks.load(Ordering::SeqCst);
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        let broken = breaks > 0 && call % breaks == breaks - 1;
        if broken && call % 2 == 0 {
            return Err(Error::Unreachable);
        }
        let result = work(&mut self.shelves());
        self.power.step();
        if broken { Err(Error::Unreachable) } else { result }
    }

    pub fn source(&self) -> impl Fn(Uuid, Print) -> Option<Vec<u8>> + Send + Sync + use<> {
        let shelves = self.shelves.clone();
        move |id, print| {
            let shelves = lock(&shelves);
            let has = shelves.items.get(&id)?.item.content == Some(print.bytes());
            has.then(|| shelves.contents.get(&print).cloned()).flatten()
        }
    }

    pub fn upload(&self, to: Destination, name: &str, content: &[u8], at: Timestamp) -> Result<Uuid, Error> {
        let mut shelves = self.shelves();
        shelves.folder(self.user, to)?;
        Ok(shelves.add(self.user, to, kind(name), name, Some(content), at))
    }

    pub fn change_now(&self, id: Uuid, change: ChangeFile) -> Result<(), Error> {
        change_item(&mut self.shelves(), self.user, id, change)
    }

    pub fn set_trashed(&self, id: Uuid, trashed: bool) -> Result<(), Error> {
        let mut shelves = self.shelves();
        shelves.get(self.user, id)?;
        let revision = shelves.next();
        for id in shelves.below(id) {
            if let Some(kept) = shelves.items.get_mut(&id).filter(|kept| kept.trashed != trashed) {
                kept.trashed = trashed;
                kept.item.revision = revision;
            }
        }
        let parent = shelves.items[&id].item.parent;
        if !trashed && parent.is_some_and(|parent| shelves.items.get(&parent).is_none_or(|parent| parent.trashed)) {
            shelves.items.get_mut(&id).expect("it is there").item.parent = None;
        }
        Ok(())
    }
}

fn change_item(shelves: &mut Shelves, user: u32, id: Uuid, change: ChangeFile) -> Result<(), Error> {
    let old = shelves.get(user, id)?.item.clone();
    if let Some(to) = change.move_to {
        shelves.folder(user, to)?;
        let all = shelves.below(id);
        if to.parent.is_some_and(|parent| all.contains(&parent)) {
            return Err(refuse(ProblemCode::BadRequest));
        }
        if to.space == Audience::Private
            && old.space == Audience::Home
            && all.iter().any(|id| shelves.items[id].owner != user)
        {
            return Err(refuse(ProblemCode::NotAllowed));
        }
        if to.space != old.space {
            for id in all {
                let revision = shelves.next();
                let kept = shelves.items.get_mut(&id).expect("it is there");
                kept.item.space = to.space;
                kept.item.revision = revision;
                if to.space == Audience::Private {
                    shelves.gone.push((revision, user, id));
                }
            }
        }
        shelves.items.get_mut(&id).expect("it is there").item.parent = to.parent;
    }
    let revision = shelves.next();
    let kept = shelves.items.get_mut(&id).expect("it is there");
    kept.item.name = change.name.unwrap_or(old.name);
    kept.item.revision = revision;
    Ok(())
}

impl Remote for PretendHub {
    async fn tree(&self, since: Option<String>) -> Result<Tree, Error> {
        self.call(|shelves| {
            let is_known_there = since.is_some();
            let since: Option<u64> = since.and_then(|since| {
                let (era, since) = since.split_once('.')?;
                since.parse().ok().filter(|_| era == shelves.era.to_string())
            });
            let is_new_here = since.is_some_and(|since| since < shelves.circled);
            let is_same_era = since.is_some();
            let since = since.filter(|_| !is_new_here);
            let is_new = |revision: u64| since.is_none_or(|since| revision > since);
            let mine = || shelves.items.values().filter(|kept| is_new(kept.item.revision));
            let items = mine().filter(|kept| !kept.trashed && shelves.sees(self.user, kept));
            let trashed = mine().filter(|kept| kept.trashed && shelves.sees(self.user, kept));
            let moved = shelves.gone.iter().filter(|(revision, by, id)| {
                is_new(*revision) && *by != self.user && !shelves.sees(self.user, &shelves.items[id])
            });
            let gone = trashed.map(|kept| kept.item.id).chain(moved.map(|(_, _, id)| *id));
            Ok(Tree {
                cursor: format!("{}.{}", shelves.era, shelves.last),
                complete: since.is_none(),
                spaces: shelves.spaces(self.user),
                items: items.map(|kept| kept.item.clone()).collect(),
                gone: if is_known_there { gone.collect() } else { vec![] },
                lost_from: (is_known_there && !is_same_era).then_some(shelves.first),
            })
        })
    }

    async fn add_folder(&self, folder: NewFolder) -> Result<File, Error> {
        self.call(|shelves| {
            let to = Destination { space: folder.space, parent: folder.parent };
            shelves.folder(self.user, to)?;
            let id = shelves.add(self.user, to, FileKind::Folder, &folder.name, None, Timestamp::UNIX_EPOCH);
            Ok(as_file(&shelves.items[&id].item))
        })
    }

    async fn change(&self, id: Uuid, change: ChangeFile) -> Result<(), Error> {
        self.call(|shelves| change_item(shelves, self.user, id, change))
    }

    async fn trash(&self, id: Uuid, seen: Seen) -> Result<(), Error> {
        self.call(|shelves| {
            shelves.get(self.user, id)?;
            let all: Vec<Uuid> = shelves.below(id).into_iter().filter(|id| !shelves.items[id].trashed).collect();
            let latest = all.iter().map(|id| shelves.items[id].item.revision).max().unwrap_or_default();
            if (Seen { things: all.len() as u64, latest }) != seen {
                return Err(refuse(ProblemCode::Conflict));
            }
            let revision = shelves.next();
            for id in all {
                let kept = shelves.items.get_mut(&id).expect("it is there");
                kept.trashed = true;
                kept.item.revision = revision;
            }
            Ok(())
        })
    }

    async fn send(&self, mut file: std::fs::File, new: NewUpload) -> Result<File, Error> {
        file.rewind()?;
        let mut content = Vec::new();
        io::Read::read_to_end(&mut file, &mut content)?;
        // Time for others to do something.
        tokio::task::yield_now().await;
        self.call(|shelves| {
            if blake3::hash(&content).as_bytes() != new.content.as_ref() {
                return Err(refuse(ProblemCode::BadRequest));
            }
            let to = Destination { space: new.space, parent: new.parent };
            let at = Timestamp::UNIX_EPOCH + Duration::from_secs(86_400 * 40 * u64::from(content[0] % 3));
            let Some(replaces) = new.replaces else {
                shelves.folder(self.user, to)?;
                let id = shelves.add(self.user, to, kind(&new.name), &new.name, Some(&content), at);
                return Ok(as_file(&shelves.items[&id].item));
            };
            let kept = shelves.get(self.user, replaces.file).map_err(|_| refuse(ProblemCode::Conflict))?;
            if kept.trashed || kept.item.space != new.space || kept.item.content != Some(replaces.content) {
                return Err(refuse(ProblemCode::Conflict));
            }
            let revision = shelves.next();
            let print = Print(*blake3::hash(&content).as_bytes());
            let kept = shelves.items.get_mut(&replaces.file).expect("it is there");
            kept.item.content = Some(print.bytes());
            kept.item.size = content.len() as u64;
            kept.item.revision = revision;
            let file = as_file(&kept.item);
            shelves.contents.insert(print, content);
            Ok(file)
        })
    }
}

// The folder

/// Shows a disk in memory to a [`crate::drive::Drive`].
pub struct Pretend {
    pub disk: Arc<PretendDisk>,
    /// Where to say that somebody did something with the disk.
    pub news: Arc<Mutex<Option<UnboundedSender<News>>>>,
}

pub struct Shown(Arc<PretendDisk>);

impl drive::Show for Pretend {
    type Shown = Shown;

    fn show(&self, _: &Place, _: &Session, news: UnboundedSender<News>) -> io::Result<Shown> {
        *lock(&self.news) = Some(news);
        self.disk.make_all();
        Ok(Shown(self.disk.clone()))
    }

    fn take_away(&self, _: &Place, _: Option<Shown>) -> io::Result<Left> {
        if self.disk.key().is_err() {
            return Ok(Left::Nothing);
        }
        // Whoever listens hears of it on the way, and does not know who it was.
        let is_done = AtomicBool::new(false);
        let is_empty = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !is_done.load(Ordering::SeqCst) {
                    if let Some(news) = &*lock(&self.news) {
                        let _ = news.send(News::Somewhere);
                    }
                    std::thread::park_timeout(Duration::from_secs(1));
                }
            });
            let is_empty = clear(&*self.disk, "");
            is_done.store(true, Ordering::SeqCst);
            is_empty
        })?;
        Ok(if is_empty { Left::Nothing } else { Left::Files })
    }
}

impl drive::Shown for Shown {
    type Disk = PretendDisk;

    fn disk(&self) -> Arc<PretendDisk> {
        self.0.clone()
    }
}
