//! Whole calls between devices on this computer, over real sockets, with made-up sound.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use hub_calls::{CallView, Caller, Chats, Ending, Entered, Entering, From, Giving, Guest, Setup, Stage, ToGuest};
use hub_protocol::{HubKey, chats::Address};
use hub_relay::{Joining, Left, Passing, Way};
use tokio::{
    runtime::Runtime,
    sync::mpsc::{UnboundedSender, unbounded_channel},
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// How long it takes from one home to the other.
const BETWEEN: Duration = Duration::from_millis(20);

/// A chat that everybody here is in. Says everything to everybody, as the real one does.
#[derive(Default)]
struct Room {
    devices: Mutex<Vec<(Uuid, Uuid, Caller)>>,
    over: Mutex<Vec<(Uuid, Ending)>>,
    epoch: Mutex<u64>,
    /// The hub does not know the chat yet.
    is_new: AtomicBool,
    /// The hub, in a group.
    hub: Option<(hub_relay::Calls, Runtime)>,
    /// Those who are in another home, and what their hub does for them.
    away: Mutex<HashMap<Uuid, Option<Arc<Passing>>>>,
    only_two: bool,
    /// What the hub heard about guests: whom it should let in, and what to tell them.
    decided: Mutex<Vec<(Uuid, bool)>>,
    told: Mutex<Vec<ToGuest>>,
}

fn address(account: Uuid) -> Address {
    Address { home: HubKey([1; 32]), account }
}

impl Room {
    /// Two people who have a hub, but only use it when they have to.
    fn two() -> Self {
        Self { only_two: true, ..Self::group() }
    }

    fn group() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_time().build().unwrap();
        // Nobody has to hear who comes and goes.
        let places = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
        let calls = hub_relay::Calls::start(unbounded_channel().0, Some(places)).unwrap();
        Self { hub: Some((calls, runtime)), ..Self::default() }
    }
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
        if self.room.is_new.load(Ordering::Relaxed) {
            return None;
        }
        let epoch = *self.room.epoch.lock().unwrap();
        let mut key = [epoch as u8; 32];
        key[..16].copy_from_slice(call.as_bytes());
        Some((epoch, Zeroizing::new(key)))
    }

    fn over(&self, _: Uuid, _: bool, ending: Ending) {
        self.room.over.lock().unwrap().push((self.account, ending));
    }

    fn is_group(&self, _: Uuid) -> bool {
        self.room.hub.is_some() && !self.room.only_two
    }

    fn is_away(&self) -> bool {
        self.room.only_two && self.room.away.lock().unwrap().contains_key(&self.account)
    }

    fn enter(&self, entering: Entering, answer: Box<dyn FnOnce(Option<Entered>) + Send>) {
        let (calls, runtime) = self.room.hub.as_ref().unwrap();
        let (calls, account, device, room) = (calls.clone(), self.account, self.device, self.room.clone());
        runtime.spawn(async move {
            let Entering { chat, call, video, part, terms, .. } = entering;
            let joining = Joining { chat, call, video, who: address(account), device, part, terms };
            let is_away = room.away.lock().unwrap().contains_key(&account);
            let joined = if is_away {
                // Between the two hubs, everything takes 20 ms in each direction.
                let (there, mut arrives) = unbounded_channel::<(Instant, Vec<u8>)>();
                let (back, mut returns) = unbounded_channel::<(Instant, Vec<u8>)>();
                let way = |way: UnboundedSender<_>| -> Way {
                    Arc::new(move |packet: &[u8]| _ = way.send((Instant::now() + BETWEEN, packet.to_vec())))
                };
                let passing = Arc::new(Passing::open(Some(&[IpAddr::V4(Ipv4Addr::LOCALHOST)]), way(there)));
                let device_terms = joining.terms.clone();
                let (mut joined, afar) = calls.join_from_afar(joining, way(back)).await.unwrap();
                joined.terms = passing.agree(&device_terms, joined.terms).unwrap();
                let passes = Arc::downgrade(&passing);
                tokio::spawn(async move {
                    while let Some((due, packet)) = arrives.recv().await {
                        tokio::time::sleep_until(due.into()).await;
                        afar.arrived(&packet);
                    }
                });
                tokio::spawn(async move {
                    while let Some((due, packet)) = returns.recv().await {
                        tokio::time::sleep_until(due.into()).await;
                        let Some(passes) = passes.upgrade() else { return };
                        passes.arrived(&packet);
                    }
                });
                room.away.lock().unwrap().insert(account, Some(passing));
                joined
            } else {
                calls.join(joining).await.unwrap()
            };
            let is_first = joined.others.is_empty();
            answer(Some(Entered { chat, call: joined.call, is_first, terms: joined.terms }));
        });
    }

    fn decide(&self, _: Uuid, guest: Uuid, is_in: bool) {
        self.room.decided.lock().unwrap().push((guest, is_in));
    }

    fn tell_guest(&self, told: ToGuest, answer: Box<dyn FnOnce(bool) + Send>) {
        let mut all = self.room.told.lock().unwrap();
        // The first one gets lost.
        answer(!all.is_empty());
        all.push(told);
    }

    fn new_key(&self, _: Uuid, epoch: u64) {
        let mut now = self.room.epoch.lock().unwrap();
        assert_eq!(*now, epoch);
        *now += 1;
        drop(now);
        self.room.devices.lock().unwrap().iter().for_each(|it| it.2.look_at_keys());
    }

    fn leave(&self, chat: Uuid, _: bool, _: bool) {
        let (calls, runtime) = self.room.hub.as_ref().unwrap();
        let (calls, account, device, room) = (calls.clone(), self.account, self.device, self.room.clone());
        runtime.spawn(async move {
            let left = calls.leave(chat, address(account), device).await;
            if let Some(Left { was_last: true, lasted }) = left.filter(|_| !room.only_two) {
                let ending = lasted.map_or(Ending::Missed, |lasted| Ending::Done { lasted });
                room.over.lock().unwrap().push((account, ending));
            }
        });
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
    let speaks = |calls: &[CallView]| calls[0].others[0].seat == Some(0) && calls[0].others[0].speaks;
    sees(&at_anna, "that Bob speaks", |calls| calls[0].others[0].giving.voice && speaks(calls));
    at_bob.speak(false);
    sees(&at_anna, "that Bob is quiet", |calls| !calls[0].others[0].giving.voice && !speaks(calls));

    at_bob.hang_up(call.id);
    sees(&at_anna, "the end", <[_]>::is_empty);
    sees(&at_bob, "the end", <[_]>::is_empty);
    let over = room.over.lock().unwrap().clone();
    assert!(matches!(over[..], [(who, Ending::Done { lasted })] if who == anna && lasted.as_secs() >= 3), "{over:?}");
}

#[test]
fn a_call_waits_for_a_chat_that_was_only_just_started() {
    let room = Arc::new(Room::default());
    let two = [device(&room, Uuid::new_v4()), device(&room, Uuid::new_v4())];
    room.is_new.store(true, Ordering::Relaxed);
    two[0].call(Uuid::new_v4(), false);
    two[0].look_at_keys();
    std::thread::sleep(Duration::from_millis(100));
    assert!(two.iter().all(|caller| caller.calls().borrow().is_empty()));
    room.is_new.store(false, Ordering::Relaxed);
    two[0].look_at_keys();
    let call = sees(&two[1], "that it rings", |calls| !calls.is_empty())[0].clone();
    two[1].answer(call.id, false);
    sees(&two[0], "that they talk", is_talking);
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
    // Either of them may be the one who says that it is over.
    two.iter().for_each(|caller| _ = sees(caller, "the end", <[_]>::is_empty));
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

#[test]
fn a_group_talks_through_the_hub() {
    let room = Arc::new(Room::group());
    let chat = Uuid::new_v4();
    let accounts = [(); 4].map(|()| Uuid::new_v4());
    let [anna, bob, carla, dan] = accounts.map(|account| device(&room, account));

    let hears = |count: usize| {
        move |calls: &[CallView]| {
            let seated = |call: &CallView| call.others.iter().filter(|other| other.seat.is_some()).count();
            is_talking(calls) && seated(&calls[0]) == count && calls[0].others.iter().all(|other| other.giving.voice)
        }
    };
    let ringing = |calls: &[CallView]| calls.len() == 1 && calls[0].stage == Stage::Ringing;
    anna.call(chat, true);
    let call = [&bob, &carla, &dan].map(|caller| sees(caller, "that it rings", ringing)[0].clone());
    assert!(call.iter().all(|call| call.group && call.by == accounts[0] && call.others.len() == 1), "{call:?}");
    let start = Instant::now();
    bob.answer(call[0].id, true);
    carla.answer(call[0].id, false);
    for (name, caller) in [("Anna", &anna), ("Bob", &bob), ("Carla", &carla)] {
        let call = sees(caller, "two others", hears(2))[0].clone();
        println!("{name} hears two others {:?} after they answered", start.elapsed());
        assert!(call.others.iter().all(|other| accounts.contains(&other.account)));
    }
    sees(&anna, "Bob's camera", |calls| {
        calls[0].others.iter().any(|other| other.account == accounts[1] && other.giving.camera)
    });

    // New keys while three talk, and one more who comes later.
    *room.epoch.lock().unwrap() += 1;
    [&anna, &bob, &carla, &dan].into_iter().for_each(Caller::look_at_keys);
    dan.call(chat, false);
    for caller in [&anna, &bob, &carla, &dan] {
        sees(caller, "three others", hears(3));
    }
    std::thread::sleep(Duration::from_secs(3));
    for caller in [&anna, &bob, &carla, &dan] {
        let quality = caller.calls().borrow()[0].quality;
        println!("{quality:?}");
        // Other tests keep the processor busy at the same time.
        assert!(quality.made_up < 0.15 && quality.waits > Duration::ZERO, "{quality:?}");
    }

    anna.hang_up(anna.calls().borrow()[0].id);
    sees(&anna, "the end", <[_]>::is_empty);
    sees(&bob, "that Anna is gone", hears(2));
    for caller in [&bob, &carla] {
        caller.hang_up(caller.calls().borrow()[0].id);
        sees(caller, "the end", <[_]>::is_empty);
    }
    let start = Instant::now();
    while !dan.calls().borrow().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(12), "nobody else is there: {:?}", dan.calls().borrow());
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    let over = room.over.lock().unwrap().clone();
    // Only one of them. Dan goes as soon as he hears that Carla does, so either may be the last in the room.
    assert!(matches!(over[..], [(who, Ending::Done { .. })] if accounts[2..].contains(&who)), "{over:?}");
}

#[test]
fn two_homes_talk_through_both_hubs() {
    let room = Arc::new(Room::group());
    let chat = Uuid::new_v4();
    let accounts = [(); 3].map(|()| Uuid::new_v4());
    room.away.lock().unwrap().extend([(accounts[1], None), (accounts[2], None)]);
    let [anna, kari, nils] = accounts.map(|account| device(&room, account));
    let start = Instant::now();
    anna.call(chat, true);
    for caller in [&kari, &nils] {
        let call = sees(caller, "that it rings", |calls| calls.len() == 1)[0].id;
        caller.answer(call, true);
    }
    let hears = |calls: &[CallView]| {
        is_talking(calls) && calls[0].others.iter().filter(|other| other.seat.is_some() && other.speaks).count() == 2
    };
    for (name, caller) in [("Anna", &anna), ("Kari", &kari), ("Nils", &nils)] {
        sees(caller, "that both others speak", hears);
        println!("{name} hears both others after {:?}", start.elapsed());
    }
    std::thread::sleep(Duration::from_secs(4));
    for caller in [&anna, &kari, &nils] {
        let quality = caller.calls().borrow()[0].quality;
        println!("{quality:?}");
        assert!(quality.made_up < 0.15, "{quality:?}");
    }
    let far = kari.calls().borrow()[0].quality.round_trip;
    assert!(far >= BETWEEN * 2 && far < BETWEEN * 4, "{far:?}");
    let ports = room.away.lock().unwrap().values().filter(|passing| passing.is_some()).count();
    assert_eq!(ports, 2);
}

#[test]
fn guests_get_a_new_key_once_somebody_admits_them() {
    let room = Arc::new(Room::group());
    let chat = Uuid::new_v4();
    let [anna, bob, carla] = [(); 3].map(|()| device(&room, Uuid::new_v4()));
    for caller in [&anna, &bob] {
        caller.meet(chat, false);
        sees(caller, "that they are in the meeting", is_talking);
    }
    sees(&anna, "Bob", |calls| calls[0].others.len() == 1);
    assert!(carla.calls().borrow().is_empty(), "it rings nowhere");

    let everybody =
        |guests: Vec<Guest>| [&anna, &bob, &carla].into_iter().for_each(|it| it.guests(chat, guests.clone()));
    let mut maria = Guest {
        id: Uuid::new_v4(),
        name: "Maria".into(),
        part: Some([7; 16]),
        giving: Giving::default(),
        opens: Vec::new(),
        is_admitted: true,
    };
    let waits = |what: &str, is_so: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !is_so() {
            assert!(start.elapsed() < Duration::from_secs(8), "never happened: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // The hub alone cannot let anybody in.
    everybody(vec![maria.clone()]);
    std::thread::sleep(Duration::from_millis(700));
    assert!(room.told.lock().unwrap().is_empty() && *room.epoch.lock().unwrap() == 0);

    maria.is_admitted = false;
    everybody(vec![maria.clone()]);
    bob.admit(maria.id);
    waits("the hub hears of it", &|| room.decided.lock().unwrap().contains(&(maria.id, true)));
    maria.is_admitted = true;
    everybody(vec![maria.clone()]);
    for caller in [&anna, &bob] {
        sees(caller, "Maria", |calls| calls[0].others.iter().any(|other| other.guest.as_deref() == Some("Maria")));
    }
    waits("she gets it again", &|| room.told.lock().unwrap().len() >= 2);
    let told = room.told.lock().unwrap().pop().unwrap();
    assert_eq!((told.guest, told.epoch, told.people.len(), told.key[31]), (maria.id, 1, 3, 1));

    anna.remove(maria.id);
    waits("the hub hears of it", &|| room.decided.lock().unwrap().contains(&(maria.id, false)));
    waits("nobody uses a key she knows", &|| *room.epoch.lock().unwrap() == 2);
    sees(&bob, "that she is gone", |calls| calls[0].others.len() == 1);
}

fn hears_one(calls: &[CallView]) -> bool {
    is_talking(calls) && calls[0].others.len() == 1 && calls[0].others[0].speaks && !calls[0].interrupted
}

#[test]
fn somebody_who_is_not_at_home_picks_up() {
    let room = Arc::new(Room::two());
    let (anna, bob, chat) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    room.away.lock().unwrap().insert(bob, None);
    let (at_anna, at_bob, bobs_tablet) = (device(&room, anna), device(&room, bob), device(&room, bob));
    at_anna.call(chat, true);
    let ringing = |calls: &[CallView]| calls.len() == 1 && calls[0].stage == Stage::Ringing;
    let call = sees(&at_bob, "that it rings", ringing)[0].id;
    sees(&bobs_tablet, "that it rings", ringing);
    let start = Instant::now();
    at_bob.answer(call, true);
    for caller in [&at_anna, &at_bob] {
        assert!(!sees(caller, "the other one", hears_one)[0].group);
    }
    println!("They hear each other {:?} after answering", start.elapsed());
    sees(&bobs_tablet, "that it stops ringing", <[_]>::is_empty);
    std::thread::sleep(Duration::from_secs(1));
    at_bob.hang_up(call);
    sees(&at_anna, "the end", <[_]>::is_empty);
    let over = room.over.lock().unwrap().clone();
    assert!(matches!(over[..], [(who, Ending::Done { .. })] if who == anna), "{over:?}");
}

#[test]
fn a_call_goes_on_when_somebody_leaves_the_house() {
    let room = Arc::new(Room::two());
    let (anna, bob, chat) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (at_anna, at_bob) = (device(&room, anna), device(&room, bob));
    at_anna.call(chat, true);
    let call = sees(&at_bob, "that it rings", |calls| calls.len() == 1)[0].id;
    at_bob.answer(call, true);
    let since = |caller: &Caller| match sees(caller, "the other one", hears_one)[0].stage {
        Stage::Talking { since } => since,
        _ => unreachable!(),
    };
    let began = [&at_anna, &at_bob].map(since);

    // Bob's device notices that it is somewhere else.
    room.away.lock().unwrap().insert(bob, None);
    let start = Instant::now();
    at_bob.moved();
    sees(&at_bob, "that it looks for a way", |calls| calls[0].interrupted);
    let still = [&at_anna, &at_bob].map(since);
    println!("They hear each other again after {:?}", start.elapsed());
    assert_eq!(began, still, "it is the same call");

    // Now the way through the hub breaks, and nobody says so.
    std::thread::sleep(Duration::from_secs(1));
    room.away.lock().unwrap().insert(bob, None);
    let start = Instant::now();
    sees(&at_bob, "that the line is gone", |calls| calls[0].interrupted);
    println!("Bob's device knows after {:?}", start.elapsed());
    let still = [&at_anna, &at_bob].map(since);
    println!("They hear each other again after {:?}", start.elapsed());
    assert_eq!(began, still, "it is the same call");
    assert!(room.over.lock().unwrap().is_empty());
    at_anna.hang_up(call);
    sees(&at_bob, "the end", <[_]>::is_empty);
}
