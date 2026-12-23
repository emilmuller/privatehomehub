//! Plays small videos as if they came from far away.

use std::{
    io,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use hub_player::{Player, Source, Status};

struct Far {
    video: Vec<u8>,
    delay: Duration,
    read: Arc<AtomicU64>,
    /// How many times it fails first.
    fails: AtomicU64,
}

impl Source for Far {
    fn size(&self) -> u64 {
        self.video.size()
    }

    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        thread::sleep(self.delay);
        if self.fails.fetch_update(Relaxed, Relaxed, |left| left.checked_sub(1)).is_ok() {
            return Err(io::Error::other("the hub is away"));
        }
        self.read.fetch_add(range.end - range.start, Relaxed);
        self.video.read(range)
    }
}

fn far(name: &str, delay: u64, fails: u64) -> Far {
    let video = std::fs::read(format!("../hub-media/tests/samples/{name}")).unwrap();
    Far { video, delay: Duration::from_millis(delay), read: Arc::default(), fails: fails.into() }
}

fn until(player: &Player, mut what: impl FnMut(&Status) -> bool) -> Status {
    let began = Instant::now();
    loop {
        let status = player.status();
        if what(&status) {
            return status;
        }
        assert!(began.elapsed() < Duration::from_secs(10), "{status:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn at(player: &Player) -> Option<f64> {
    player.images().borrow().as_ref().map(|image| image.at)
}

#[test]
fn from_the_start_to_the_end() {
    for name in ["h264.mp4", "hevc.mov", "turned.mov"] {
        let player = Player::open(far(name, 20, 1), 1000);
        // The first picture is there before anybody plays it.
        let status = until(&player, |_| at(&player).is_some());
        assert!(!status.playing && status.at == 0. && status.seconds > 0.3, "{status:?}");
        let began = Instant::now();
        player.play();
        let mut seen = Vec::new();
        until(&player, |status| {
            seen.extend(at(&player).filter(|at| seen.last() != Some(at)));
            status.ended
        });
        let took = began.elapsed().as_secs_f64();
        assert!((took - status.seconds).abs() < 0.3, "{name}: {took} instead of {}", status.seconds);
        assert!(seen.is_sorted() && seen.len() > 3, "{name}: {seen:?}");
        // Again from the start.
        player.play();
        until(&player, |status| status.playing && status.at > 0.1 && status.at < 0.5);
    }
}

#[test]
fn stops_and_goes_elsewhere() {
    let player = Player::open(far("h264.mp4", 0, 0), 1000);
    let seconds = until(&player, |status| status.seconds > 0.).seconds;
    player.play();
    until(&player, |status| status.at > 0.2);
    player.pause();
    let there = player.status().at;
    thread::sleep(Duration::from_millis(100));
    assert_eq!(player.status().at, there);
    for share in [0.8, 0.1, 0.5] {
        player.go_to(seconds * share);
        until(&player, |_| at(&player).is_some_and(|at| (at - seconds * share).abs() < 0.12));
        assert!(!player.status().playing);
    }
}

#[test]
fn what_cannot_be_played_says_so() {
    let player = Player::open(b"hello".repeat(100), 1000);
    until(&player, |status| status.refused && !status.waiting);
    // The processor cannot do this one, and not every graphics card can.
    let player = Player::open(far("av1.mp4", 0, 0), 1000);
    until(&player, |status| status.refused || at(&player).is_some());
}

#[test]
fn waits_for_a_hub_that_is_away() {
    let player = Player::open(far("h264.mp4", 0, 4), 1000);
    player.play();
    until(&player, |status| status.trouble.is_some());
    until(&player, |status| status.trouble.is_none() && status.at > 0.3);
}
