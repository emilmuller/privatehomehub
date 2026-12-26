//! A call of a group through the hub, over pretend networks. In numbers with
//!
//!     cargo test --release -p hub-call --test group -- --nocapture

use std::{
    collections::BTreeMap,
    f32::consts::TAU,
    net::SocketAddr,
    time::{Duration, Instant},
};

use hub_call::{
    budget::{Showing, pace},
    keys::{CallKey, Kind, new_part},
    pretend::{Network, Packet, Weather},
    relay::{Relay, SMALL, Share, Task, Wish},
    talk::{Event, Picture, Talk},
};
use hub_sound::{FRAME, Frame, RATE, SILENCE};
use hub_video::Coding;

const PICTURES: u32 = 60;

struct Device {
    talk: Talk,
    seat: u16,
    place: SocketAddr,
    /// To the hub, and from there.
    up: Network,
    down: Network,
    until: Instant,
    whole: BTreeMap<Kind, bool>,
    count: BTreeMap<Kind, u32>,
    whole_is: u32,
    /// When its camera starts, and how many pictures come at once because the computer is busy.
    films_from: Duration,
    burst: u32,
    /// When which picture of whom was there, and how late.
    seen: Vec<(u16, Kind, Duration, Duration)>,
    heard: Vec<f32>,
    /// Whether there was something to hear from a screen, each 10 ms.
    along: Vec<bool>,
}

struct Group {
    start: Instant,
    now: Instant,
    hub: SocketAddr,
    relay: Relay,
    devices: Vec<Device>,
    pieces: u32,
    shown: u32,
    height: u32,
    /// Whose screen is shared.
    shares: Option<u16>,
}

/// Each device clicks at another moment of the second.
fn sound(device: usize, piece: u32) -> Frame {
    let mut sound = SILENCE;
    for (n, x) in sound.iter_mut().enumerate() {
        let time = (piece as usize * FRAME + n) as f32 / RATE as f32;
        let click = (time - device as f32 * 0.2).rem_euclid(1.) < 0.01;
        // Quiet things and voices both repeat themselves some hundred times a second, which is what lets a listener catch up.
        *x = if click { (time * 900. * TAU).sin() * 0.6 } else { (time * 150. * TAU).sin() * 0.001 };
    }
    sound
}

impl Group {
    fn new(height: u32) -> Self {
        let now = Instant::now();
        let hub = ([10, 0, 0, 1], 7443).into();
        Self {
            start: now,
            now,
            hub,
            relay: Relay::new(now),
            devices: Vec::new(),
            pieces: 0,
            shown: 0,
            height,
            shares: None,
        }
    }

    fn join(&mut self, up: Weather, down: Weather) -> u16 {
        let (n, now) = (self.devices.len() as u8, self.now);
        // Devices guess from their addresses whether they are at home.
        let is_home = up.delay < Duration::from_millis(10);
        let place: SocketAddr = (if is_home { [10, 0, 0, 2 + n] } else { [10, 0, 1 + n, 2] }, 4000).into();
        let part = new_part();
        let mut talk = Talk::new(now, part, CallKey::new(1, [7; 32]), &[place], true).unwrap();
        talk.show(Showing { camera: 6_000_000, ..Showing::default() });
        let (seat, terms) = self.relay.join(now, part, &talk.terms(), &[self.hub]).unwrap().unwrap();
        talk.agree_with_hub(&terms).unwrap();
        talk.tick(now).unwrap();
        self.devices.push(Device {
            talk,
            seat,
            place,
            up: Network::new(up, u64::from(n) * 2),
            down: Network::new(down, u64::from(n) * 2 + 1),
            until: now,
            whole: BTreeMap::new(),
            count: BTreeMap::new(),
            whole_is: 3,
            films_from: Duration::ZERO,
            burst: 1,
            seen: Vec::new(),
            heard: Vec::new(),
            along: Vec::new(),
        });
        seat
    }

    fn run(&mut self, length: Duration) {
        let end = self.now + length;
        while self.now < end {
            self.step();
        }
    }

    fn step(&mut self) {
        let start = self.start;
        let next_sound = start + Duration::from_millis(10) * self.pieces;
        let next_picture = start + Duration::from_secs(1) * self.shown / PICTURES;
        // The hub first, because it says when it has to be asked again.
        let now = self.now;
        let hub_until = loop {
            match self.relay.step(now) {
                Task::Wait(until) => break until,
                Task::Gone { seat } => self.relay.leave(now, seat),
                Task::Transmit { from, to, data } => {
                    if let Some(device) = self.devices.iter_mut().find(|device| device.place == to) {
                        device.down.send(now, Packet { from, to, data });
                    }
                }
            }
        };
        let timers = self.devices.iter().flat_map(|it| [Some(it.until), it.up.next(), it.down.next()]).flatten();
        let now = timers.chain([next_sound, next_picture, hub_until]).min().unwrap().max(now);
        self.now = now;
        for device in &mut self.devices {
            while let Some(packet) = device.up.receive(now) {
                self.relay.arrived(now, packet.from, packet.to, &packet.data);
            }
            while let Some(packet) = device.down.receive(now) {
                device.talk.arrived(now, packet.from, packet.to, &packet.data).unwrap();
                device.work(now, start, self.height, self.shares);
            }
        }
        if now >= next_sound {
            for (n, device) in self.devices.iter_mut().enumerate() {
                device.talk.say(now, &sound(n, self.pieces)).unwrap();
                device.heard.extend(device.talk.hear());
                if self.shares == Some(device.seat) {
                    let tone = |at: usize| (at as f32 * 440. / RATE as f32 * TAU).sin() * 0.2;
                    let sound = std::array::from_fn(|at| [tone(self.pieces as usize * FRAME + at); 2]);
                    device.talk.play_along(now, &sound).unwrap();
                }
                device.along.push(device.talk.hear_along().is_some());
            }
            self.pieces += 1;
        }
        if now >= next_picture {
            for device in &mut self.devices {
                if now - start >= device.films_from && self.shown.is_multiple_of(device.burst) {
                    (0..device.burst).for_each(|n| device.film(now, now - start, self.shown + n));
                }
            }
            self.shown += 1;
        }
        for device in &mut self.devices {
            if device.until <= now {
                device.talk.tick(now).unwrap();
            }
            device.work(now, start, self.height, self.shares);
        }
    }

    /// Somebody shares their screen, and everybody looks at it with the faces small beside it.
    fn share(&mut self, whose: u16) {
        self.shares = Some(whose);
        let device = self.devices.iter_mut().find(|device| device.seat == whose).unwrap();
        device.talk.show(Showing { camera: 6_000_000, screen: 20_000_000, sound: true });
    }

    /// Pictures of a camera that a device saw since then, and how late the slow ones were.
    fn seen(&self, by: usize, whose: u16, kind: Kind, since: Duration) -> (usize, Duration) {
        let of_it = self.devices[by].seen.iter().filter(|it| (it.0, it.1) == (whose, kind) && it.2 >= since);
        let mut late: Vec<Duration> = of_it.map(|it| it.3).collect();
        late.sort();
        (late.len(), late.get(late.len() * 95 / 100).copied().unwrap_or_default())
    }

    fn print(&self, name: &str, since: Duration) {
        println!("{name}");
        for (n, device) in self.devices.iter().enumerate() {
            let others = self.devices.iter().filter(|other| other.seat != device.seat).map(|other| {
                let [large, small] = [Kind::Camera, Kind::Small].map(|kind| self.seen(n, other.seat, kind, since));
                let hearing = device.talk.hearing(other.seat);
                format!(
                    "    {}: {:?}, large {large:?}, small {small:?}, voice waits {} ms, {:.1} % made up",
                    other.seat,
                    self.relay.gets(device.seat, other.seat).unwrap(),
                    hearing.waits,
                    hearing.made_up * 100.,
                )
            });
            println!("  {} sends {:?}", device.seat, device.talk.split());
            others.for_each(|other| println!("{other}"));
        }
    }
}

impl Device {
    fn wish(&mut self, height: u32, shares: Option<u16>) {
        // The window makes room for a screen once there is something to see.
        let sees = shares.is_some() && self.seen.iter().any(|it| it.1 == Kind::Screen);
        let cameras = self.talk.others().map(|(seat, _)| (seat, if sees { SMALL } else { height })).collect();
        let screens = self.talk.others().map(|(seat, _)| seat).collect();
        self.talk.wish(Wish { cameras, screens });
    }

    fn work(&mut self, now: Instant, start: Instant, height: u32, shares: Option<u16>) {
        loop {
            match self.talk.step(now).unwrap() {
                Event::Wait(until) => break self.until = until,
                Event::Transmit { from, to, data } => self.up.send(now, Packet { from, to, data }),
                Event::Picture(whose, kind, picture, _) => {
                    self.seen.push((whose, kind, now - start, (now - start).saturating_sub(picture.at)));
                    self.wish(height, shares);
                }
                Event::WholeWanted(kind) => _ = self.whole.insert(kind, true),
                Event::Seats => self.wish(height, shares),
                Event::Connected | Event::Split(_) | Event::Interrupted => {}
            }
        }
    }

    fn film(&mut self, now: Instant, at: Duration, shown: u32) {
        let split = self.talk.split();
        let all = [
            (Kind::Camera, split.camera, pace(split.camera)),
            (Kind::Small, split.small, 20),
            (Kind::Screen, split.screen, 30),
        ];
        for (kind, bits, pace) in all {
            if bits == 0 || !shown.is_multiple_of(PICTURES / pace) || !self.talk.has_room(now, kind) {
                continue;
            }
            let whole = self.whole.insert(kind, false).unwrap_or(true);
            let count = self.count.entry(kind).or_default();
            *count = if whole { 0 } else { *count + 1 };
            let back = if whole { 0 } else { 2 - (*count % 2) as u8 };
            let size = bits / 8 / pace * if whole { self.whole_is } else { 1 };
            self.talk
                .picture(now, kind, Picture { at, back, coding: Coding::H264, data: vec![1; size as usize] })
                .unwrap();
        }
    }

    /// How late the voice of another device is, from the clicks of the last seconds.
    fn voice(&self, device: usize) -> Option<f32> {
        let last = self.heard.len() / RATE - 1;
        let late = |second: usize| {
            let from = second * RATE + device * RATE / 5;
            let at = self.heard.get(from..from + RATE / 5)?.iter().position(|x| x.abs() > 0.2)?;
            Some(at as f32 * 1000. / RATE as f32)
        };
        let all: Vec<f32> = (last.saturating_sub(4)..last).filter_map(late).collect();
        (all.len() >= 3).then(|| all.iter().sum::<f32>() / all.len() as f32)
    }

    /// How many clicks there were in the last seconds, from whomever.
    fn clicks(&self, last: usize) -> usize {
        let sound = &self.heard[self.heard.len() - last * RATE..];
        let loud: Vec<bool> = sound.chunks(RATE / 20).map(|part| part.iter().any(|x| x.abs() > 0.2)).collect();
        loud.windows(2).filter(|two| !two[0] && two[1]).count()
    }
}

const fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn four_at_home_see_and_hear_each_other() {
    let mut group = Group::new(720);
    let seats: Vec<u16> = (0..4).map(|_| group.join(Weather::HOME, Weather::HOME)).collect();
    group.run(seconds(12));
    group.print("Four at home", seconds(8));
    for by in 0..4 {
        for (n, seat) in seats.iter().enumerate().filter(|(n, _)| *n != by) {
            let (count, late) = group.seen(by, *seat, Kind::Camera, seconds(8));
            assert!(count > 200 && late < Duration::from_millis(60), "{count} {late:?}");
            let voice = group.devices[by].voice(n);
            assert!(voice.is_some_and(|late| late < 80.), "{voice:?}");
        }
    }
}

#[test]
fn a_screen_moves_from_the_first_moment() {
    // The last number is how fast the line of the last one is, when the others have a better one.
    for (wait, whole, room, last) in [(1, 3, 100, 100), (8, 10, 100, 100), (3, 3, 8, 8), (8, 3, 5, 5), (8, 3, 50, 2)] {
        let line = |room: u64| Weather { room, ..Weather::HOME };
        let mut group = Group::new(720);
        for n in 0..4 {
            group.join(Weather::HOME, line(if n == 3 { last } else { room } * 1_000_000));
        }
        group.run(seconds(wait));
        group.devices[0].whole_is = whole;
        group.share(group.devices[0].seat);
        group.run(seconds(5));
        for by in 1..4 {
            let of_it = group.devices[by].seen.iter().filter(|it| it.1 == Kind::Screen);
            let times: Vec<Duration> = of_it.map(|it| it.2 - seconds(wait)).collect();
            let first = times[0];
            let pause = times.windows(2).map(|two| two[1] - two[0]).max().unwrap();
            println!("{room} and {last} Mbit/s: first {first:?}, {} pictures, longest pause {pause:?}", times.len());
            // Whoever has a slow line sometimes misses it for a moment.
            let (soon, longest, least) = if last > 8 { (150, 300, 130) } else { (700, 1500, 30) };
            assert!(first < Duration::from_millis(soon) && pause < Duration::from_millis(longest));
            assert!(times.len() > least);
            let along = &group.devices[by].along;
            let heard = along.iter().rev().take(400).filter(|is_there| **is_there).count();
            assert!(heard > 390, "what the screen plays was there for {heard} of 400 pieces");
        }
    }
}

#[test]
fn voices_come_before_what_a_screen_plays() {
    let slow = Weather { room: 300_000, delay: Duration::from_millis(20), ..Weather::HOME };
    let mut group = Group::new(180);
    let shares = group.join(Weather::HOME, Weather::HOME);
    group.join(Weather::HOME, Weather::HOME);
    group.join(slow, slow);
    group.run(seconds(6));
    group.share(shares);
    group.run(seconds(8));
    let heard = |n: usize| group.devices[n].along.iter().rev().take(400).filter(|is_there| **is_there).count();
    let clicks = group.devices[2].clicks(5);
    println!("{} and {} of 400 pieces were there, and {clicks} of 10 clicks", heard(1), heard(2));
    assert!(heard(1) > 390 && (9..=10).contains(&clicks));
}

#[test]
fn a_camera_that_starts_later_is_sharp_and_stays_sharp() {
    let far = Weather {
        room: 20_000_000,
        delay: Duration::from_millis(20),
        jitter: Duration::from_millis(3),
        ..Weather::HOME
    };
    for (line, burst, whole) in [(Weather::HOME, 1, 8), (Weather::HOME, 6, 8), (far, 1, 8), (far, 4, 4)] {
        let mut group = Group::new(720);
        group.join(line, line);
        let late = group.join(line, line);
        let device = &mut group.devices[1];
        (device.films_from, device.whole_is, device.burst) = (seconds(8), whole, burst);
        group.run(seconds(20));
        let seen: Vec<_> = group.devices[0].seen.iter().filter(|it| it.0 == late).collect();
        let first = seen.iter().find(|it| it.1 == Kind::Camera).map(|it| it.2 - seconds(8));
        let small = seen.iter().filter(|it| it.1 == Kind::Small).count();
        let large: Vec<Duration> = seen.iter().filter(|it| it.1 == Kind::Camera).map(|it| it.2).collect();
        let pause = large.windows(2).map(|two| two[1] - two[0]).max();
        println!("{:?}, {burst} at once: first {first:?}, {small} small ones, pause {pause:?}", line.delay);
        assert!(first.is_some_and(|first| first < Duration::from_millis(400)), "{first:?}");
        assert!(small < 10 && pause < Some(Duration::from_millis(400)), "{small} {pause:?}");
    }
}

#[test]
fn a_narrow_line_gets_small_pictures_and_disturbs_nobody() {
    let far = |room| Weather {
        room,
        delay: Duration::from_millis(25),
        jitter: Duration::from_millis(3),
        loss: 0.01,
        burst: 2.,
        ..Weather::HOME
    };
    let mut group = Group::new(720);
    let one = group.join(Weather::HOME, Weather::HOME);
    let two = group.join(Weather::HOME, Weather::HOME);
    let narrow = group.join(far(5_000_000), far(1_500_000));
    group.run(seconds(14));
    group.print("One of three has 1.5 Mbit/s", seconds(8));
    // Those with a good line do not notice.
    assert!(group.seen(0, two, Kind::Camera, seconds(8)).0 > 300);
    assert!(group.relay.gets(narrow, one).unwrap() >= Share::Small);
    let (small, late) = group.seen(2, one, Kind::Small, seconds(8));
    assert!(small > 60 && late < Duration::from_millis(400), "{small} {late:?}");
    let voices: Vec<_> = [0, 1].iter().map(|n| group.devices[2].voice(*n)).collect();
    assert!(voices.iter().all(|late| late.is_some_and(|late| late < 200.)), "{voices:?}");
}

#[test]
fn everybody_is_seen_on_a_slow_line() {
    let slow = Weather {
        room: 600_000,
        delay: Duration::from_millis(30),
        jitter: Duration::from_millis(5),
        loss: 0.002,
        burst: 2.,
        queue: Duration::from_millis(400),
    };
    let mut group = Group::new(720);
    let two = [(); 2].map(|()| group.join(Weather::HOME, Weather::HOME));
    group.join(slow, slow);
    group.run(seconds(20));
    group.print("One of three has 600 kbit/s", seconds(8));
    for whose in two {
        let all = [Kind::Camera, Kind::Small].map(|kind| group.seen(2, whose, kind, seconds(8)).0);
        assert!(all.iter().sum::<usize>() > 5 * 12, "{all:?} in 12 seconds");
    }
    // Those with a good line see each other as large as before.
    assert!(group.seen(0, two[1], Kind::Camera, seconds(8)).0 > 300);
}

#[test]
fn whoever_comes_later_is_seen_at_once_and_whoever_leaves_is_gone() {
    let mut group = Group::new(SMALL);
    group.join(Weather::HOME, Weather::HOME);
    group.join(Weather::HOME, Weather::HOME);
    group.run(seconds(3));
    let late = group.join(Weather::HOME, Weather::HOME);
    group.run(seconds(2));
    group.print("Drawn small", seconds(3));
    for by in 0..2 {
        let first = group.devices[by].seen.iter().find(|it| it.0 == late).map(|it| it.2);
        assert!(first.is_some_and(|at| at < seconds(4)), "{first:?}");
    }
    // Nobody draws them large, so nobody sends them large.
    assert_eq!(group.devices[0].talk.split().camera, 0);
    assert!(group.devices[2].seen.iter().all(|it| it.1 == Kind::Small));

    // Somebody's connection breaks, and comes back.
    let broken = Weather { loss: 1., ..Weather::HOME };
    group.devices[2].up = Network::new(broken, 9);
    group.run(seconds(2));
    assert!(!group.devices[0].talk.is_lost(late));
    group.run(seconds(2));
    assert!(group.devices[0].talk.is_lost(late) && !group.devices[0].talk.is_lost(group.devices[1].seat));
    group.devices[2].up = Network::new(Weather::HOME, 10);
    group.run(seconds(1));
    assert!(!group.devices[0].talk.is_lost(late));

    group.relay.leave(group.now, late);
    group.devices.pop();
    group.run(seconds(1));
    assert!(group.devices.iter().all(|device| device.talk.others().count() == 1));
}

#[test]
fn somebody_far_away_looks_good_soon() {
    for room in [50_u64, 20, 6] {
        let far = |room: u64| Weather {
            room: room * 1_000_000,
            delay: Duration::from_millis(20),
            jitter: Duration::from_millis(3),
            loss: 0.002,
            burst: 2.,
            ..Weather::HOME
        };
        let mut group = Group::new(720);
        let here = group.join(Weather::HOME, Weather::HOME);
        let there = group.join(far(room), far(room));
        let mut gets = Vec::new();
        for _ in 0..20 {
            group.run(Duration::from_millis(500));
            let rooms = [here, there].map(|seat| group.relay.room(seat) / 1000);
            gets.push((
                rooms,
                group.devices[0].talk.split().camera / 1000,
                group.devices[1].talk.split().camera / 1000,
            ));
        }
        println!("{room} Mbit/s: {gets:?}");
        // What each of them sends, after a second and in the end.
        let (_, first, second) = gets[2];
        assert!(first > 1_000 && second > 1_500, "{gets:?}");
        let (_, first, second) = gets[19];
        assert!(first > 1_500 && second > 2_000, "{gets:?}");
    }
}

/// What somebody notices of a line, in one part of a call.
#[derive(Debug, Clone, Copy)]
struct Noticed {
    /// The share of the voice that had to be made up.
    made_up: f32,
    /// How late the voice is, in milliseconds.
    late: f32,
    /// Pictures a second, and the longest time without a new one.
    pictures: f32,
    pause: Duration,
}

impl std::fmt::Display for Noticed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { made_up, late, pictures, pause } = self;
        write!(f, "{:4.1} % {late:4.0} ms {pictures:4.0}/s {:4.1} s", made_up * 100., pause.as_secs_f32())
    }
}

impl Group {
    /// Goes on for a while, and says what each of two people noticed of the other one.
    fn notice(&mut self, length: Duration) -> [Noticed; 2] {
        let made_up = |group: &Self, n: usize| {
            let hearing = group.devices[n].talk.hearing(group.devices[1 - n].seat);
            hearing.made_up * group.devices[n].heard.len() as f32
        };
        let (from, before) = (self.now - self.start, [0, 1].map(|n| (made_up(self, n), self.devices[n].heard.len())));
        self.run(length);
        let to = self.now - self.start;
        [0, 1].map(|n| {
            let device = &self.devices[n];
            let made_up = (made_up(self, n) - before[n].0) / (device.heard.len() - before[n].1) as f32;
            let at = |seconds: f32| device.heard.get((seconds * RATE as f32) as usize..).unwrap_or_default();
            let clicks = from.as_secs()..to.as_secs() - 1;
            let late = clicks.filter_map(|second| {
                let click = second as f32 + (1 - n) as f32 * 0.2;
                let sound = at(click);
                sound[..sound.len().min(RATE * 9 / 10)].iter().position(|x| x.abs() > 0.2)
            });
            let late: Vec<f32> = late.map(|at| at as f32 * 1000. / RATE as f32).collect();
            let seen: Vec<Duration> = device.seen.iter().map(|it| it.2).filter(|at| *at >= from).collect();
            let moments: Vec<Duration> = [from].into_iter().chain(seen.iter().copied()).chain([to]).collect();
            Noticed {
                made_up,
                late: late.iter().sum::<f32>() / late.len() as f32,
                pictures: seen.len() as f32 / length.as_secs_f32(),
                pause: moments.windows(2).map(|two| two[1].saturating_sub(two[0])).max().unwrap_or_default(),
            }
        })
    }

    fn line(&mut self, up: Weather, down: Weather) {
        (self.devices[1].up.weather, self.devices[1].down.weather) = (up, down);
    }
}

#[test]
fn a_bad_line_costs_pictures_first_and_the_voice_last() {
    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }
    let good = Weather { room: 30_000_000, delay: ms(15), jitter: ms(2), loss: 0.001, burst: 2., queue: ms(100) };
    let slow = |kbits: u64| Weather {
        room: kbits * 1000,
        delay: ms(30),
        jitter: ms(5),
        loss: 0.002,
        burst: 2.,
        queue: ms(400),
    };
    let lossy = |loss: f64| Weather { loss, burst: 3., ..good };
    // How both ways are, and how late the voice may be then and how many pictures a second there are at least.
    let lines = [
        ("1 Mbit/s up, 10 down", slow(1000), slow(10_000), (300., 15.)),
        ("500 kbit/s", slow(500), slow(500), (300., 5.)),
        ("250 kbit/s", slow(250), slow(250), (300., 3.)),
        ("120 kbit/s", slow(120), slow(120), (300., 0.)),
        ("60 kbit/s", slow(60), slow(60), (550., 0.)),
        ("5 % lost", lossy(0.05), lossy(0.05), (100., 50.)),
        ("20 % lost", lossy(0.2), lossy(0.2), (130., 25.)),
        ("Wavering", Weather { jitter: ms(40), ..slow(3000) }, Weather { jitter: ms(40), ..slow(3000) }, (450., 15.)),
        (
            "A slow router",
            Weather { queue: ms(1500), ..slow(2000) },
            Weather { queue: ms(1500), ..slow(2000) },
            (250., 20.),
        ),
        // It throws away what does not fit instead of letting it wait.
        (
            "A strict router",
            Weather { queue: ms(80), jitter: ms(2), ..slow(1000) },
            Weather { queue: ms(80), jitter: ms(2), ..slow(1000) },
            (250., 15.),
        ),
        ("Nothing at all", lossy(1.), lossy(1.), (0., 0.)),
    ];
    let calls = lines.map(|(name, up, down, (latest, least))| {
        std::thread::spawn(move || {
            let mut said =
                format!("{name:22} voice made up, late, pictures, longest pause: to the bad line | from there\n");
            for begins_bad in [false, true] {
                let mut group = Group::new(720);
                let first = if begins_bad { (up, down) } else { (good, good) };
                group.join(Weather::HOME, Weather::HOME);
                group.join(first.0, first.1);
                let parts: &[(&str, bool, u64)] = if begins_bad {
                    &[("begins bad", true, 5), ("  later", true, 15)]
                } else {
                    &[
                        ("good", false, 10),
                        ("gets bad", true, 4),
                        ("  stays so", true, 14),
                        ("good again", false, 4),
                        ("  stays so", false, 8),
                    ]
                };
                for (part, is_bad, length) in parts {
                    let (up, down) = if *is_bad { (up, down) } else { (good, good) };
                    group.line(up, down);
                    let [from, to] = group.notice(seconds(*length));
                    said += &format!("  {part:12} {to}  |  {from}\n");
                    let (latest, least) = match *part {
                        "  stays so" if !is_bad => (200., 40.),
                        "  stays so" | "  later" if down.loss < 1. => (latest, least),
                        _ => continue,
                    };
                    for it in [to, from] {
                        let is_fine = it.made_up < 0.03 && it.late < latest && it.pictures >= least;
                        assert!(is_fine, "{name}, {part}: {it}\n{said}");
                    }
                }
            }
            said
        })
    });
    for call in calls {
        println!("{}", call.join().expect("a call goes on"));
    }
}
