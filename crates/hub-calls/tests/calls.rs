//! Whole calls between devices on this computer, over real sockets, with made-up sound.

use std::{
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use hub_calls::{CallView, Caller, Chats, Ending, From, Setup, Stage};
use uuid::Uuid;
use zeroize::Zeroizing;

/// A chat that everybody here is in. Says everything to everybody, as the real one does.
#[derive(Default)]
struct Room {
    devices: Mutex<Vec<(Uuid, Uuid, Caller)>>,
    over: Mutex<Vec<(Uuid, Ending)>>,
    epoch: Mutex<u64>,
}

struct Chat {
    room: Arc<Room>,
    account: Uuid,
    device: Uuid,
}

impl Chats for Chat {
    fn signal(&self, chat: Uuid, data: Vec<u8>) {
        let from = From { chat, account: self.account, device: self.device };
        let devices: Vec<Caller> = self.room.devices.lock().unwrap().iter().map(|it| it.2.clone()).collect();
        devices.iter().for_each(|other| other.hear(from, &data));
    }

    fn key(&self, _: Uuid, call: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)> {
        let epoch = *self.room.epoch.lock().unwrap();
        let mut key = [epoch as u8; 32];
        key[..16].copy_from_slice(call.as_bytes());
        Some((epoch, Zeroizing::new(key)))
    }

    fn over(&self, _: Uuid, _: bool, ending: Ending) {
        self.room.over.lock().unwrap().push((self.account, ending));
    }
}

fn device(room: &Arc<Room>, account: Uuid) -> Caller {
    let device = Uuid::new_v4();
    let setup = Setup {
        account,
        device,
        pretend: true,
        places: Some(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]),
        ..Setup::default()
    };
    let caller = Caller::start(setup, Chat { room: room.clone(), account, device }).unwrap();
    room.devices.lock().unwrap().push((account, device, caller.clone()));
    caller
}

fn sees(caller: &Caller, what: &str, look: impl Fn(&[CallView]) -> bool) -> Vec<CallView> {
    let calls = caller.calls();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        let now = calls.borrow().clone();
        if look(&now) {
            return now;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("never saw {what}: {:?}", calls.borrow());
}

fn is_talking(calls: &[CallView]) -> bool {
    calls.len() == 1 && matches!(calls[0].stage, Stage::Talking { .. })
}

#[test]
fn somebody_calls_and_somebody_answers() {
    let room = Arc::new(Room::default());
    let (anna, bob, chat) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (at_anna, at_bob, bobs_tablet) = (device(&room, anna), device(&room, bob), device(&room, bob));

    at_anna.call(chat, false);
    let ringing = |calls: &[CallView]| calls.len() == 1 && calls[0].stage == Stage::Ringing;
    let call = sees(&at_bob, "that it rings", ringing)[0].clone();
    sees(&bobs_tablet, "that it rings", ringing);
    assert_eq!((call.by, call.chat, call.is_mine), (anna, chat, false));
    let start = Instant::now();
    at_bob.answer(call.id, false);
    sees(&at_anna, "that they talk", is_talking);
    sees(&at_bob, "that they talk", is_talking);
    println!("Connected {:?} after answering", start.elapsed());
    sees(&bobs_tablet, "that it stops ringing", <[_]>::is_empty);

    // It is heard, stays heard with new keys, and both know what comes from the other.
    std::thread::sleep(Duration::from_millis(1500));
    *room.epoch.lock().unwrap() += 1;
    at_anna.look_at_keys();
    std::thread::sleep(Duration::from_millis(300));
    at_bob.look_at_keys();
    std::thread::sleep(Duration::from_millis(1500));
    for caller in [&at_anna, &at_bob] {
        let quality = caller.calls().borrow()[0].quality;
        println!("{quality:?}");
        assert!(quality.made_up < 0.05 && quality.waits > Duration::ZERO, "{quality:?}");
    }
    sees(&at_anna, "that Bob speaks", |calls| calls[0].getting.voice);
    at_bob.speak(false);
    sees(&at_anna, "that Bob is quiet", |calls| !calls[0].getting.voice);

    at_bob.hang_up(call.id);
    sees(&at_anna, "the end", <[_]>::is_empty);
    sees(&at_bob, "the end", <[_]>::is_empty);
    let over = room.over.lock().unwrap().clone();
    assert!(matches!(over[..], [(who, Ending::Done { lasted })] if who == anna && lasted.as_secs() >= 3), "{over:?}");
}

#[test]
fn both_call_at_once() {
    let room = Arc::new(Room::default());
    let chat = Uuid::new_v4();
    let two = [device(&room, Uuid::new_v4()), device(&room, Uuid::new_v4())];
    two.iter().for_each(|caller| caller.call(chat, false));
    let calls = two.each_ref().map(|caller| sees(caller, "that they talk", is_talking)[0].id);
    assert_eq!(calls[0], calls[1]);
    two[1].hang_up(calls[1]);
    sees(&two[0], "the end", <[_]>::is_empty);
    assert_eq!(room.over.lock().unwrap().len(), 1);
}

#[test]
fn says_no() {
    let room = Arc::new(Room::default());
    let two = [device(&room, Uuid::new_v4()), device(&room, Uuid::new_v4())];
    two[0].call(Uuid::new_v4(), true);
    let call = sees(&two[1], "that it rings", |calls| !calls.is_empty())[0].clone();
    assert!(call.video);
    two[1].hang_up(call.id);
    sees(&two[0], "the end", <[_]>::is_empty);
    assert_eq!(room.over.lock().unwrap()[0].1, Ending::Declined);
}
