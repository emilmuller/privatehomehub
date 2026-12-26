//! The hub in the middle of a group.
//!
//! Every device sends what it says and shows once, and the hub passes it on to the others. It cannot open any of it, so
//! it never compresses anything again. That keeps it fast on a small computer, and leaves it three ways to make
//! something fit through a line that is too narrow:
//!
//! - the small picture of a camera instead of the large one,
//! - only every second picture, because nothing builds on the ones in between,
//! - no picture. The voices always come first.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    net::SocketAddr,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    Kind, Part, Result,
    browser::{Browser, Offer, Places},
    end::End,
    line::{Lane, Line, Step, Terms},
    pieces::{Missing, PIECE, Piece},
};

/// More devices than this do not fit into a call.
pub const MOST: usize = 16;

/// Whoever is not heard of for this long is gone, for example because their computer was switched off.
const GONE: Duration = Duration::from_secs(20);
/// After this long the others hear that something is wrong. Everybody sends their voice all the time, also in silence.
const QUIET: Duration = Duration::from_millis(2500);
/// How long the hub remembers pictures, in case somebody misses a piece.
const KEPT: Duration = Duration::from_millis(1500);
/// How often everybody is told how things are. What is said gets lost sometimes, so it is said again.
const OFTEN: Duration = Duration::from_millis(500);
/// Between two requests for a whole picture from the same camera. One helps everybody who needs one.
const PATIENCE: Duration = Duration::from_millis(250);
/// Pictures that wait longer than this for their turn to leave are too many.
const QUEUE: Duration = Duration::from_millis(120);
/// A screen may be later than a face before it is left out.
const LONG_QUEUE: Duration = Duration::from_millis(300);
/// A whole picture is much larger than the others, so those after it wait as long as it takes to leave, but no longer than
/// this. Afterwards they catch up within a moment.
const LARGEST: Duration = Duration::from_millis(500);
const CATCHES_UP: Duration = Duration::from_millis(500);
/// How long something has to fit before a better picture is tried again.
const SETTLED: Duration = Duration::from_secs(2);
/// The same for a screen. There is no smaller picture of it, and nobody wants to look at one that stands still.
const BREATH: Duration = Duration::from_millis(300);
/// How long a device counts as new, and what it is likely to need by then.
const BEGINNING: Duration = Duration::from_secs(5);
const EXPECTED_NEAR: u32 = 30_000_000;
/// Nobody can read a screen with less than this, so it does not get smaller because of anybody.
const SCREEN_LEAST: u32 = 800_000;
/// What a camera is likely to need as long as nobody measured it, in both sizes.
const LARGE_NEEDS: u32 = 6_000_000;
const SMALL_NEEDS: u32 = 180_000;
/// With less than this, a camera shows nothing that anybody wants to look at.
pub const PICTURE_LEAST: u32 = 60_000;
/// Looking for more than this would fill a slow line for a moment.
const EXPECTED_FAR: u32 = 8_000_000;
/// What a voice needs as long as nobody measured it, with everything around it.
const VOICE: u32 = 110_000;
/// What is around each packet of a voice: addresses and seals.
const AROUND: usize = 60;

/// What a line needs besides voices and pictures: reports on what arrived, and what the hub and a device say.
pub const REPORTS: u32 = 16_000;

/// What a device tells the hub.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wish {
    /// How high the camera of each seat is drawn, in pixels. Those that are not in it are not needed.
    pub cameras: Vec<(u16, u32)>,
    /// The seats whose screens are drawn.
    pub screens: Vec<u16>,
}

/// What the hub tells a device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    /// Who else is there.
    pub seats: Vec<(u16, Part)>,
    /// Those of them who lost their connection, but may come back in a moment.
    pub lost: Vec<u16>,
    /// How high the camera of this device is drawn where it is the largest. Zero if nobody needs the large picture.
    pub height: u32,
    /// How many bits a second somebody can take of this camera, and everybody of this screen.
    pub camera: u32,
    pub screen: u32,
    /// How many everybody can take of the small picture of this camera.
    #[serde(default)]
    pub small: u32,
    /// How much whoever has the worst line can take of each voice, with everything around it, in bits a second.
    #[serde(default)]
    pub voice: u32,
    /// The share that gets lost on the way to whoever has the worst line, from 0 to 1.
    pub loss: f32,
    /// Somebody did not get much of what was said a moment ago.
    #[serde(default)]
    pub jammed: bool,
}

/// What to do because of something.
#[derive(Debug)]
pub enum Task {
    Wait(Instant),
    Transmit {
        from: SocketAddr,
        to: SocketAddr,
        data: Vec<u8>,
    },
    /// Somebody's line is dead, or they said nothing for too long.
    Gone {
        seat: u16,
    },
}

/// The pictures of one camera or screen, on their way through the hub.
#[derive(Default)]
struct Stream {
    /// The newest pieces, by picture and piece.
    kept: VecDeque<(Instant, u16, u16, u32, Vec<u8>)>,
    asked: Option<Instant>,
    /// Pieces that somebody missed and the hub does not have either, and when it asked for them.
    missing: HashMap<Missing, Instant>,
    /// Whether nothing builds on every second picture.
    has_layers: bool,
    flow: Flow,
    /// The same without the pictures that nothing builds on.
    base: Flow,
}

/// Numbers of pictures begin again at zero after 65,536.
fn is_later(one: u16, other: u16) -> bool {
    one != other && one.wrapping_sub(other) < 0x8000
}

/// How many bits a second go through.
#[derive(Default)]
struct Flow {
    since: Option<Instant>,
    bits: u32,
    rate: u32,
}

impl Flow {
    fn add(&mut self, now: Instant, bytes: usize) {
        let since = *self.since.get_or_insert(now);
        self.bits += bytes as u32 * 8;
        let took = now - since;
        if took >= Duration::from_millis(500) {
            let rate = (f64::from(self.bits) / took.as_secs_f64()) as u32;
            // Rises at once, because too little room makes everybody late.
            self.rate = if rate > self.rate { rate } else { (self.rate * 3 + rate) / 4 };
            (self.since, self.bits) = (Some(now), 0);
        }
    }

    /// Zero if nothing came for a while, and `unknown` in the first moment.
    fn rate(&self, now: Instant, unknown: u32) -> u32 {
        match self.since {
            Some(since) if now < since + Duration::from_secs(2) => {
                if self.rate == 0 {
                    unknown
                } else {
                    self.rate
                }
            }
            _ => 0,
        }
    }
}

/// How much of somebody's camera or screen a device gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Share {
    #[default]
    Nothing,
    Small,
    /// The large picture, but only every second one.
    Half,
    All,
}

/// What one device gets of one other.
#[derive(Default)]
struct Getting {
    camera: Share,
    /// When it last got less than it wanted, because there was no room.
    narrow: Option<Instant>,
    /// Whether the small picture needs so much less than the large one that it helps then.
    has_smaller: bool,
    /// Until when a whole picture may hold up others, and for how long.
    whole: Option<(Instant, Duration)>,
    screen: Share,
    /// The same for the screen.
    screen_narrow: Option<Instant>,
    /// Since when there is no room for what their screen plays.
    silent: Option<Instant>,
    passing: HashMap<Kind, Passing>,
}

/// What a device gets of one stream at the moment.
#[derive(Clone, Copy)]
struct Passing {
    /// The newest picture, and whether it goes on to the device. A change waits for the next one.
    picture: u16,
    passes: bool,
    /// The first one since the device gets this stream. It never misses what was before. `None` while it does not.
    first: Option<u16>,
}

struct Seat {
    joined: Instant,
    line: End,
    part: Part,
    connected: bool,
    heard: Instant,
    until: Instant,
    room: u32,
    loss: f32,
    /// More was sent than fits a moment ago.
    jammed: bool,
    /// Nobody needs what was sent before this moment anymore.
    fresh: Instant,
    wish: Wish,
    streams: BTreeMap<Kind, Stream>,
    getting: BTreeMap<u16, Getting>,
    told: (Instant, Notice),
    /// Something in the next notice cannot wait.
    is_news: bool,
    words: u32,
}

/// One call of a group.
pub struct Relay {
    seats: BTreeMap<u16, Seat>,
    next: u16,
    begun: Instant,
}

impl Relay {
    pub fn new(now: Instant) -> Self {
        Self { seats: BTreeMap::new(), next: 1, begun: now }
    }

    pub fn is_empty(&self) -> bool {
        self.seats.is_empty()
    }

    pub fn begun(&self) -> Instant {
        self.begun
    }

    pub fn len(&self) -> usize {
        self.seats.len()
    }

    /// Somebody comes in. Returns their seat and how they reach the hub, or `None` if there is no room.
    pub fn join(
        &mut self,
        now: Instant,
        part: Part,
        theirs: &Terms,
        places: &[SocketAddr],
    ) -> Result<Option<(u16, Terms)>> {
        if self.seats.len() >= MOST {
            return Ok(None);
        }
        let seat = self.next;
        self.next += 1;
        let mut line = Line::new(now, places, false);
        for kind in Kind::ALL {
            Line::lanes(0, kind).for_each(|lane| line.expect(lane));
        }
        Line::lanes(0, Kind::Word).for_each(|lane| line.open(lane));
        self.seats.keys().for_each(|other| Line::lanes_of(*other).for_each(|lane| line.open(lane)));
        let terms = line.terms();
        line.agree(theirs)?;
        line.tick(now)?;
        self.sit(now, seat, part, End::App(Box::new(line)));
        Ok(Some((seat, terms)))
    }

    /// The same for a guest, whose browser wants SDP. Returns their seat and the answer.
    pub fn join_browser(
        &mut self,
        now: Instant,
        part: Part,
        offer: &Offer,
        places: &Places,
    ) -> Result<Option<(u16, String)>> {
        if self.seats.len() >= MOST {
            return Ok(None);
        }
        let (mut browser, answer) = Browser::new(now, places, offer)?;
        let seat = self.next;
        self.next += 1;
        self.seats.keys().for_each(|other| Line::lanes_of(*other).for_each(|lane| browser.open(lane)));
        browser.tick(now)?;
        self.sit(now, seat, part, End::Browser(Box::new(browser)));
        Ok(Some((seat, answer)))
    }

    fn sit(&mut self, now: Instant, seat: u16, part: Part, line: End) {
        self.seats.values_mut().for_each(|sits| sits.open(seat));
        let getting = self.seats.keys().map(|other| (*other, Getting::default())).collect();
        let sits = Seat {
            joined: now,
            line,
            part,
            connected: false,
            heard: now,
            until: now,
            room: 0,
            loss: 0.,
            jammed: false,
            fresh: now,
            wish: Wish::default(),
            streams: BTreeMap::new(),
            getting,
            told: (now, Notice { small: SMALL_NEEDS, ..Notice::default() }),
            is_news: true,
            words: 0,
        };
        self.seats.insert(seat, sits);
        self.tell_soon(now);
        self.share(now);
    }

    pub fn leave(&mut self, now: Instant, seat: u16) {
        if self.seats.remove(&seat).is_some() {
            for sits in self.seats.values_mut() {
                sits.getting.remove(&seat);
                sits.line.close(seat);
            }
            self.tell_soon(now);
            self.share(now);
        }
    }

    /// Whether a packet is for somebody in this call, and if so, takes it.
    pub fn arrived(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> bool {
        let Some(sits) = self.seats.values_mut().find(|sits| sits.line.is_for(now, from, to, data)) else {
            return false;
        };
        sits.heard = now;
        if let Err(error) = sits.line.arrived(now, from, to, data) {
            tracing::debug!("A line of a call broke: {error}");
        }
        sits.until = now;
        true
    }

    /// What to do next. Has to be asked again until it says [`Task::Wait`].
    pub fn step(&mut self, now: Instant) -> Task {
        loop {
            let Some(seat) = self.seats.iter().find(|(_, sits)| sits.until <= now).map(|(seat, _)| *seat) else {
                let until = self.seats.values().map(|sits| sits.until).min();
                return Task::Wait(until.unwrap_or(now + GONE));
            };
            let Some(sits) = self.seats.get_mut(&seat) else { continue };
            if now >= sits.heard + GONE {
                return Task::Gone { seat };
            }
            let step = match sits.line.step() {
                Ok(step) => step,
                Err(error) => {
                    tracing::debug!("A line of a call broke: {error}");
                    return Task::Gone { seat };
                }
            };
            match step {
                Step::Wait(until) if until <= now => {
                    if let Err(error) = sits.line.tick(now) {
                        tracing::debug!("A line of a call broke: {error}");
                        return Task::Gone { seat };
                    }
                }
                Step::Wait(until) => {
                    sits.until = until.min(sits.told.0 + OFTEN).max(now + Duration::from_micros(100));
                    if now >= sits.told.0 + OFTEN || sits.is_news && sits.connected {
                        self.share(now);
                        self.tell(now, seat);
                    }
                }
                Step::Transmit { from, to, data } => return Task::Transmit { from, to, data },
                Step::Connected => {
                    sits.connected = true;
                    self.tell(now, seat);
                }
                Step::Interrupted => sits.connected = false,
                Step::Room(bits) => {
                    let is_less = bits < sits.room / 10 * 9;
                    sits.room = bits;
                    let voice = sits.for_voice();
                    let most = self.for_pictures(seat, now);
                    self.share(now);
                    // Whoever sends more than fits now should not have to wait until they are told.
                    let is_too_much = |other: &Seat| {
                        let told = &other.told.1;
                        is_less && (told.camera.max(told.screen) > most || told.voice > voice)
                    };
                    for (_, other) in self.seats.iter_mut().filter(|(other, _)| **other != seat) {
                        if is_too_much(other) {
                            (other.is_news, other.until) = (true, now);
                        }
                    }
                }
                Step::Health(health) => {
                    if health.jammed && !sits.jammed {
                        // Most of it got lost. Sending all of that again would keep the line full for long.
                        sits.fresh = now;
                    }
                    (sits.loss, sits.jammed) = (health.loss.max(sits.loss * 0.9), health.jammed);
                }
                Step::Arrived { lane, time, data } => self.pass(now, seat, lane, time, data),
                Step::Wanted(lane, missing) => self.send_again(now, seat, lane, missing),
                // What a device does not get at the moment is of no use to it.
                Step::WholeWanted(lane) if sits.gets(lane) => self.ask_for_whole(now, lane.whose, lane.kind),
                Step::WholeWanted(_) => {}
            }
        }
    }

    /// Somebody said or showed something.
    fn pass(&mut self, now: Instant, seat: u16, lane: Lane, time: u32, data: Vec<u8>) {
        let kind = lane.kind;
        if kind == Kind::Word {
            let Ok(wish) = serde_json::from_slice(&data) else { return };
            if let Some(sits) = self.seats.get_mut(&seat)
                && sits.wish != wish
            {
                sits.wish = wish;
                self.share(now);
            }
            return;
        }
        let out = Lane { whose: seat, ..lane };
        if !kind.is_picture() {
            if let Some(sits) = self.seats.get_mut(&seat) {
                sits.streams.entry(kind).or_default().flow.add(now, data.len() + AROUND);
            }
            for (_, other) in self.seats.iter_mut().filter(|(other, _)| **other != seat) {
                let is_silent = other.getting.get(&seat).is_some_and(|getting| getting.silent.is_some());
                if kind == Kind::Voice || !is_silent {
                    other.send(now, out, time, true, data.clone());
                }
            }
            return;
        }
        let Some(piece) = Piece::read(&data) else { return };
        let Some(sits) = self.seats.get_mut(&seat) else { return };
        let stream = sits.streams.entry(kind).or_default();
        if !stream.keep(now, kind, &piece, time, &data) {
            return;
        }
        // The one that was asked for again goes to those who miss it, and to all others who did not get it either.
        let spare = stream.has_layers && piece.back == 1;
        let mut begins = false;
        for (_, other) in self.seats.iter_mut().filter(|(other, _)| **other != seat) {
            begins |= other.is_behind(now, out, &piece) && other.gives_up(now, out);
            if other.getting.entry(seat).or_default().wants(kind, &piece, spare) {
                other.send(now, out, time, piece.is_last(), data.clone());
            }
        }
        if begins {
            self.ask_for_whole(now, seat, Kind::Small);
        }
    }

    /// Somebody misses pieces of a picture. Usually the hub still has them.
    fn send_again(&mut self, now: Instant, seat: u16, lane: Lane, missing: Vec<Missing>) {
        let Lane { whose, kind, .. } = lane;
        let Some(fresh) = self.seats.get(&seat).map(|asks| asks.fresh) else { return };
        let mut found = Vec::new();
        let mut unknown = Vec::new();
        let Some(stream) = self.seats.get_mut(&whose).and_then(|sits| sits.streams.get_mut(&kind)) else { return };
        for one in missing {
            let before = found.len();
            found.extend(stream.again(one).filter(|(at, ..)| *at >= fresh));
            if found.len() == before && stream.missing.get(&one).is_none_or(|at| now >= *at + PATIENCE / 4) {
                stream.missing.insert(one, now);
                unknown.push(one);
            }
        }
        if let Some(asks) = self.seats.get_mut(&seat) {
            let passing = asks.getting.get(&whose).and_then(|getting| getting.passing.get(&kind)).copied();
            let first = passing.and_then(|passing| passing.first);
            found.retain(|(_, picture, ..)| first.is_some_and(|first| !is_later(first, *picture)));
            let pieces: Vec<_> = found.into_iter().map(|(_, _, time, data)| (time, data)).collect();
            if !pieces.is_empty() {
                asks.line.send_again(now, lane, pieces);
                asks.until = now;
            }
        }
        if let Some(sits) = self.seats.get_mut(&whose)
            && !unknown.is_empty()
        {
            sits.line.ask_for(Lane { whose: 0, kind, again: false }, &unknown);
            sits.until = now;
        }
    }

    fn ask_for_whole(&mut self, now: Instant, whose: u16, kind: Kind) {
        let Some(sits) = self.seats.get_mut(&whose) else { return };
        let stream = sits.streams.entry(kind).or_default();
        if stream.asked.is_none_or(|asked| now >= asked + PATIENCE) {
            stream.asked = Some(now);
            sits.line.ask_for_whole(Lane { whose: 0, kind, again: false });
            sits.until = now;
        }
    }

    /// Decides anew who gets what.
    fn share(&mut self, now: Instant) {
        let rates: BTreeMap<(u16, Kind), (u32, u32)> = self
            .seats
            .iter()
            .flat_map(|(seat, sits)| {
                let rate = move |(kind, stream): (&Kind, &Stream)| {
                    // Taking it for little would fill a slow line right away. No device sends more than it was told.
                    let unknown = match kind {
                        Kind::Small => sits.told.1.small,
                        Kind::Screen => LARGE_NEEDS.min(sits.told.1.screen),
                        _ => LARGE_NEEDS.min(sits.told.1.camera),
                    };
                    let base = if stream.has_layers { stream.base.rate(now, unknown / 2) } else { u32::MAX };
                    let rate = stream.flow.rate(now, unknown);
                    // Pictures come in bursts when a computer is busy. On average it is never more than the device was told.
                    // Whoever has too little room for them after all notices that they wait.
                    let rate = if *kind == Kind::Camera { rate.min(sits.told.1.camera) } else { rate };
                    ((*seat, *kind), (rate, base))
                };
                sits.streams.iter().map(rate)
            })
            .collect();
        self.share_sounds(now);
        let mut begins = Vec::new();
        let rooms: Vec<u32> = self.seats.keys().map(|seat| self.for_pictures(*seat, now)).collect();
        for ((&seat, sits), room) in self.seats.iter_mut().zip(rooms) {
            for (whose, kind) in sits.divide(now, room, &rates) {
                begins.push((whose, kind));
            }
            sits.line.want(sits.would_use(now, &rates));
            debug_assert!(!sits.getting.contains_key(&seat));
        }
        for (whose, kind) in begins {
            self.ask_for_whole(now, whose, kind);
        }
    }

    /// What is left on the way to a device once it can hear everybody.
    fn after_voices(&self, seat: u16, now: Instant) -> u32 {
        let others = self.seats.iter().filter(|(other, _)| **other != seat);
        let voices = others.map(|(_, sits)| sits.sounds(now, Kind::Voice).unwrap_or(VOICE)).sum();
        (self.seats.get(&seat).map_or(0, |sits| sits.room) / 10 * 9).saturating_sub(voices)
    }

    /// What is left for pictures, once it also hears what their screens play.
    fn for_pictures(&self, seat: u16, now: Instant) -> u32 {
        let is_heard = |(_, getting): &(&u16, &Getting)| getting.silent.is_none();
        let getting = self.seats.get(&seat).into_iter().flat_map(|sits| sits.getting.iter().filter(is_heard));
        let screens = getting.filter_map(|(whose, _)| self.seats.get(whose)?.sounds(now, Kind::ScreenSound)).sum();
        self.after_voices(seat, now).saturating_sub(screens)
    }

    /// Decides who hears what screens play. A film without its sound is worth little, so it comes before all pictures.
    fn share_sounds(&mut self, now: Instant) {
        let sounds: BTreeMap<u16, u32> =
            self.seats.iter().filter_map(|(seat, sits)| Some((*seat, sits.sounds(now, Kind::ScreenSound)?))).collect();
        let rooms: Vec<u32> = self.seats.keys().map(|seat| self.after_voices(*seat, now)).collect();
        for (sits, mut left) in self.seats.values_mut().zip(rooms) {
            for (whose, getting) in &mut sits.getting {
                let needs = sounds.get(whose).copied().unwrap_or_default();
                let fits = needs <= left
                    && getting.silent.is_none_or(|since| {
                        // Coming and going would be worse than nothing.
                        now >= since + SETTLED && needs + needs / 2 <= left
                    });
                getting.silent = if fits { None } else { getting.silent.or(Some(now)) };
                left -= if fits { needs } else { 0 };
            }
        }
    }

    /// Somebody came or went, which nobody should have to wait for.
    fn tell_soon(&mut self, now: Instant) {
        for sits in self.seats.values_mut() {
            (sits.is_news, sits.until) = (true, now);
        }
    }

    /// Tells a device who is there and how much of it anybody can use.
    fn tell(&mut self, now: Instant, seat: u16) {
        let others = self.seats.iter().filter(|(other, _)| **other != seat);
        let is_shared = |whose: &&u16| {
            let screen = self.seats.get(whose).and_then(|sits| sits.streams.get(&Kind::Screen));
            screen.is_some_and(|screen| screen.flow.rate(now, 1) > 0)
        };
        let mut notice = Notice { voice: u32::MAX, small: SMALL_NEEDS, ..Notice::default() };
        for (other, sits) in others {
            notice.seats.push((*other, sits.part));
            if now >= sits.heard + QUIET {
                notice.lost.push(*other);
            }
            notice.loss = notice.loss.max(sits.loss);
            notice.jammed |= sits.jammed;
            if sits.connected {
                notice.voice = notice.voice.min(sits.for_voice());
            }
            let for_pictures = self.for_pictures(*other, now);
            let wished = sits.wish.cameras.iter().find(|(whose, _)| *whose == seat).map_or(0, |(_, height)| *height);
            // Whoever looks at several people has less room for each.
            let large = sits.wish.cameras.iter().filter(|(_, height)| *height > SMALL).count();
            let screens = sits.wish.screens.iter().filter(is_shared).count();
            // A little is left over, or not all of them would fit whenever one is larger for a moment. But a picture that just
            // fits is better than none.
            let share = |room: u32, streams: usize| {
                let of_each = room / streams.max(1) as u32;
                (of_each / 5 * 4).max(of_each.min(PICTURE_LEAST))
            };
            let small = (sits.wish.cameras.len() - large) as u32 * SMALL_NEEDS;
            let room = |streams: usize| share(for_pictures.saturating_sub(small), streams);
            // There is only one small picture for all of them, so it has to fit for whoever has the worst line. Those who have
            // no room for any picture at all don't make it worse for the others.
            let of_each = share(for_pictures, sits.wish.cameras.len());
            if wished > 0 && of_each >= PICTURE_LEAST {
                notice.small = notice.small.min(of_each);
            }
            if wished > SMALL {
                notice.height = notice.height.max(wished);
                notice.camera = notice.camera.max(room(large + screens));
            }
            if sits.wish.screens.contains(&seat) {
                // There is only one size of a screen, and whoever cannot take it sees nothing at all. What stands still gets
                // sharp with few bits too, it only takes a moment longer.
                // It may begin at any moment. The camera of the same device makes room for it by itself.
                let with_it = large + screens + usize::from(!is_shared(&&seat));
                let room = room(with_it).max(SCREEN_LEAST);
                notice.screen = if notice.screen == 0 { room } else { notice.screen.min(room) };
            }
        }
        let Some(sits) = self.seats.get_mut(&seat) else { return };
        (sits.told, sits.is_news) = ((now, notice), false);
        if sits.connected {
            let words = serde_json::to_vec(&sits.told.1).expect("plain data");
            sits.words += 1;
            let time = sits.words;
            sits.send(now, Lane { whose: 0, kind: Kind::Word, again: false }, time, true, words);
        }
    }

    /// How many bits a second fit through to a device. For tests and measurements, like what follows.
    pub fn room(&self, seat: u16) -> u32 {
        self.seats.get(&seat).map_or(0, |sits| sits.room)
    }

    pub fn gets(&self, seat: u16, whose: u16) -> Option<Share> {
        self.seats.get(&seat)?.getting.get(&whose).map(|getting| getting.camera)
    }
}

/// The height of small pictures. Whoever draws somebody no larger does not need the large one.
pub const SMALL: u32 = 180;

impl Seat {
    fn open(&mut self, other: u16) {
        Line::lanes_of(other).for_each(|lane| self.line.open(lane));
        self.getting.insert(other, Getting::default());
    }

    fn send(&mut self, now: Instant, lane: Lane, time: u32, last: bool, data: Vec<u8>) {
        if self.connected {
            self.line.send(now, lane, time, last, data);
            self.until = now;
        }
    }

    /// Whether pictures wait here because there are more of them than fit through.
    fn is_behind(&mut self, now: Instant, lane: Lane, piece: &Piece) -> bool {
        if !self.gets(lane) || lane.kind == Kind::Small {
            return false;
        }
        let waits = self.line.waits(now, lane);
        let Some(getting) = self.getting.get_mut(&lane.whose).filter(|_| lane.kind == Kind::Camera) else {
            return waits > LONG_QUEUE;
        };
        if piece.back == 0 && piece.index == 0 {
            let bits = f64::from(piece.count) * PIECE as f64 * 8.;
            let takes = Duration::from_secs_f64(bits / f64::from(self.room.max(1))).min(LARGEST);
            getting.whole = Some((now + takes + CATCHES_UP, takes));
        }
        let whole = getting.whole.filter(|(until, _)| now < *until).map_or(Duration::ZERO, |(_, takes)| takes);
        waits > QUEUE + whole
    }

    /// Goes on with something smaller at once, or with nothing for a moment. What waits already is late enough. Returns
    /// whether that is the small picture of a camera.
    fn gives_up(&mut self, now: Instant, lane: Lane) -> bool {
        let Some(getting) = self.getting.get_mut(&lane.whose) else { return false };
        match lane.kind {
            Kind::Camera => {
                let less = if getting.has_smaller { Share::Small } else { Share::Nothing };
                (getting.camera, getting.narrow, getting.whole) = (less, Some(now), None);
            }
            _ => (getting.screen, getting.screen_narrow) = (Share::Nothing, Some(now)),
        }
        lane.kind == Kind::Camera && getting.has_smaller
    }

    fn gets(&self, lane: Lane) -> bool {
        self.getting.get(&lane.whose).is_some_and(|getting| getting.of(lane.kind) != Share::Nothing)
    }

    /// How much a sound from this device needs at the moment, in bits a second.
    fn sounds(&self, now: Instant, kind: Kind) -> Option<u32> {
        self.streams.get(&kind).map(|stream| stream.flow.rate(now, VOICE))
    }

    /// The most that each voice may need that this device hears.
    fn for_voice(&self) -> u32 {
        (self.room.saturating_sub(REPORTS) / self.getting.len().max(1) as u32).max(1)
    }

    /// Splits what is `left` for pictures between those that this device wants. Screens come first, because people read them,
    /// and then the faces that are drawn the largest. Returns streams that need a whole picture to begin with.
    fn divide(&mut self, now: Instant, mut left: u32, rates: &BTreeMap<(u16, Kind), (u32, u32)>) -> Vec<(u16, Kind)> {
        let rate = |whose, kind| rates.get(&(whose, kind)).copied().unwrap_or_default();
        let mut begins = Vec::new();
        let mut cameras = self.wish.cameras.clone();
        cameras.sort_by_key(|(_, height)| std::cmp::Reverse(*height));
        // Everybody is seen at least small before anybody is seen large.
        let small: u32 = cameras.iter().map(|(whose, _)| rate(*whose, Kind::Small).0).sum();
        let take = |left: &mut u32, needed: u32, before: bool, narrow: &mut Option<Instant>, rests| {
            // Something new needs a little more room than something that is there, so that it does not come and go.
            let settled = narrow.is_none_or(|at| now >= at + rests);
            let fits = needed <= *left && (before || settled && needed + needed / 5 <= *left);
            if fits {
                *left -= needed;
            } else if before {
                *narrow = Some(now);
            }
            fits
        };
        let wish = std::mem::take(&mut self.wish);
        for (whose, getting) in &mut self.getting {
            // A whole picture makes it look like more for a moment. Taking the screen away for that would only lead to the
            // next whole picture. If it really is too much, the pictures begin to wait, and that counts.
            let (all, base) = rate(*whose, Kind::Screen);
            let all = all / 4 * 3;
            let was = getting.screen;
            getting.screen = if !wish.screens.contains(whose) {
                Share::Nothing
            } else if take(&mut left, all, was == Share::All, &mut getting.screen_narrow, BREATH) {
                Share::All
            } else if base != u32::MAX && take(&mut left, base, was >= Share::Half, &mut getting.screen_narrow, BREATH)
            {
                Share::Half
            } else {
                Share::Nothing
            };
            if was == Share::Nothing && getting.screen != Share::Nothing {
                begins.push((*whose, Kind::Screen));
            }
        }
        let mut for_small = small.min(left);
        left -= for_small;
        for (whose, height) in cameras {
            let Some(getting) = self.getting.get_mut(&whose) else { continue };
            let was = getting.camera;
            let ((all, base), (little, _)) = (rate(whose, Kind::Camera), rate(whose, Kind::Small));
            // What the small one would have used is free for the large one.
            let its = little.min(for_small);
            (left, for_small) = (left + its, for_small - its);
            let wants_large = all > 0 && (height > SMALL || little == 0);
            // On a slow line both need about the same. Changing between them would only cost another whole picture, so it is
            // like a screen there.
            getting.has_smaller = little > 0 && little < all / 4 * 3;
            let rests = if getting.has_smaller { SETTLED } else { BREATH };
            let is_resting = |narrow: Option<Instant>| narrow.is_some_and(|at| now < at + BREATH);
            getting.camera = if wants_large && take(&mut left, all, was == Share::All, &mut getting.narrow, rests) {
                Share::All
            } else if wants_large
                && base != u32::MAX
                && take(&mut left, base, was >= Share::Half, &mut getting.narrow, rests)
            {
                Share::Half
            } else if wants_large && !getting.has_smaller && is_resting(getting.narrow) {
                Share::Nothing
            } else if little > 0 && little <= left {
                left -= little;
                Share::Small
            } else {
                Share::Nothing
            };
            let is_large = |share| share >= Share::Half;
            if getting.camera != Share::Nothing && (was == Share::Nothing || is_large(was) != is_large(getting.camera))
            {
                begins.push((whose, if is_large(getting.camera) { Kind::Camera } else { Kind::Small }));
            }
        }
        for (whose, getting) in &mut self.getting {
            if !wish.cameras.iter().any(|(wanted, _)| wanted == whose) {
                getting.camera = Share::Nothing;
            }
        }
        self.wish = wish;
        begins
    }

    /// What would come here if everything fitted.
    fn would_use(&self, now: Instant, rates: &BTreeMap<(u16, Kind), (u32, u32)>) -> u32 {
        let rate = |whose: u16, kind| rates.get(&(whose, kind)).map_or(0, |(all, _)| *all);
        let cameras = self.wish.cameras.iter().map(|(whose, height)| {
            // While nobody can take a large picture it is not sent, so nobody knows how much it would be.
            let large = if *height > SMALL { rate(*whose, Kind::Camera).max(LARGE_NEEDS) } else { 0 };
            large.max(rate(*whose, Kind::Small))
        });
        let screens = self.wish.screens.iter().map(|whose| rate(*whose, Kind::Screen).max(4_000_000));
        let pictures: u32 = cameras.chain(screens).sum();
        let all = 300_000 + self.getting.len() as u32 * VOICE + pictures / 4 * 5;
        // The line looks for room most eagerly right at the beginning, when nobody has said yet what they want to see.
        let expected = if self.line.is_near() { EXPECTED_NEAR } else { EXPECTED_FAR };
        if now < self.joined + BEGINNING { all.max(expected) } else { all }
    }
}

impl Getting {
    fn of(&self, kind: Kind) -> Share {
        match kind {
            Kind::Screen => self.screen,
            Kind::Small if self.camera == Share::Small => Share::All,
            Kind::Camera if self.camera >= Share::Half => self.camera,
            _ => Share::Nothing,
        }
    }

    /// Whether a piece is passed on. `spare` pictures are those that nothing builds on.
    fn wants(&mut self, kind: Kind, piece: &Piece, spare: bool) -> bool {
        let share = self.of(kind);
        let wanted = match share {
            Share::Nothing | Share::Small => false,
            Share::Half => !spare,
            Share::All => true,
        };
        let passing =
            self.passing.entry(kind).or_insert(Passing { picture: piece.picture, passes: wanted, first: None });
        if is_later(piece.picture, passing.picture) {
            (passing.picture, passing.passes) = (piece.picture, wanted);
        } else if piece.picture != passing.picture {
            return wanted && passing.first.is_some_and(|first| !is_later(first, piece.picture));
        }
        passing.first = match passing.first {
            _ if share == Share::Nothing => None,
            None if passing.passes => Some(piece.picture),
            first => first,
        };
        passing.passes
    }
}

impl Stream {
    /// Returns whether the piece is new.
    fn keep(&mut self, now: Instant, kind: Kind, piece: &Piece, time: u32, data: &[u8]) -> bool {
        while self.kept.front().is_some_and(|(at, ..)| now >= *at + KEPT) {
            self.kept.pop_front();
        }
        self.missing.retain(|_, at| now < *at + KEPT);
        if self.kept.iter().rev().any(|(_, picture, index, ..)| (*picture, *index) == (piece.picture, piece.index)) {
            return false;
        }
        self.kept.push_back((now, piece.picture, piece.index, time, data.to_vec()));
        self.has_layers = match piece.back {
            0 => self.has_layers,
            1 => self.has_layers && self.kept.iter().any(|(.., data)| data.first() == Some(&2)),
            _ => true,
        };
        // A whole picture is many times as large as the others and comes rarely. It says nothing about what a camera needs
        // all the time. On a screen, there may be little else.
        let counts = if piece.back == 0 && kind != Kind::Screen { 0 } else { data.len() };
        self.flow.add(now, counts);
        if piece.back != 1 {
            self.base.add(now, counts);
        }
        true
    }

    /// When it came, the number of the picture, its time and the piece.
    fn again(&self, missing: Missing) -> impl Iterator<Item = (Instant, u16, u32, Vec<u8>)> {
        let fits = move |(_, picture, index, ..): &&(Instant, u16, u16, u32, Vec<u8>)| missing.is_it(*picture, *index);
        self.kept.iter().filter(fits).map(|(at, picture, _, time, data)| (*at, *picture, *time, data.clone()))
    }
}
