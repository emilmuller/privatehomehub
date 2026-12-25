//! A video call between two devices that are both this computer, with made-up sound and pictures, in numbers.
//!
//! It opens no camera, no microphone and no speakers, and does not look at the screen.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use hub_calls::{Caller, Chats, Ending, From, Place, Setup, Stage};
use hub_video::pretend;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Default, Clone)]
struct Room(Arc<Mutex<Vec<Caller>>>);

struct Chat(Room, Uuid);

impl Chats for Chat {
    fn signal(&self, chat: Uuid, data: Vec<u8>) {
        let from = From { chat, account: self.1, device: self.1 };
        self.0.0.lock().unwrap().iter().for_each(|other| other.hear(from, &data));
    }

    fn key(&self, _: Uuid, _: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)> {
        Some((1, Zeroizing::new([7; 32])))
    }

    fn over(&self, _: Uuid, _: bool, ending: Ending) {
        println!("Over: {ending:?}");
    }
}

type Times = Arc<Mutex<Vec<(u32, Instant, (u32, u32))>>>;

/// Writes down when each picture was there.
fn watch(caller: &Caller, place: Place) -> Times {
    let (times, mut pictures): (Times, _) = (Times::default(), caller.pictures(place));
    let noted = times.clone();
    std::thread::spawn(move || {
        loop {
            // Looks often enough to miss nothing, without a runtime.
            if pictures.has_changed().unwrap_or(false)
                && let Some(image) = pictures.borrow_and_update().clone()
            {
                let now = Instant::now();
                // People see themselves as in a mirror, and the number does not.
                let number = match place {
                    Place::Mine => pretend::number(&(*image).clone().mirrored()),
                    _ => pretend::number(&image),
                };
                noted.lock().unwrap().push((number, now, (image.width, image.height)));
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    });
    times
}

fn wait(caller: &Caller, stage: impl Fn(Stage) -> bool) -> Option<Uuid> {
    let calls = caller.calls();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        if let Some(call) = calls.borrow().iter().find(|call| stage(call.stage)) {
            return Some(call.id);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("Never got there: {:?}", calls.borrow());
    None
}

fn main() {
    tracing_subscriber::fmt().with_max_level(tracing::Level::INFO).init();
    // Another address of this computer is as far away as one in another home, as far as the first guess goes.
    let place =
        std::env::args().nth(1).map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |place| place.parse().expect("an address"));
    let room = Room::default();
    let two = [0, 1].map(|_| {
        let id = Uuid::new_v4();
        let places = Some(vec![place]);
        let setup = Setup { account: id, device: id, pretend: true, places, ..Setup::default() };
        let caller = Caller::start(setup, Chat(room.clone(), id)).expect("a thread");
        caller.drawn_at(Place::Camera(0), 1920, 1080);
        caller.drawn_at(Place::Mine, 320, 180);
        caller
    });
    *room.0.lock().unwrap() = two.to_vec();
    // The graphics card is asked once what it can do. An app does that when it starts.
    std::thread::sleep(Duration::from_secs(2));

    let start = Instant::now();
    two[0].call(Uuid::new_v4(), true);
    let Some(call) = wait(&two[1], |stage| stage == Stage::Ringing) else { return };
    println!("Rings after {:?}", start.elapsed());
    let (mine, theirs) = (watch(&two[0], Place::Mine), watch(&two[1], Place::Camera(0)));
    let start = Instant::now();
    two[1].answer(call, true);
    if wait(&two[0], |stage| matches!(stage, Stage::Talking { .. })).is_none() {
        return;
    }
    println!("Talks after {:?}", start.elapsed());

    let mut seen = 0;
    for second in 1..=20 {
        std::thread::sleep(Duration::from_secs(1));
        let theirs = theirs.lock().unwrap();
        if second == 1 {
            println!("First picture after {:?}", theirs.first().map(|(_, at, _)| *at - start));
        }
        if [1, 2, 3, 5, 10, 20].contains(&second) {
            let (calls, size) = (two[0].calls(), theirs.last().map(|(.., size)| *size));
            let quality = calls.borrow().first().map(|call| (call.quality, call.trouble.clone()));
            println!("After {second} s: {} pictures a second, {size:?}, {quality:?}", theirs.len() - seen);
        }
        seen = theirs.len();
    }

    // The same number comes around every two seconds, so the last time it was made is the right one.
    let (mine, theirs) = (mine.lock().unwrap(), theirs.lock().unwrap());
    let mut made: HashMap<u32, Vec<Instant>> = HashMap::new();
    mine.iter().for_each(|(number, at, _)| made.entry(*number).or_default().push(*at));
    let took = |(number, at, _): &(u32, Instant, _)| {
        Some(*at - *made.get(number)?.iter().rev().find(|made| *made <= at)?).filter(|took| took.as_millis() < 900)
    };
    let mut all: Vec<Duration> = theirs.iter().filter_map(took).collect();
    all.sort();
    if all.is_empty() {
        println!("No picture there is one of those here, so nobody knows how long they took");
    }
    let part = |share: usize| all.get(all.len() * share / 100).copied().unwrap_or_default();
    println!(
        "From the picture here to the picture there: half within {:?}, 95 % within {:?}, 99 % within {:?}",
        part(50),
        part(95),
        part(99),
    );
    let pauses = theirs.windows(2).map(|two| two[1].1 - two[0].1).filter(|gap| gap.as_millis() > 100);
    println!("{} pictures, {} pauses, {:?} in total", theirs.len(), pauses.clone().count(), pauses.sum::<Duration>());
    two[0].hang_up(call);
    std::thread::sleep(Duration::from_millis(300));
    println!("Calls left: {}", two.iter().map(|caller| caller.calls().borrow().len()).sum::<usize>());
}
