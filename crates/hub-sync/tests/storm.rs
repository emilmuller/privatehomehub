//! Several people do anything at any time on several computers, with connections that break off and computers that lose
//! their power. In the end everything has to be the same everywhere, and nothing may be gone that nobody deleted.
//!
//! `STORM=1234 cargo test -p hub-sync --features pretend` repeats one storm and says what happens. `STORMS=100000` tries
//! more of them. Files are read on other threads, so not every storm goes the same way again. With `TELL=1` each of them
//! takes notes, and the one that goes wrong prints them.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{self, Write},
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
};

use futures::{FutureExt, future::LocalBoxFuture};
use hub_client::protocol::{ChangeFile, Destination, FileKind, NewFolder, Space};
use hub_sync::{
    books::Books,
    disk::{join, name, parent},
    engine::{Engine, Halt, Remote},
    place::{Node, Print, fitting, is_clutter},
    pretend::{PowerCut, PretendDisk, PretendHub, Shelves},
};
use jiff::Timestamp;
use redb::backends::InMemoryBackend;
use tracing_subscriber::{filter::LevelFilter, fmt::MakeWriter};
use uuid::Uuid;

/// Enough chance for a test, and the same every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % sides as u64) as usize
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> Option<&'a T> {
        if from.is_empty() { None } else { Some(&from[self.roll(from.len())]) }
    }
}

/// What happened in one storm.
#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<u8>>>);

impl Write for Notes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Notes {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

struct Computer {
    hub: PretendHub,
    disk: Arc<PretendDisk>,
    books: Arc<InMemoryBackend>,
    engine: Option<Engine<PretendHub, PretendDisk>>,
    loses_books: bool,
}

impl Computer {
    fn new(shelves: &Arc<Mutex<Shelves>>, user: u32) -> Self {
        let hub = PretendHub::new(shelves.clone(), user);
        let mut disk = PretendDisk::new(hub.source());
        disk.power = hub.power.clone();
        let mut computer = Self { hub, disk: Arc::new(disk), books: Arc::default(), engine: None, loses_books: false };
        computer.start();
        computer
    }

    fn start(&mut self) {
        self.engine = None;
        self.hub.power.cut_after(-1);
        let books = Books::in_memory(self.books.clone(), 0).unwrap();
        self.engine = Some(Engine::new(self.hub.clone(), self.disk.clone(), books, format!("{}", self.hub.user)));
    }

    fn engine(&mut self) -> &mut Engine<PretendHub, PretendDisk> {
        self.engine.as_mut().unwrap()
    }

    /// Until there is nothing more to do.
    async fn settle(&mut self) {
        for _ in 0..300 {
            let more = self.round().await;
            if !self.engine().next_done().await && !more && self.engine().next_try().is_none() {
                return;
            }
        }
        panic!("it never comes to rest: {:?}\n{}", self.engine().state(), list(self));
    }

    /// `true` if there is more to do.
    async fn round(&mut self) -> bool {
        let engine = self.engine.as_mut().unwrap();
        engine.disk_has_news(None);
        engine.hub_has_news();
        engine.try_again();
        match AssertUnwindSafe(engine.round()).catch_unwind().await {
            Ok(Ok(more)) => more,
            Ok(Err(Halt::Hub(error))) => {
                tracing::debug!(%error, "the hub is away");
                true
            }
            Ok(Err(error)) => panic!("{error}"),
            Err(panic) if panic.is::<PowerCut>() => {
                // Once in a while the books are gone as well.
                if self.loses_books {
                    self.books = Arc::default();
                }
                self.start();
                true
            }
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
}

struct Storm {
    dice: Dice,
    computers: Vec<Computer>,
    /// What somebody made and nobody deleted or replaced, as far as the people know.
    alive: HashMap<Print, String>,
    made: usize,
    tells: bool,
}

const NAMES: [&str; 9] = ["a.txt", "b.txt", "A.txt", "c.jpg", "trip", "b", "a (2).txt", "con", "x.tmp"];

impl Storm {
    fn say(&self, what: std::fmt::Arguments) {
        if self.tells {
            tracing::debug!("{what}");
        }
    }

    fn new_content(&mut self, by: &str) -> Vec<u8> {
        self.made += 1;
        let content = format!("{} {by}", self.made).into_bytes();
        self.alive.insert(Print(*blake3::hash(&content).as_bytes()), String::from_utf8(content.clone()).unwrap());
        content
    }

    /// Somebody sees that this goes away, and wants it.
    fn ends(&mut self, computer: usize, path: &str) {
        let below = format!("{path}/");
        for (at, content, _) in self.computers[computer].disk.everything() {
            if let Some(content) = content.filter(|_| at == path || at.starts_with(&below)) {
                self.alive.remove(&content);
            }
        }
    }

    fn on_disk(&mut self) {
        let c = self.dice.roll(self.computers.len());
        let disk = self.computers[c].disk.clone();
        let all = disk.everything();
        let folders: Vec<String> =
            all.iter().filter(|(_, content, _)| content.is_none()).map(|(path, ..)| path.clone()).collect();
        let files: Vec<String> =
            all.iter().filter(|(_, content, _)| content.is_some()).map(|(path, ..)| path.clone()).collect();
        let Some(folder) = self.dice.pick(&folders).cloned() else { return };
        let new = join(&folder, NAMES[self.dice.roll(NAMES.len())]);
        let there = |path: &str| all.iter().any(|(at, ..)| at.to_lowercase() == path.to_lowercase());
        let any: Vec<String> = files.iter().chain(folders.iter().filter(|f| f.contains('/'))).cloned().collect();
        match self.dice.roll(12) {
            0..=2 if !there(&new) => {
                let clutter = new.split('/').any(is_clutter);
                let content = self.new_content(&new);
                if clutter {
                    self.alive.remove(&Print(*blake3::hash(&content).as_bytes()));
                }
                self.say(format_args!("{c}: new file {new}"));
                disk.write(&new, &content).unwrap();
            }
            3 | 4 if !there(&new) => {
                self.say(format_args!("{c}: new folder {new}"));
                disk.make_dir(&new).unwrap();
            }
            5 | 6 => {
                let Some(file) = self.dice.pick(&files).cloned() else { return };
                self.ends(c, &file);
                let content = self.new_content(&file);
                if file.split('/').any(is_clutter) {
                    self.alive.remove(&Print(*blake3::hash(&content).as_bytes()));
                }
                if self.dice.roll(2) == 0 {
                    self.say(format_args!("{c}: write {file}"));
                    disk.write(&file, &content).unwrap();
                } else {
                    // The way Office saves.
                    self.say(format_args!("{c}: write {file} by replacing it"));
                    let (new, old) = (join(parent(&file), "~new.tmp"), join(parent(&file), "~old.tmp"));
                    let _ = (disk.delete(&new), disk.delete(&old));
                    disk.write(&new, &content).unwrap();
                    disk.put(&file, &old).unwrap();
                    disk.put(&new, &file).unwrap();
                    disk.delete(&old).unwrap();
                }
            }
            7..=9 => {
                let Some(from) = self.dice.pick(&any).cloned() else { return };
                let to = match self.dice.roll(3) {
                    0 => join(parent(&from), name(&new)),
                    1 => join(&folder, name(&from)),
                    _ => new,
                };
                // While the app is in the middle of something.
                if self.dice.roll(3) == 0 && !to.split('/').any(is_clutter) {
                    let mut steps = self.dice.roll(2 * all.len());
                    self.say(format_args!("{c}: {from} will become {to} after {steps} steps"));
                    *disk.meanwhile.lock().unwrap() = Some(Box::new(move |disk| {
                        if steps > 0 {
                            steps -= 1;
                            return true;
                        }
                        if !disk.is_there(&to) {
                            let moved = disk.put(&from, &to);
                            tracing::debug!(from, to, ?moved, "someone moves something");
                        }
                        false
                    }));
                    return;
                }
                // What gets such a name is not synced any more, and that is another story.
                if there(&to) && to.to_lowercase() != from.to_lowercase() || is_clutter(name(&to)) {
                    return;
                }
                if to.split('/').any(is_clutter) {
                    self.ends(c, &from);
                }
                let moved = disk.put(&from, &to);
                self.say(format_args!("{c}: {from} becomes {to}: {moved:?}"));
            }
            10 => {
                let Some(it) = self.dice.pick(&any).cloned() else { return };
                self.say(format_args!("{c}: delete {it}"));
                self.ends(c, &it);
                disk.delete(&it).unwrap();
            }
            _ => {
                let Some(it) = self.dice.pick(&files) else { return };
                let _ = disk.read(it);
            }
        }
    }

    async fn on_hub(&mut self) {
        let c = self.dice.roll(self.computers.len());
        let mut hub = self.computers[c].hub.clone();
        hub.power = Default::default();
        hub.breaks = Default::default();
        let all: Vec<_> = {
            let shelves = hub.shelves();
            let sees = shelves.items.values().filter(|k| k.item.space == Space::Household || k.owner == hub.user);
            let mut all: Vec<_> = sees.cloned().collect();
            all.sort_by_key(|kept| kept.item.id);
            all
        };
        let is_folder = |k: &&hub_sync::pretend::Kept| k.item.kind == FileKind::Folder && !k.trashed;
        let folders: Vec<_> = all.iter().filter(is_folder).map(|k| (k.item.space, Some(k.item.id))).collect();
        let to = match self.dice.roll(4) {
            0 => (Space::Household, None),
            1 => (Space::Private, None),
            _ => self.dice.pick(&folders).copied().unwrap_or((Space::Household, None)),
        };
        let to = Destination { space: to.0, parent: to.1 };
        let new = NAMES[self.dice.roll(NAMES.len())];
        let there: Vec<_> = all.iter().filter(|kept| !kept.trashed).collect();
        let what = self.dice.roll(7);
        match what {
            0 => {
                let content = self.new_content(new);
                let day =
                    Timestamp::UNIX_EPOCH + std::time::Duration::from_secs(86_400 * 40 * self.dice.roll(3) as u64);
                hub.upload(to, new, &content, day).unwrap();
                self.say(format_args!("hub: new file {new} in {to:?}"));
            }
            1 => {
                hub.add_folder(NewFolder {
                    space: to.space,
                    parent: to.parent,
                    name: new.into(),
                    keep_out_of_photos: false,
                })
                .await
                .unwrap();
                self.say(format_args!("hub: new folder {new} in {to:?}"));
            }
            2..=4 => {
                let Some(kept) = self.dice.pick(&there) else { return };
                let mut change = ChangeFile::default();
                if self.dice.roll(2) == 0 {
                    change.name = Some(new.into());
                } else {
                    change.move_to = Some(to);
                }
                let done = hub.change_now(kept.item.id, change.clone());
                self.say(format_args!("hub: {} {} {change:?} {done:?}", kept.item.name, kept.item.id));
            }
            5 => {
                let Some(kept) = self.dice.pick(&there) else { return };
                let below = hub.shelves().below(kept.item.id);
                for id in below {
                    if let Some(content) = hub.shelves().items[&id].item.content.clone() {
                        self.alive.remove(&Print(content.as_ref().try_into().unwrap()));
                    }
                }
                self.say(format_args!("hub: trash {} {}", kept.item.name, kept.item.id));
                hub.set_trashed(kept.item.id, true).unwrap();
            }
            _ => {
                let trashed: Vec<_> = all.iter().filter(|kept| kept.trashed).collect();
                let Some(kept) = self.dice.pick(&trashed) else { return };
                self.say(format_args!("hub: bring back {} {}", kept.item.name, kept.item.id));
                hub.set_trashed(kept.item.id, false).unwrap();
            }
        }
    }

    async fn calm(&mut self) {
        for computer in &self.computers {
            computer.hub.breaks.store(0, std::sync::atomic::Ordering::SeqCst);
            computer.hub.power.cut_after(-1);
        }
        let mut quiet = 0;
        for turn in 0.. {
            let mut more = false;
            for computer in &mut self.computers {
                more |= computer.disk.meanwhile.lock().unwrap().is_some();
                more |= computer.round().await;
                while computer.engine.as_mut().unwrap().next_done().await {
                    more = true;
                }
                let engine = computer.engine.as_mut().unwrap();
                if engine.state().deletes.is_some() {
                    engine.delete_them();
                }
                more |= engine.next_try().is_some();
            }
            // What the last one sent, the first one has not seen yet.
            quiet = if more { 0 } else { quiet + 1 };
            if quiet == 2 {
                return;
            }
            if turn > 300 {
                for (c, computer) in self.computers.iter().enumerate() {
                    eprintln!("{c}: {:?}\n{}", computer.engine.as_ref().unwrap().state(), list(computer));
                }
                panic!("it never comes to rest");
            }
        }
    }

    fn check(&self) {
        let shelves = self.computers[0].hub.shelves();
        let hidden = |id: Uuid| {
            let mut at = Some(id);
            while let Some(id) = at {
                let kept = &shelves.items[&id];
                if is_clutter(&kept.item.name) {
                    return true;
                }
                at = kept.item.parent;
            }
            false
        };
        // Nobody sees clutter in a folder, so it goes into the trash with it.
        let current: HashSet<Print> = shelves
            .items
            .iter()
            .filter(|(id, kept)| !kept.trashed || hidden(**id))
            .map(|(_, kept)| kept)
            .filter_map(|kept| Some(Print(kept.item.content.as_ref()?.as_ref().try_into().unwrap())))
            .collect();
        for (content, words) in &self.alive {
            let on_hub = || {
                shelves
                    .items
                    .values()
                    .filter(|k| k.item.content.as_ref().is_some_and(|c| c.as_ref() == content.0))
                    .collect::<Vec<_>>()
            };
            assert!(current.contains(content), "nobody deleted “{words}”, but it is gone: {:#?}", on_hub());
        }
        for (c, computer) in self.computers.iter().enumerate() {
            let engine = computer.engine.as_ref().unwrap();
            assert!(engine.is_settled(), "{c}: {:?}\n{}", engine.state(), list(computer));
            let on_disk = computer.disk.everything();
            let mut found = HashSet::new();
            for (path, content, tag) in &on_disk {
                if path.split('/').any(is_clutter) {
                    continue;
                }
                let Some(tag) = tag else { panic!("{c}: the hub does not know {path}") };
                let Node::Item(id) = tag.node else { continue };
                let kept = &shelves.items[&id];
                let below = format!("{path}/");
                let holds_clutter = || {
                    on_disk
                        .iter()
                        .any(|(at, ..)| at.strip_prefix(&below).is_some_and(|at| at.split('/').any(is_clutter)))
                };
                let sees = kept.item.space == Space::Household || kept.owner == computer.hub.user;
                if (kept.trashed || hidden(id) || !sees) && content.is_none() && holds_clutter() {
                    continue;
                }
                assert!(!kept.trashed && sees, "{c}: {path} is not on the hub");
                assert!(found.insert(id), "{c}: {path} is there twice");
                let wanted = fitting(&kept.item.name);
                let is_wanted = |at: &str| at.to_lowercase() == join(parent(path), &wanted).to_lowercase();
                let is_needed = || on_disk.iter().any(|(at, ..)| at != path && is_wanted(at));
                assert!(name(path) == wanted || is_needed(), "{c}: {path} should be “{wanted}”");
                let theirs = kept.item.content.as_ref().map(|content| Print(content.as_ref().try_into().unwrap()));
                assert_eq!(*content, theirs, "{c}: {path} has another content");
                let folder = on_disk.iter().find(|(at, ..)| at == parent(path)).unwrap().2.unwrap().node;
                match kept.item.parent.filter(|parent| !shelves.items[parent].trashed) {
                    Some(parent) => assert_eq!(folder, Node::Item(parent), "{c}: {path} is in the wrong folder"),
                    None => assert!(folder.is_ours(), "{c}: {path} should be at the top"),
                }
            }
            for (id, kept) in &shelves.items {
                let sees = kept.item.space == Space::Household || kept.owner == computer.hub.user;
                if sees && !kept.trashed && !hidden(*id) {
                    assert!(found.contains(id), "{c}: {} is missing {id}\n{}", kept.item.name, list(computer));
                }
            }
        }
    }
}

/// Everything on a disk, for people who want to know what went wrong.
fn list(computer: &Computer) -> String {
    let line = |(path, content, tag): (String, Option<Print>, Option<hub_sync::place::Tag>)| {
        format!("   {path}: {content:?} {}\n", tag.map(|tag| tag.node.to_string()).unwrap_or_default())
    };
    computer.disk.everything().into_iter().map(line).collect()
}

async fn storm(seed: u64, tells: bool) {
    let shelves = Arc::<Mutex<Shelves>>::default();
    // Two computers of one person and one of somebody else.
    let computers = [1, 1, 2].map(|user| Computer::new(&shelves, user)).into();
    let mut storm = Storm { dice: Dice(seed), computers, alive: HashMap::new(), made: 0, tells };
    storm.calm().await;
    for _ in 0..3 {
        for computer in &storm.computers {
            let breaks = [0, 0, 5, 11][storm.dice.roll(4)];
            computer.hub.breaks.store(breaks, std::sync::atomic::Ordering::SeqCst);
        }
        for _ in 0..storm.dice.roll(40) {
            match storm.dice.roll(8) {
                0..=3 => storm.on_disk(),
                4 => storm.on_hub().await,
                _ => {
                    let c = storm.dice.roll(storm.computers.len());
                    if storm.dice.roll(6) == 0 {
                        let steps = storm.dice.roll(12) as i64;
                        storm.computers[c].hub.power.cut_after(steps);
                        storm.computers[c].loses_books = storm.dice.roll(4) == 0;
                    }
                    storm.say(format_args!("{c}: round"));
                    storm.computers[c].round().await;
                    tokio::task::yield_now().await;
                }
            }
        }
        storm.calm().await;
        storm.check();
    }
}

/// Somebody, or a script, moves files back and forth as fast as it goes, and deletes one now and then.
async fn rush(seed: u64) {
    let mut dice = Dice(seed);
    let mut computer = Computer::new(&Arc::default(), 1);
    computer.settle().await;
    let mut files = 0;
    for folder in ["Left", "Right"] {
        computer.disk.make_dir(&format!("Only me/{folder}")).unwrap();
        for n in 0..=dice.roll(8) {
            let name = format!("{folder} {n}.txt");
            computer.disk.write(&format!("Only me/{folder}/{name}"), name.as_bytes()).unwrap();
            files += 1;
        }
    }
    computer.settle().await;
    if dice.roll(2) == 0 {
        // As on a computer that never opened them.
        computer.disk.free_all();
    }

    let where_all_are = |disk: &PretendDisk| -> BTreeMap<Print, String> {
        disk.everything().into_iter().filter_map(|(path, content, _)| Some((content?, path))).collect()
    };
    let expected = Arc::new(Mutex::new(where_all_are(&computer.disk)));
    let touched = Arc::<Mutex<HashSet<String>>>::default();
    // How often something happens between two things that the app does.
    let (often, mut moves) = ([1, 2, 4, 10][dice.roll(4)], 20 + dice.roll(200));
    let renames = dice.roll(2) == 0;
    let mut last = None;
    let work = {
        let (expected, touched) = (expected.clone(), touched.clone());
        move |disk: &PretendDisk| {
            if dice.roll(often) != 0 {
                return true;
            }
            moves -= 1;
            let all: Vec<_> = where_all_are(disk).into_iter().collect();
            // Grabs back the last one more often than others.
            let again = last.filter(|_| dice.roll(3) == 0).and_then(|last| all.iter().find(|(it, _)| *it == last));
            let Some((it, from)) = again.or_else(|| dice.pick(&all)) else { return false };
            last = Some(*it);
            let folder = if from.contains("/Left/") == (dice.roll(8) != 0) { "Right" } else { "Left" };
            let name = if renames && dice.roll(3) == 0 { NAMES[[0, 1, 6][dice.roll(3)]] } else { name(from) };
            let to = format!("Only me/{folder}/{name}");
            if dice.roll(100) == 0 {
                tracing::debug!(from, "someone deletes it");
                disk.delete(from).unwrap();
                expected.lock().unwrap().remove(it);
            } else if !disk.is_there(&to) {
                tracing::debug!(from, to, "someone moves it");
                disk.put(from, &to).unwrap();
                expected.lock().unwrap().insert(*it, to.clone());
            }
            touched.lock().unwrap().extend([parent(from).to_owned(), parent(&to).to_owned()]);
            moves > 0
        }
    };
    *computer.disk.meanwhile.lock().unwrap() = Some(Box::new(work));
    while computer.disk.meanwhile.lock().unwrap().is_some() {
        for folder in std::mem::take(&mut *touched.lock().unwrap()) {
            computer.engine().disk_has_news(Some(&folder));
        }
        computer.engine().try_again();
        computer.engine().round().await.unwrap();
        while computer.engine().next_done().await {}
        computer.disk.others();
    }
    computer.settle().await;

    // Numbers come and go, because for a moment the hub may have two with the same name in one folder.
    let plain = |path: &str| {
        let (stem, ending) = path.rsplit_once('.').unwrap();
        let end = |c: char| c.is_ascii_digit() || " ()".contains(c);
        format!("{}.{ending}", if renames { stem.trim_end_matches(end) } else { stem })
    };
    let plain = |all: &BTreeMap<Print, String>| -> BTreeMap<Print, String> {
        all.iter().map(|(it, path)| (*it, plain(path))).collect()
    };
    let expected = expected.lock().unwrap().clone();
    let on_disk = where_all_are(&computer.disk);
    assert_eq!(plain(&on_disk), plain(&expected), "where they are and where somebody put them");
    let shelves = computer.hub.shelves.clone();
    Storm { dice: Dice(seed), computers: vec![computer], alive: expected.into_iter().collect(), made: 0, tells: false }
        .check();
    assert_eq!(shelves.lock().unwrap().items.len(), files + 2, "something is taken for something new");
}

#[test]
fn nothing_is_lost_in_a_storm() {
    many(2000, |seed, tells| storm(seed, tells).boxed_local());
}

#[test]
fn nothing_is_lost_in_a_rush() {
    many(2000, |seed, _| rush(seed).boxed_local());
}

fn many(count: u64, storm: impl Fn(u64, bool) -> LocalBoxFuture<'static, ()> + Sync) {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !info.payload().is::<PowerCut>() {
            hook(info);
        }
    }));
    let one: Option<u64> = std::env::var("STORM").ok().map(|seed| seed.parse().unwrap());
    let tells = one.is_some() || std::env::var_os("TELL").is_some();
    let count: u64 = std::env::var("STORMS").map_or(count, |count| count.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(0, |from| from.parse().unwrap());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() as u64);
    let run = |seeds: Vec<u64>| {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for seed in seeds {
            let notes = Notes::default();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(if tells { LevelFilter::DEBUG } else { LevelFilter::OFF })
                .without_time()
                .with_ansi(false)
                .with_writer(notes.clone())
                .finish();
            let result = tracing::subscriber::with_default(subscriber, || {
                runtime.block_on(AssertUnwindSafe(async { storm(seed, tells).await }).catch_unwind())
            });
            if one.is_some() || result.is_err() {
                eprintln!("{}", String::from_utf8_lossy(&notes.0.lock().unwrap()));
            }
            assert!(result.is_ok(), "to see it again: STORM={seed}");
        }
    };
    match one {
        Some(seed) => run(vec![seed]),
        None => std::thread::scope(|scope| {
            for thread in 0..threads {
                scope.spawn(move || run((from..from + count).filter(|seed| seed % threads == thread).collect()));
            }
        }),
    }
}
