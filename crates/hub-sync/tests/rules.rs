//! What happens rarely but must be right: somebody deletes a lot at once, and a hub that comes back from a backup.

use std::sync::{Arc, Mutex};

use hub_client::protocol::{Destination, Space};
use hub_sync::{
    books::Books,
    engine::{Engine, MANY},
    pretend::{PretendDisk, PretendHub, Shelves},
};
use jiff::Timestamp;

struct Computer {
    hub: PretendHub,
    disk: Arc<PretendDisk>,
    engine: Engine<PretendHub, PretendDisk>,
}

impl Computer {
    fn new() -> Self {
        let hub = PretendHub::new(Arc::<Mutex<Shelves>>::default(), 1);
        let disk = Arc::new(PretendDisk::new(hub.source()));
        let engine = Engine::new(hub.clone(), disk.clone(), Books::in_memory(Arc::default()).unwrap(), "Bob".into());
        Self { hub, disk, engine }
    }

    async fn sync(&mut self) {
        self.engine.disk_has_news(None);
        self.engine.hub_has_news();
        while self.engine.round().await.unwrap() || self.engine.next_done().await {}
    }

    fn files(&self) -> usize {
        self.disk.everything().iter().filter(|(_, content, _)| content.is_some()).count()
    }

    fn on_hub(&self) -> usize {
        self.hub.shelves().items.values().filter(|kept| !kept.trashed && kept.item.content.is_some()).count()
    }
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
    assert_eq!((computer.on_hub(), computer.engine.is_settled()), (many + 1, true));

    // With everything in it, the folder is one more. Something else goes on in the meantime.
    computer.disk.delete("Only me/Trips").unwrap();
    computer.disk.write("Only me/list.txt", b"milk and bread").unwrap();
    computer.sync().await;
    assert_eq!(computer.engine.state().deletes, Some(MANY + 21));
    assert_eq!(computer.on_hub(), many + 1);
    assert!(!computer.engine.is_settled());

    computer.engine.bring_them_back().unwrap();
    computer.sync().await;
    assert_eq!((computer.files(), computer.on_hub(), computer.engine.state().deletes), (many + 1, many + 1, None));

    computer.disk.delete("Only me/Trips").unwrap();
    computer.sync().await;
    computer.engine.delete_them();
    computer.sync().await;
    assert_eq!((computer.files(), computer.on_hub(), computer.engine.is_settled()), (1, 1, true));

    // The word was for these, and not for the next ones.
    for n in 0..many {
        computer.disk.write(&format!("Only me/{n}.txt"), format!("{n}").as_bytes()).unwrap();
    }
    computer.sync().await;
    for n in 0..many {
        computer.disk.delete(&format!("Only me/{n}.txt")).unwrap();
    }
    computer.sync().await;
    assert_eq!(computer.engine.state().deletes, Some(MANY + 20));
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

    {
        let mut shelves = computer.hub.shelves();
        shelves.items.retain(|id, _| *id == old);
        shelves.era += 1;
    }
    computer.sync().await;
    // What was never opened is not on this computer, so there is nothing to give back.
    let paths: Vec<_> = computer.disk.everything().into_iter().map(|(path, ..)| path).collect();
    let all = ["For everyone", "For everyone/New", "For everyone/New/new.txt", "For everyone/old.txt"];
    assert_eq!(paths[..4], all);
    assert_eq!((computer.files(), computer.on_hub(), computer.engine.is_settled()), (2, 2, true));
}
