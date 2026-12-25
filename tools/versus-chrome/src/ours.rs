//! A call of ours. Time is only pretended, except for how long it takes to compress and to open a picture.

use std::{
    collections::VecDeque,
    net::SocketAddr,
    path::Path,
    time::{Duration, Instant},
};

use hub_call::{
    budget::Showing,
    keys::{CallKey, Kind, new_part},
    pretend::{Network, Packet, Weather},
    talk::{Event, Picture, Talk},
};
use hub_sound::Frame;
use hub_video::{Coding, Shape};

use crate::{
    av1::{Maker, Opener},
    film::{Film, HEIGHT, PACE, Seen, WIDTH, shrink},
    sizing::Sizing,
    weather::{self, Forecast},
};

const SECONDS: u32 = 40;
const FILM: Shape = Shape { width: WIDTH, height: HEIGHT, pace: PACE };
/// As in the engine: when sound waits for longer than this, pictures wait for it.
const TOGETHER: Duration = Duration::from_millis(70);

struct Side {
    talk: Talk,
    network: Network,
    until: Instant,
    connected: bool,
}

/// What the thread that compresses does.
struct Camera {
    film: Film,
    maker: Option<Maker>,
    sizing: Sizing,
    whole: bool,
    /// Whether nothing builds on the last one.
    loose: bool,
    busy: Instant,
    next: Instant,
    ready: VecDeque<(Instant, Picture)>,
}

impl Camera {
    fn film(&mut self, n: u32, began: Instant, talk: &mut Talk) {
        let now = began + Duration::from_secs(1) * n / PACE;
        let bits = talk.split().camera;
        let room = talk.has_room(now, Kind::Camera);
        if bits == 0 || !room || now < self.next || now < self.busy {
            if bits == 0 || !room || now < self.busy {
                let why = if bits == 0 {
                    "no bits"
                } else if !room {
                    "no room"
                } else {
                    "busy"
                };
                println!(
                    "{:.2} s: picture {n} is left out, {why} ({} kbit/s)",
                    (now - began).as_secs_f64(),
                    bits / 1000
                );
            }
            return;
        }
        let shape = self.sizing.choose(now, FILM, 0, Coding::Av1, bits);
        let work = Instant::now();
        let mut small = shrink(self.film.picture(n as usize), shape.width, shape.height);
        let is_same = |maker: &Maker| (maker.width, maker.height) == (shape.width, shape.height);
        let whole = std::mem::take(&mut self.whole) || !self.maker.as_ref().is_some_and(is_same);
        if !self.maker.as_ref().is_some_and(is_same) {
            self.maker = Some(Maker::new(shape.width, shape.height, bits));
        }
        let maker = self.maker.as_mut().expect("it was just made");
        maker.tune(bits);
        self.next = now + Duration::from_secs(1) / shape.pace * 3 / 4;
        let back = match (whole, self.loose) {
            (true, _) => 0,
            (false, true) => 2,
            (false, false) => 1,
        };
        self.loose = !whole && !self.loose;
        let mut data = maker.make(&mut small, shape.pace, whole, self.loose);
        data.extend(n.to_le_bytes());
        self.busy = now + work.elapsed();
        println!(
            "{:.2} s: picture {n}, {}p{}, {} kbit/s, {} bytes{}",
            (now - began).as_secs_f64(),
            shape.height,
            shape.pace,
            bits / 1000,
            data.len(),
            if whole {
                ", whole"
            } else if self.loose {
                ", loose"
            } else {
                ""
            }
        );
        self.ready.push_back((self.busy, Picture { at: now - talk.joined(), back, data }));
    }
}

fn speech(path: &Path) -> Vec<Frame> {
    let mut file = hound::WavReader::open(path).expect("there is a recording");
    let sound: Vec<f32> = file.samples::<i16>().map(|x| f32::from(x.expect("it is whole")) / 32768.).collect();
    sound.as_chunks().0.to_vec()
}

pub fn call(forecast: Forecast, film: &Path, said: &Path, results: &Path) {
    // Another number is another network that is as bad.
    let chance: u64 = std::env::var("CHANCE").map_or(1, |chance| chance.parse().expect("a number"));
    let start = Instant::now();
    let first = weather::at(forecast, Duration::ZERO);
    // People in one home have addresses of one network.
    let near = first.delay < Duration::from_millis(10);
    let places: [SocketAddr; 2] = [([10, 0, 0, 1], 4000).into(), ([10, 0, u8::from(!near), 2], 4000).into()];
    let (parts, key) = ([new_part(), new_part()], CallKey::new(1, [7; 32]));
    let mut sides = [0, 1].map(|n| {
        let mut talk = Talk::new(start, parts[n], key.clone(), &places[n..=n], n == 0).unwrap();
        let camera = if n == 0 { FILM.enough(Coding::Av1) } else { 0 };
        talk.show(Showing { camera, ..Showing::default() });
        Side { talk, network: Network::new(first, chance + n as u64), until: start, connected: false }
    });
    let mut camera = Camera {
        film: Film::open(film),
        maker: None,
        sizing: Sizing::default(),
        whole: true,
        loose: false,
        busy: start,
        next: start,
        ready: VecDeque::new(),
    };
    let speech = speech(said);
    let (mut opener, mut open, mut newest) = (Opener::new(), false, 0);
    let mut last = 0.;
    let mut opened = start;
    let mut seen = Seen::new(&results.join("pictures"));
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut heard =
        hound::WavWriter::create(results.join("sound.wav"), spec).expect("there is a place for the results");

    let terms = [0, 1].map(|n| sides[n].talk.terms());
    for (n, side) in sides.iter_mut().enumerate() {
        side.talk.agree(&terms[1 - n], parts[1 - n]).unwrap();
        side.talk.tick(start).unwrap();
    }
    // Both begin to talk as soon as they are connected.
    let mut began: Option<Instant> = None;
    let (mut pieces, mut filmed, mut now) = (0, 0, start);
    while began.is_none_or(|began| now < began + Duration::from_secs(SECONDS.into())) {
        for n in 0..2 {
            loop {
                match sides[n].talk.step(now).unwrap() {
                    Event::Wait(until) => break sides[n].until = until,
                    Event::Transmit { from, to, data } => sides[n].network.send(now, Packet { from, to, data }),
                    Event::Connected => sides[n].connected = true,
                    Event::WholeWanted(_) => {
                        println!("{:.2} s: a whole picture is wanted", (now - began.unwrap_or(now)).as_secs_f64());
                        camera.whole = true;
                    }
                    Event::Picture(seat, kind, Picture { at: _, back, mut data }) => {
                        let waits = Duration::from_millis(sides[n].talk.hearing(seat).waits.into());
                        let due = (now + waits.saturating_sub(TOGETHER)).max(opened);
                        let number = data.split_off(data.len() - 4);
                        let number = u32::from_le_bytes(number.try_into().expect("four bytes"));
                        let work = Instant::now();
                        open |= back == 0;
                        let picture = if open { opener.open(&data) } else { None };
                        opened = due + work.elapsed();
                        let Some((width, height, picture)) = picture else {
                            println!("a picture does not open");
                            (open, opener) = (false, Opener::new());
                            sides[n].talk.broken(seat, kind);
                            continue;
                        };
                        assert!(number >= newest, "pictures come in order");
                        newest = number;
                        let ms = (opened - began.expect("nobody films before")).as_secs_f64() * 1000.;
                        if ms > last + 150. {
                            println!("{:.2} s: nothing to see for {:.0} ms until {number}", ms / 1000., ms - last);
                        }
                        last = ms;
                        seen.add(number, f64::from(number) * 1000. / f64::from(PACE), ms, width, height, &picture);
                    }
                    Event::Split(split) if n == 0 => {
                        let since = (now - began.unwrap_or(now)).as_secs_f64();
                        println!("{since:.2} s: {} kbit/s for pictures, {:?}", split.camera / 1000, split.voice);
                    }
                    Event::Split(_) | Event::Seats => {}
                    Event::Interrupted => println!("the line broke"),
                }
            }
        }
        if began.is_none() && sides.iter().all(|side| side.connected) {
            println!("connected after {} ms", (now - start).as_millis());
            began = Some(now);
        }
        let mut next = sides.iter().flat_map(|side| [Some(side.until), side.network.next()]).flatten().min().unwrap();
        if let Some(began) = began {
            let mine = [
                Some(began + Duration::from_millis(10) * pieces),
                Some(began + Duration::from_secs(1) * filmed / PACE),
                camera.ready.front().map(|(at, _)| *at),
            ];
            next = next.min(mine.into_iter().flatten().min().unwrap());
        }
        now = next.max(now);
        let weather: Weather = weather::at(forecast, began.map_or(Duration::ZERO, |began| now - began));
        for n in 0..2 {
            sides[n].network.weather = weather;
            while let Some(packet) = sides[1 - n].network.receive(now) {
                sides[n].talk.arrived(now, packet.from, packet.to, &packet.data).unwrap();
            }
        }
        if let Some(began) = began {
            if now >= began + Duration::from_millis(10) * pieces {
                let said = &speech[pieces as usize % speech.len()];
                sides[0].talk.say(now, said).unwrap();
                sides[1].talk.say(now, &speech[(pieces as usize + speech.len() / 2) % speech.len()]).unwrap();
                _ = sides[0].talk.hear();
                for (said, heard_now) in said.iter().zip(sides[1].talk.hear()) {
                    for x in [*said, heard_now] {
                        heard.write_sample((x.clamp(-1., 1.) * 32767.) as i16).unwrap();
                    }
                }
                pieces += 1;
            }
            if now >= began + Duration::from_secs(1) * filmed / PACE {
                camera.film(filmed, began, &mut sides[0].talk);
                filmed += 1;
            }
            while let Some((_, picture)) = camera.ready.pop_front_if(|(at, _)| *at <= now) {
                sides[0].talk.picture(now, Kind::Camera, &picture).unwrap();
            }
        }
        for side in &mut sides {
            if side.until <= now {
                side.talk.tick(now).unwrap();
            }
        }
    }
    heard.finalize().unwrap();
}
