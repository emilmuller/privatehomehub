//! Whole calls over pretend networks, in numbers: how late voice and pictures are, what is missing, how much fits.
//!
//!     cargo run --release -p hub-call --example call_score
//!
//! Compressing pictures is only pretended: one picture is as big as the plan says, a whole one four times that.

use std::{
    collections::{BTreeMap, VecDeque},
    f32::consts::TAU,
    net::SocketAddr,
    time::{Duration, Instant},
};

use hub_call::{
    budget::{Showing, pace},
    keys::{CallKey, Kind, new_part},
    pretend::{Network, Packet, Weather},
    talk::{Event, Picture, Talk},
};
use hub_sound::{FRAME, Frame, RATE, SILENCE};
use hub_video::Coding;

const SECONDS: usize = 30;
const PICTURES: usize = 60;

/// One side: a call, and the network away from it.
struct Side {
    talk: Talk,
    network: Network,
    whole: bool,
    /// Pictures since the last whole one.
    count: u32,
    /// When each picture arrived, by when it was recorded.
    pictures: Vec<(Duration, Duration)>,
    connected: Option<Duration>,
    rooms: Vec<u32>,
    until: Instant,
}

impl Side {
    fn run(&mut self, now: Instant, start: Instant) {
        loop {
            match self.talk.step(now).unwrap() {
                Event::Wait(until) => break self.until = until,
                Event::Transmit { from, to, data } => self.network.send(now, Packet { from, to, data }),
                Event::Connected => self.connected = Some(now - start),
                Event::Picture(_, _, picture, shown) => self.pictures.push((picture.at, shown - start)),
                Event::WholeWanted(_) => self.whole = true,
                Event::Split(_) | Event::Seats | Event::Interrupted => {}
            }
        }
    }
}

/// Clicks, a second apart, to see when they are heard, over a hum that is never quite silent.
fn sound(piece: usize) -> Frame {
    let mut sound = SILENCE;
    for (n, x) in sound.iter_mut().enumerate() {
        let time = (piece * FRAME + n) as f32 / RATE as f32;
        let click = time.fract() < 0.01;
        *x = (time * 900. * TAU).sin() * if click { 0.6 } else { 0.002 };
    }
    sound
}

fn call(name: &str, weather: Weather, near: bool, want: u32) -> String {
    let start = Instant::now();
    let places: [SocketAddr; 2] = [([10, 0, 0, 1], 4000).into(), ([10, 0, u8::from(!near), 2], 4000).into()];
    let (parts, key) = ([new_part(), new_part()], CallKey::new(1, [7; 32]));
    let mut sides = [0, 1].map(|n| {
        let mut talk = Talk::new(start, parts[n], key.clone(), &places[n..=n], n == 0).unwrap();
        talk.show(Showing { camera: want, ..Showing::default() });
        Side {
            talk,
            network: Network::new(weather, n as u64 + 1),
            whole: true,
            count: 0,
            pictures: Vec::new(),
            connected: None,
            rooms: Vec::new(),
            until: start,
        }
    });
    let terms = [0, 1].map(|n| sides[n].talk.terms());
    for (n, side) in sides.iter_mut().enumerate() {
        side.talk.agree(&terms[1 - n], parts[1 - n]).unwrap();
        side.talk.tick(start).unwrap();
        side.run(start, start);
    }

    let mut chance = fastrand::Rng::with_seed(3);
    let (mut pieces, mut shown) = (0, 0);
    let mut heard: VecDeque<f32> = VecDeque::new();
    let end = start + Duration::from_secs(SECONDS as u64);
    let mut now = start;
    while now < end {
        let next_sound = start + Duration::from_millis(10) * pieces as u32;
        let next_picture = start + Duration::from_secs(1) * shown as u32 / PICTURES as u32;
        let timers = sides.iter().flat_map(|side| [Some(side.until), side.network.next()]).flatten();
        now = timers.chain([next_sound, next_picture]).min().unwrap().max(now);
        for n in 0..2 {
            while let Some(packet) = sides[1 - n].network.receive(now) {
                sides[n].talk.arrived(now, packet.from, packet.to, &packet.data).unwrap();
                sides[n].run(now, start);
            }
        }
        if now >= next_sound {
            for side in &mut sides {
                side.talk.say(now, &sound(pieces)).unwrap();
            }
            heard.extend(sides[1].talk.hear());
            _ = sides[0].talk.hear();
            pieces += 1;
        }
        if now >= next_picture {
            for side in &mut sides {
                let bits = side.talk.split().camera;
                side.rooms.push(bits);
                let every = PICTURES / pace(bits) as usize;
                if bits == 0 || shown % every != 0 || !side.talk.has_room(now, Kind::Camera) {
                    continue;
                }
                let whole = std::mem::take(&mut side.whole);
                // Nothing builds on every second picture, so it can get lost.
                side.count = if whole { 0 } else { side.count + 1 };
                let back = if whole {
                    0
                } else if side.count % 2 == 0 {
                    2
                } else {
                    1
                };
                let size =
                    bits as f64 / 8. / f64::from(pace(bits)) * (0.7 + 0.6 * chance.f64()) * if whole { 4. } else { 1. };
                let picture = Picture { at: now - start, back, coding: Coding::H264, data: vec![0; size as usize] };
                side.talk.picture(now, Kind::Camera, picture).unwrap();
            }
            shown += 1;
        }
        for side in &mut sides {
            if side.until <= now {
                side.talk.tick(now).unwrap();
            }
            side.run(now, start);
        }
    }

    // The first click after things have settled.
    let heard: Vec<f32> = heard.into();
    let click = |second: usize| {
        let from = second * RATE;
        let at = heard[from..(from + RATE).min(heard.len())].iter().position(|x| x.abs() > 0.2)?;
        Some(at as f32 * 1000. / RATE as f32)
    };
    let clicks: Vec<f32> = (5..SECONDS).filter_map(click).collect();
    let voice_delay = clicks.iter().sum::<f32>() / clicks.len() as f32;
    let other = &sides[1];
    let mut late: Vec<f64> = other.pictures.iter().map(|(at, seen)| (*seen - *at).as_secs_f64() * 1000.).collect();
    late.sort_by(f64::total_cmp);
    let part = |share: f64| late.get((late.len() as f64 * share) as usize).copied().unwrap_or(f64::NAN);
    let gaps = other.pictures.windows(2).map(|two| two[1].1 - two[0].1).filter(|gap| gap.as_millis() > 150);
    let frozen: Duration = gaps.clone().sum();
    let hearing = other.talk.hearing(0);
    let mut at_full = BTreeMap::new();
    for second in [2, 5, 10, 29] {
        let rooms = &sides[0].rooms[(second - 1) * PICTURES..second * PICTURES];
        at_full.insert(second, rooms.iter().map(|bits| u64::from(*bits)).sum::<u64>() as f64 / PICTURES as f64 / 1e6);
    }
    let room: Vec<String> = at_full.iter().map(|(second, bits)| format!("{bits:.1} after {second} s")).collect();
    format!(
        "{name}\n  connected in {} ms; voice {voice_delay:.0} ms late, {:.1} % made up\n  pictures {:.0} ms late (95 %: {:.0} ms), {} a second, {} pauses, {:.1} s in total\n  Mbit/s for pictures: {}",
        other.connected.unwrap_or_default().as_millis(),
        hearing.made_up * 100.,
        part(0.5),
        part(0.95),
        late.len() / SECONDS,
        gaps.count(),
        frozen.as_secs_f64(),
        room.join(", "),
    )
}

fn main() {
    let millis = Duration::from_millis;
    let home = Weather::HOME;
    let wifi = Weather { room: 60_000_000, delay: millis(3), jitter: millis(5), loss: 0.01, burst: 3., ..home };
    let far = Weather { room: 10_000_000, delay: millis(25), jitter: millis(3), loss: 0.005, burst: 2., ..home };
    let phone =
        Weather { room: 2_000_000, delay: millis(40), jitter: millis(12), loss: 0.03, burst: 3., queue: millis(300) };
    let awful =
        Weather { room: 400_000, delay: millis(60), jitter: millis(20), loss: 0.15, burst: 4., queue: millis(500) };
    let calls = [
        ("At home, with a cable or good Wi-Fi", home, true),
        ("At home, with bad Wi-Fi", wifi, true),
        ("Between homes, 10 Mbit/s", far, false),
        ("A phone on the move, 2 Mbit/s, 3 % lost", phone, false),
        ("Awful, 400 kbit/s, 15 % lost", awful, false),
    ];
    let calls = calls.map(|(name, weather, near)| std::thread::spawn(move || call(name, weather, near, 20_000_000)));
    for call in calls {
        println!("{}", call.join().expect("a call goes through"));
    }
}
