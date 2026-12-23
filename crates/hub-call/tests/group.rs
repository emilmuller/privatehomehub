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
    /// When which picture of whom was there, and how late.
    seen: Vec<(u16, Kind, Duration, Duration)>,
    heard: Vec<f32>,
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
}

/// Each device clicks at another moment of the second.
fn sound(device: usize, piece: u32) -> Frame {
    let mut sound = SILENCE;
    for (n, x) in sound.iter_mut().enumerate() {
        let time = (piece as usize * FRAME + n) as f32 / RATE as f32;
        let click = (time - device as f32 * 0.2).rem_euclid(1.) < 0.01;
        *x = (time * 900. * TAU).sin() * if click { 0.6 } else { 0.001 };
    }
    sound
}

impl Group {
    fn new(height: u32) -> Self {
        let now = Instant::now();
        let hub = ([10, 0, 0, 1], 7443).into();
        Self { start: now, now, hub, relay: Relay::new(now), devices: Vec::new(), pieces: 0, shown: 0, height }
    }

    fn join(&mut self, up: Weather, down: Weather) -> u16 {
        let (n, now) = (self.devices.len() as u8, self.now);
        // Devices guess from their addresses whether they are at home.
        let is_home = up.delay < Duration::from_millis(10);
        let place: SocketAddr = (if is_home { [10, 0, 0, 2 + n] } else { [10, 0, 1 + n, 2] }, 4000).into();
        let part = new_part();
        let mut talk = Talk::new(now, part, CallKey::new(1, [7; 32]), &[place], true).unwrap();
        talk.show(Showing { camera: 6_000_000, screen: 0 });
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
            seen: Vec::new(),
            heard: Vec::new(),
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
                device.work(now, start, self.height);
            }
        }
        if now >= next_sound {
            for (n, device) in self.devices.iter_mut().enumerate() {
                device.talk.say(now, &sound(n, self.pieces)).unwrap();
                device.heard.extend(device.talk.hear());
            }
            self.pieces += 1;
        }
        if now >= next_picture {
            for device in &mut self.devices {
                device.film(now, now - start, self.shown);
            }
            self.shown += 1;
        }
        for device in &mut self.devices {
            if device.until <= now {
                device.talk.tick(now).unwrap();
            }
            device.work(now, start, self.height);
        }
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
    fn work(&mut self, now: Instant, start: Instant, height: u32) {
        loop {
            match self.talk.step(now).unwrap() {
                Event::Wait(until) => break self.until = until,
                Event::Transmit { from, to, data } => self.up.send(now, Packet { from, to, data }),
                Event::Picture(whose, kind, picture) => {
                    self.seen.push((whose, kind, now - start, (now - start).saturating_sub(picture.at)));
                }
                Event::WholeWanted(kind) => _ = self.whole.insert(kind, true),
                Event::Seats => {
                    let cameras = self.talk.others().map(|(seat, _)| (seat, height)).collect();
                    self.talk.wish(Wish { cameras, screens: Vec::new() });
                }
                Event::Connected | Event::Split(_) | Event::Interrupted => {}
            }
        }
    }

    fn film(&mut self, now: Instant, at: Duration, shown: u32) {
        let split = self.talk.split();
        for (kind, bits, pace) in [(Kind::Camera, split.camera, pace(split.camera)), (Kind::Small, split.small, 20)] {
            if bits == 0 || !shown.is_multiple_of(PICTURES / pace) || !self.talk.has_room(now, kind) {
                continue;
            }
            let whole = self.whole.insert(kind, false).unwrap_or(true);
            let count = self.count.entry(kind).or_default();
            *count = if whole { 0 } else { *count + 1 };
            let back = if whole { 0 } else { 2 - (*count % 2) as u8 };
            let size = bits / 8 / pace * if whole { 3 } else { 1 };
            self.talk.picture(now, kind, &Picture { at, back, data: vec![1; size as usize] }).unwrap();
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

    group.relay.leave(group.now, late);
    group.devices.pop();
    group.run(seconds(1));
    assert!(group.devices.iter().all(|device| device.talk.others().count() == 1));
}
