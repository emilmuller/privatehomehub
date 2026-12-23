//! Two devices in a call, over pretend networks.

use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use hub_call::{
    budget::{Showing, Split},
    keys::{CallKey, Kind, new_part},
    pretend::{Network, Packet, Weather},
    talk::{Event, Picture, Talk},
    voice::Hearing,
};
use hub_sound::Frame;

struct Pair {
    now: Instant,
    talks: [Talk; 2],
    networks: [Network; 2],
    connected: [bool; 2],
    pictures: Vec<Picture>,
    whole: bool,
    split: Option<Split>,
}

impl Pair {
    fn new(weather: Weather, keys: [CallKey; 2]) -> Self {
        let now = Instant::now();
        // Devices in one network begin with a better guess.
        let is_far = weather.delay > Weather::HOME.delay;
        let places: [SocketAddr; 2] = [([10, 0, 0, 1], 4000).into(), ([10, u8::from(is_far), 0, 2], 4000).into()];
        let parts = [new_part(), new_part()];
        let [one, other] = keys;
        let mut talks = [
            Talk::new(now, parts[0], one, &places[..1], true).unwrap(),
            Talk::new(now, parts[1], other, &places[1..], false).unwrap(),
        ];
        let terms = talks.each_mut().map(Talk::terms);
        for n in 0..2 {
            talks[n].agree(&terms[1 - n], parts[1 - n]).unwrap();
        }
        let networks = [Network::new(weather, fastrand::u64(..)), Network::new(weather, fastrand::u64(..))];
        Self { now, talks, networks, connected: [false; 2], pictures: Vec::new(), whole: true, split: None }
    }

    /// Everything that happens in 10 ms. Returns what the second one hears.
    fn pass(&mut self, say: &Frame) -> Frame {
        self.talks[0].say(self.now, say).unwrap();
        self.talks[1].say(self.now, &[0.; 480]).unwrap();
        for _ in 0..10 {
            self.now += Duration::from_millis(1);
            for n in 0..2 {
                while let Some(Packet { from, to, data }) = self.networks[1 - n].receive(self.now) {
                    self.talks[n].arrived(self.now, from, to, &data).unwrap();
                }
                self.talks[n].tick(self.now).unwrap();
                self.steps(n);
            }
        }
        _ = self.talks[0].hear();
        self.talks[1].hear()
    }

    fn steps(&mut self, n: usize) {
        loop {
            match self.talks[n].step(self.now).unwrap() {
                Event::Wait(_) => return,
                Event::Transmit { from, to, data } => self.networks[n].send(self.now, Packet { from, to, data }),
                Event::Connected => self.connected[n] = true,
                Event::Interrupted => self.connected[n] = false,
                Event::Picture(_, _, picture) => self.pictures.push(picture),
                Event::WholeWanted(_) => self.whole = true,
                Event::Split(split) if n == 0 => self.split = Some(split),
                Event::Split(_) | Event::Seats => {}
            }
        }
    }

    fn connect(&mut self) {
        let mut waited = 0;
        while self.connected != [true; 2] {
            self.pass(&[0.; 480]);
            waited += 10;
            assert!(waited < 5_000, "still not connected");
        }
        println!("Connected after {waited} ms");
    }
}

fn hum(piece: usize) -> Frame {
    std::array::from_fn(|n| ((piece * 480 + n) as f32 * 220. / 48_000. * std::f32::consts::TAU).sin() * 0.2)
}

fn power(sound: &[f32]) -> f32 {
    sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32
}

fn key(epoch: u64) -> CallKey {
    CallKey::new(epoch, [epoch as u8; 32])
}

#[test]
fn people_hear_and_see_each_other_at_home() {
    let mut pair = Pair::new(Weather::HOME, [key(1), key(1)]);
    pair.connect();
    pair.talks[0].show(Showing { camera: 10_000_000, screen: 0 });
    let (start, mut heard, mut sent) = (pair.now, Vec::new(), Vec::new());
    for piece in 0..500 {
        if pair.talks[0].has_room(pair.now, Kind::Camera) {
            let back = u8::from(!std::mem::take(&mut pair.whole));
            let size = pair.talks[0].split().camera / 8 / 100;
            let picture = Picture { at: pair.now - start, back, data: vec![piece as u8; size as usize] };
            pair.talks[0].picture(pair.now, Kind::Camera, &picture).unwrap();
            sent.push(picture);
        }
        heard.extend(pair.pass(&hum(piece)));
        let camera = pair.talks[0].split().camera;
        assert!(piece < 50 || camera > 8_000_000, "{camera} after {piece}0 ms");
    }
    assert!((0.7..1.2).contains(&(power(&heard[48_000..]) / 0.02)), "{}", power(&heard[48_000..]));
    let seen = |two: (&Picture, &Picture)| two.0.data == two.1.data && two.0.at.abs_diff(two.1.at).as_millis() == 0;
    assert!(sent.len() > 440 && pair.pictures.len() >= sent.len() - 2, "{} of {}", pair.pictures.len(), sent.len());
    assert!(sent.iter().zip(&pair.pictures).all(seen));
}

#[test]
fn a_call_goes_on_when_the_key_changes() {
    let mut pair = Pair::new(Weather::HOME, [key(1), key(1)]);
    pair.connect();
    let mut heard = Vec::new();
    for piece in 0..700 {
        // The other side learns about it a moment later.
        for (n, at) in [(0, 200), (1, 260)] {
            if piece == at {
                let now = pair.now;
                pair.talks[n].renew(now, key(2));
            }
        }
        heard.extend(pair.pass(&hum(piece)));
    }
    for second in 1..7 {
        assert!(power(&heard[second * 48_000..(second + 1) * 48_000]) > 0.015, "quiet after {second} s");
    }
}

#[test]
fn nobody_without_the_key_hears_anything() {
    let mut pair = Pair::new(Weather::HOME, [key(1), key(2)]);
    pair.connect();
    let heard: Vec<f32> = (0..100).flat_map(|piece| pair.pass(&hum(piece))).collect();
    assert!(power(&heard) < 1e-6);
}

#[test]
fn a_line_that_breaks_is_noticed_at_once_and_comes_back() {
    let mut pair = Pair::new(Weather::HOME, [key(1), key(1)]);
    pair.connect();
    (0..100).for_each(|piece| _ = pair.pass(&hum(piece)));
    for network in &mut pair.networks {
        network.weather.loss = 1.;
    }
    let (start, mut waited) = (pair.now, 0);
    while pair.connected != [false; 2] {
        pair.pass(&hum(waited));
        waited += 1;
        assert!(waited < 300, "nobody notices");
    }
    println!("Noticed after {:?}", pair.now - start);
    pair.networks.iter_mut().for_each(|network| network.weather = Weather::HOME);
    (0..100).for_each(|piece| _ = pair.pass(&hum(piece)));
    assert_eq!(pair.connected, [true; 2]);
}

/// How much the camera gets every quarter of a second, in kbit/s, and how the voice arrives.
fn begins(weather: Weather) -> (Vec<u32>, Hearing) {
    let mut pair = Pair::new(weather, [key(1), key(1)]);
    pair.connect();
    pair.talks[0].show(Showing { camera: 10_000_000, screen: 0 });
    let start = pair.now;
    let mut gets = Vec::new();
    for piece in 0..800 {
        if pair.talks[0].has_room(pair.now, Kind::Camera) {
            let back = u8::from(!std::mem::take(&mut pair.whole));
            let size = pair.talks[0].split().camera / 8 / 100;
            let picture = Picture { at: pair.now - start, back, data: vec![piece as u8; size as usize] };
            pair.talks[0].picture(pair.now, Kind::Camera, &picture).unwrap();
        }
        pair.pass(&hum(piece));
        if piece % 25 == 24 {
            gets.push(pair.talks[0].split().camera / 1000);
        }
    }
    (gets, pair.talks[1].hearing(0))
}

#[test]
fn finds_out_soon_how_good_a_picture_can_be() {
    let far = |room| Weather {
        room,
        delay: Duration::from_millis(20),
        jitter: Duration::from_millis(3),
        loss: 0.002,
        burst: 2.,
        ..Weather::HOME
    };
    for (room, least) in
        [(50_000_000, 2_000), (20_000_000, 2_000), (5_000_000, 1_500), (1_500_000, 600), (500_000, 100)]
    {
        let (gets, hears) = begins(far(room));
        println!("{} kbit/s: {gets:?}, {hears:?}", room / 1000);
        assert!(gets[8..].iter().all(|gets| *gets > least && u64::from(*gets) < room / 800), "{gets:?}");
        assert!(hears.made_up < 0.1, "{hears:?}");
    }
}
