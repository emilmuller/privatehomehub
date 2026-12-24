//! What happens rarely but must be right: somebody deletes a lot at once or the folder itself, and a hub that comes back
//! from a backup.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use hub_client::protocol::{Destination, Space};
use hub_sync::{
    books::Books,
    disk::Disk,
    engine::{Engine, MANY},
    pretend::{PretendDisk, PretendHub, Shelves},
};
use jiff::Timestamp;
use redb::backends::InMemoryBackend;
use tokio::time::advance;

struct Computer {
    hub: PretendHub,
    disk: Arc<PretendDisk>,
    books: Arc<InMemoryBackend>,
    engine: Option<Engine<PretendHub, PretendDisk>>,
}

impl Computer {
    fn new() -> Self {
        let hub = PretendHub::new(Arc::<Mutex<Shelves>>::default(), 1);
        let disk = Arc::new(PretendDisk::new(hub.source()));
        let mut computer = Self { hub, disk, books: Arc::default(), engine: None };
        computer.start();
        computer
    }

    /// The app starts anew, with what is in the books.
    fn start(&mut self) {
        self.engine = None;
        self.disk.make_all();
        let books = Books::in_memory(self.books.clone(), self.disk.key().unwrap()).unwrap();
        self.engine = Some(Engine::new(self.hub.clone(), self.disk.clone(), books, "Bob".into()));
    }

    fn engine(&mut self) -> &mut Engine<PretendHub, PretendDisk> {
        self.engine.as_mut().unwrap()
    }

    /// How many files and folders wait for a word.
    fn deletes(&self) -> Option<(u64, u64)> {
        self.engine.as_ref().unwrap().state().deletes.map(|gone| (gone.files, gone.folders))
    }

    fn is_settled(&self) -> bool {
        self.engine.as_ref().unwrap().is_settled()
    }

    async fn sync(&mut self) {
        let engine = self.engine();
        engine.disk_has_news(None);
        engine.hub_has_news();
        while engine.round().await.unwrap() || engine.next_done().await {}
    }

    fn files(&self) -> usize {
        self.disk.everything().iter().filter(|(_, content, _)| content.is_some()).count()
    }

    fn on_hub(&self) -> usize {
        self.hub.shelves().items.values().filter(|kept| !kept.trashed && kept.item.content.is_some()).count()
    }
}

/// Folders are read one after the other. What moves from one that was not read yet to one that was is in neither.
#[tokio::test(start_paused = true)]
async fn moving_something_while_somebody_looks_does_not_delete_it() {
    for folders in 0..12 {
        for (from, to) in [("A", "B"), ("B", "A")] {
            let mut computer = Computer::new();
            computer.sync().await;
            for folder in ["A", "B"] {
                computer.disk.make_dir(&format!("Only me/{folder}")).unwrap();
                computer.disk.make_dir(&format!("Only me/{folder}/{folder}")).unwrap();
                computer.disk.write(&format!("Only me/{folder}/{folder}/{folder}.txt"), folder.as_bytes()).unwrap();
            }
            computer.sync().await;
            let before: Vec<_> = computer.hub.shelves().items.keys().copied().collect();

            // First a folder with something in it, and then a file.
            let moves = [
                (format!("{from}/{from}"), format!("{to}/new")),
                (format!("{to}/new/{from}.txt"), format!("{from}/new.txt")),
            ];
            for (from, to) in moves {
                let to = format!("Only me/{to}");
                let (mut wait, from, there) = (folders, format!("Only me/{from}"), to.clone());
                *computer.disk.meanwhile.lock().unwrap() = Some(Box::new(move |disk| {
                    if wait == 0 {
                        disk.put(&from, &there).unwrap();
                    }
                    wait -= 1;
                    wait >= 0
                }));
                computer.sync().await;
                tokio::time::sleep(Duration::from_secs(1)).await;
                computer.sync().await;
                assert!(computer.disk.everything().iter().any(|(path, ..)| *path == to), "{folders}: {to} is gone");
            }
            let shelves = computer.hub.shelves();
            assert!(shelves.items.values().all(|kept| !kept.trashed), "{folders}: something was deleted");
            assert_eq!(shelves.items.len(), before.len(), "{folders}: something is taken for something new");
        }
    }
}

#[tokio::test]
async fn what_somebody_moves_and_then_deletes_does_not_come_back() {
    let mut computer = Computer::new();
    computer.disk.make_all();
    computer.sync().await;
    computer.disk.write("Only me/a.txt", b"a").unwrap();
    computer.sync().await;
    // The app has told the hub, but not heard from it yet.
    computer.disk.make_dir("Only me/Trips").unwrap();
    computer.disk.put("Only me/a.txt", "Only me/b.txt").unwrap();
    computer.engine().disk_has_news(None);
    computer.engine().round().await.unwrap();
    assert!(computer.hub.shelves().items.values().any(|kept| kept.item.name == "b.txt"));
    computer.disk.delete("Only me/b.txt").unwrap();
    computer.disk.delete("Only me/Trips").unwrap();
    computer.sync().await;
    assert!(computer.hub.shelves().items.values().all(|kept| kept.trashed));
    assert_eq!((computer.files(), computer.is_settled()), (0, true));
}

#[tokio::test]
async fn a_name_loses_its_number_when_the_other_one_is_gone() {
    let mut computer = Computer::new();
    let to = Destination { space: Space::Household, parent: None };
    for content in ["1", "2", "3"] {
        computer.hub.upload(to, "a.txt", content.as_bytes(), Timestamp::UNIX_EPOCH).unwrap();
    }
    computer.sync().await;
    let names = |computer: &Computer| -> Vec<String> {
        let all = computer.disk.everything().into_iter().filter(|(_, content, _)| content.is_some());
        all.map(|(path, ..)| path.trim_start_matches("For everyone/").to_owned()).collect()
    };
    assert_eq!(names(&computer), ["a (2).txt", "a (3).txt", "a.txt"]);
    computer.disk.delete("For everyone/a.txt").unwrap();
    computer.sync().await;
    assert_eq!(names(&computer).len(), 2);
    assert!(names(&computer).contains(&"a.txt".into()), "{:?}", names(&computer));
    assert!(computer.is_settled());
}

#[tokio::test]
async fn deleting_a_lot_waits_for_a_word() {
    let mut computer = Computer::new();
    computer.sync().await;
    computer.disk.make_dir("Only me/Trips").unwrap();
    let many = MANY as usize + 20;
    for n in 0..many {
        computer.disk.write(&format!("Only me/Trips/{n}.txt"), format!("{n}").as_bytes()).unwrap();
    }
    computer.disk.write("Only me/list.txt", b"milk").unwrap();
    computer.sync().await;
    assert_eq!((computer.on_hub(), computer.is_settled()), (many + 1, true));

    // Something else goes on in the meantime.
    computer.disk.delete("Only me/Trips").unwrap();
    computer.disk.write("Only me/list.txt", b"milk and bread").unwrap();
    computer.sync().await;
    assert_eq!(computer.deletes(), Some((MANY + 20, 1)));
    assert_eq!(computer.on_hub(), many + 1);
    assert!(!computer.is_settled());

    computer.engine().bring_them_back().unwrap();
    computer.sync().await;
    assert_eq!((computer.files(), computer.on_hub(), computer.deletes()), (many + 1, many + 1, None));

    computer.disk.delete("Only me/Trips").unwrap();
    computer.sync().await;
    computer.engine().delete_them();
    computer.sync().await;
    assert_eq!((computer.files(), computer.on_hub(), computer.is_settled()), (1, 1, true));

    // The word was for these, and not for the next ones.
    for n in 0..many {
        computer.disk.write(&format!("Only me/{n}.txt"), format!("{n}").as_bytes()).unwrap();
    }
    computer.sync().await;
    for n in 0..many {
        computer.disk.delete(&format!("Only me/{n}.txt")).unwrap();
    }
    computer.sync().await;
    assert_eq!(computer.deletes(), Some((MANY + 20, 0)));
}

#[tokio::test]
async fn a_hub_from_a_backup_gets_back_what_it_lost() {
    let mut computer = Computer::new();
    let to = Destination { space: Space::Household, parent: None };
    let old = computer.hub.upload(to, "old.txt", b"old", Timestamp::UNIX_EPOCH).unwrap();
    computer.sync().await;
    computer.disk.make_dir("For everyone/New").unwrap();
    computer.disk.write("For everyone/New/new.txt", b"new").unwrap();
    computer.hub.upload(to, "never opened.txt", b"?", Timestamp::UNIX_EPOCH).unwrap();
    computer.sync().await;
    assert_eq!(computer.on_hub(), 3);

    let mut backup = computer.hub.shelves().clone();
    backup.items.retain(|id, _| *id == old);
    computer.hub.restore(backup);
    computer.sync().await;
    // What was never opened is not on this computer, so there is nothing to give back.
    let paths: Vec<_> = computer.disk.everything().into_iter().map(|(path, ..)| path).collect();
    let all = ["For everyone", "For everyone/New", "For everyone/New/new.txt", "For everyone/old.txt"];
    assert_eq!(paths[..4], all);
    assert_eq!((computer.files(), computer.on_hub(), computer.is_settled()), (2, 2, true));
}

/// The backup is a few hours old, and this computer knows what happened since.
#[tokio::test]
async fn an_older_version_from_a_backup_takes_the_place_of_nothing() {
    let mut computer = Computer::new();
    computer.sync().await;
    computer.disk.make_dir("Only me/Letters").unwrap();
    for name in ["edited", "moved", "deleted there", "deleted here", "the same"] {
        computer.disk.write(&format!("Only me/{name}.txt"), format!("{name}: old").as_bytes()).unwrap();
    }
    computer.sync().await;
    let id = |computer: &Computer, name: &str| {
        let shelves = computer.hub.shelves();
        shelves.items.values().find(|kept| kept.item.name == name).map(|kept| kept.item.id)
    };
    // This computer is off while somebody deletes something.
    let deleted = id(&computer, "deleted there.txt").unwrap();
    computer.hub.set_trashed(deleted, true).unwrap();
    let backup = computer.hub.shelves().clone();

    computer.disk.write("Only me/edited.txt", b"edited: new").unwrap();
    computer.disk.make_dir("Only me/Later").unwrap();
    computer.disk.rename("Only me/moved.txt", "Only me/Later/renamed.txt").unwrap();
    computer.disk.delete("Only me/deleted here.txt").unwrap();
    let kept = computer.hub.shelves().items.len();
    computer.sync().await;
    assert_eq!(computer.hub.shelves().items.len(), kept + 1);

    computer.hub.restore(backup);
    computer.sync().await;
    assert!(computer.is_settled());
    let content = |path: &str| computer.disk.read(path).ok();
    assert_eq!(content("Only me/edited.txt").as_deref(), Some(b"edited: new".as_slice()));
    assert_eq!(content("Only me/Later/renamed.txt").as_deref(), Some(b"moved: old".as_slice()));
    assert_eq!(content("Only me/moved.txt"), None);
    // The hub knows that somebody deleted this.
    assert_eq!(content("Only me/deleted there.txt"), None);
    // But not this, and it is better to have it twice than never again.
    assert!(content("Only me/deleted here.txt").is_some());
    let shelves = computer.hub.shelves();
    let on_hub = |name: &str| {
        let kept = shelves.items.values().find(|kept| kept.item.name == name && !kept.trashed)?;
        Some(shelves.contents[&hub_sync::place::Print::of(&kept.item)?].clone())
    };
    assert_eq!(on_hub("edited.txt").as_deref(), Some(b"edited: new".as_slice()));
    assert_eq!(on_hub("renamed.txt").as_deref(), Some(b"moved: old".as_slice()));
    assert!(on_hub("moved.txt").is_none() && on_hub("deleted there.txt").is_none());
}

#[tokio::test(start_paused = true)]
async fn deleting_a_lot_one_after_the_other_waits_for_a_word_too() {
    let mut computer = Computer::new();
    computer.sync().await;
    let many = MANY as usize * 3;
    for n in 0..many {
        computer.disk.write(&format!("Only me/{n}.txt"), format!("{n}").as_bytes()).unwrap();
    }
    computer.sync().await;
    // Explorer takes its time.
    for n in 0..150 {
        computer.disk.delete(&format!("Only me/{n}.txt")).unwrap();
        if n % 10 == 9 {
            advance(Duration::from_secs(5)).await;
            computer.sync().await;
        }
    }
    assert_eq!((computer.on_hub(), computer.deletes()), (many - MANY as usize, Some((50, 0))));
    // Nobody at the computer is not a yes.
    advance(Duration::from_secs(3600)).await;
    computer.sync().await;
    assert_eq!((computer.on_hub(), computer.deletes()), (many - MANY as usize, Some((50, 0))));
    computer.engine().delete_them();
    computer.sync().await;
    assert_eq!((computer.on_hub(), computer.deletes(), computer.is_settled()), (150, None, true));

    // Some now and some later is nothing to ask about.
    for n in 150..290 {
        computer.disk.delete(&format!("Only me/{n}.txt")).unwrap();
        if n % 70 == 9 {
            computer.sync().await;
            advance(Duration::from_secs(300)).await;
        }
    }
    computer.sync().await;
    assert_eq!((computer.on_hub(), computer.deletes()), (10, None));
}

#[tokio::test]
async fn a_folder_that_was_deleted_itself_comes_back_with_everything() {
    let mut computer = Computer::new();
    computer.sync().await;
    computer.disk.make_dir("Only me/Trips").unwrap();
    for n in 0..20 {
        computer.disk.write(&format!("Only me/Trips/{n}.txt"), format!("{n}").as_bytes()).unwrap();
    }
    computer.sync().await;
    assert_eq!(computer.on_hub(), 20);

    // Whether the app sees it, or only finds it like that.
    computer.disk.delete_all();
    computer.engine().disk_has_news(None);
    assert!(computer.engine().round().await.is_err());
    computer.start();
    computer.sync().await;
    assert_eq!((computer.files(), computer.on_hub(), computer.is_settled()), (20, 20, true));

    // Something in it is not all of it.
    computer.disk.delete("Only me/Trips").unwrap();
    computer.start();
    computer.sync().await;
    assert_eq!((computer.files(), computer.on_hub(), computer.is_settled()), (0, 0, true));
}
