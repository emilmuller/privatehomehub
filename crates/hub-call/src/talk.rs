//! What one device does in a call: everything between the microphone, the camera and the network, and back. It talks to
//! one other device directly, or to a whole group through the hub.
//!
//! The sound that goes in is clean already (`hub-sound`), and pictures are already compressed. Both have one clock: it
//! starts at zero when the device joins.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    time::{Duration, Instant},
};

use hub_sound::{FRAME, Frame, SILENCE, Stereo, Wanted};
use hub_video::Coding;

use crate::{
    Result,
    budget::{Budget, Most, Showing, Split},
    keys::{CallKey, Kind, Label, Opener, Part, Sealer, Stream},
    line::{FIRST_GUESS, Lane, Line, Step, Terms},
    moment::Moments,
    pieces::{self, Gathering, Missing, Sent},
    relay::{MOST, Notice, Wish},
    voice::{Hearing, Listener, Packet, Speaker},
};

/// A compressed picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Since the device that recorded it joined.
    pub at: Duration,
    /// How many pictures back the one is that it builds on, or zero if it needs no other.
    pub back: u8,
    pub coding: Coding,
    pub data: Vec<u8>,
}

impl Picture {
    /// What is sealed: the picture, and behind it how it is compressed. Another way can begin with any picture.
    fn pack(self) -> Vec<u8> {
        let mut data = self.data;
        data.push(self.coding as u8);
        data
    }

    fn unpack(at: Duration, back: u8, mut data: Vec<u8>) -> Option<Self> {
        let coding = Coding::from_number(data.pop()?);
        Some(Self { at, back, coding, data })
    }
}

/// What a call wants done, or tells.
#[derive(Debug)]
pub enum Event {
    /// Nothing to do until then, unless something arrives, is said or is shown.
    Wait(Instant),
    Transmit {
        from: SocketAddr,
        to: SocketAddr,
        data: Vec<u8>,
    },
    Connected,
    Interrupted,
    /// From whom, by their seat, and when to show it.
    Picture(u16, Kind, Picture, Instant),
    /// Somebody came into the group or left it.
    Seats,
    /// How much pictures may use from now on.
    Split(Split),
    /// The next picture has to be a whole one.
    WholeWanted(Kind),
}

/// Pictures count in 90,000ths of a second, as everywhere in WebRTC.
const PICTURES: u64 = 90_000;

struct Showed {
    sealer: Sealer,
    sent: Sent,
}

/// What the computer of somebody plays.
struct Playing {
    listener: Listener,
    /// How many pieces were played since something arrived.
    since: u32,
}

/// What this computer plays for the others.
struct Along {
    speaker: Speaker,
    sealer: Sealer,
    /// How many pieces were silent, up to now.
    silent: u32,
}

struct Watching {
    opener: Opener,
    gathering: Gathering,
    moments: Moments,
}

/// Somebody else in the call.
struct Other {
    part: Part,
    voice: Opener,
    listener: Listener,
    along: Opener,
    /// Only while there is something to hear.
    playing: Option<Playing>,
    /// The hub hears nothing from them at the moment.
    lost: bool,
    /// For how many more pieces of sound they count as speaking.
    speaks: u32,
    watching: BTreeMap<Kind, Watching>,
}

impl Other {
    fn new(part: Part, keys: &[&CallKey]) -> Self {
        let opener = |kind| {
            let mut opener = Opener::new(Stream { part, kind }, keys[0]);
            keys[1..].iter().for_each(|key| opener.renew(key));
            opener
        };
        let watch = |kind| {
            (kind, Watching { opener: opener(kind), gathering: Gathering::default(), moments: Moments::default() })
        };
        Self {
            part,
            voice: opener(Kind::Voice),
            listener: Listener::new(),
            along: opener(Kind::ScreenSound),
            playing: None,
            lost: false,
            speaks: 0,
            watching: Kind::PICTURES.map(watch).into(),
        }
    }
}

/// What a device in a group and the hub told each other.
struct WithHub {
    wish: Wish,
    /// When it was said last.
    said: Option<Instant>,
    count: u32,
    height: u32,
}

pub struct Talk {
    me: Part,
    key: CallKey,
    line: Line,
    joined: Instant,
    connected: bool,
    /// When something came the last time, and whether that is too long ago.
    heard: Instant,
    is_quiet: bool,
    /// Something came again.
    is_back: bool,
    speaker: Speaker,
    voice: Sealer,
    along: Along,
    showing: BTreeMap<Kind, Showed>,
    /// By their seat. Between two devices, the other one has seat zero.
    others: BTreeMap<u16, Other>,
    hub: Option<WithHub>,
    budget: Budget,
    split: Split,
    jammed: bool,
    /// The next key, and when to begin sealing with it.
    next_key: Option<(Instant, CallKey)>,
    /// Old keys open nothing anymore after this.
    forget_at: Option<Instant>,
}

/// Not everybody has a new key at the same moment, so it is only used after this long. Until then nobody is cut off.
const SWITCHING: Duration = Duration::from_secs(2);
/// How long things sealed with the key before may still arrive, from others that heard of the new one later.
const CHANGING: Duration = Duration::from_secs(8);

/// Not every pause in a film is the end of it, but after so many silent pieces nothing has to be sent.
const SILENT: u32 = 100;

/// How many samples of a channel a while has.
fn samples(lasts: Duration) -> u32 {
    (lasts.as_millis() as u64 * hub_sound::RATE as u64 / 1000) as u32
}

/// Enough for a very good picture, in bits per second. Each line finds out at once whether it fits.
const FIRST_LOOK: u32 = 10_000_000;

/// How often the hub hears what this device draws.
const OFTEN: Duration = Duration::from_millis(500);

/// Everybody sends their voice all the time, also in silence. After this long without any, something is wrong.
const QUIET: Duration = Duration::from_millis(2500);

/// Louder than this is speech, because noise is taken out before it is sent.
const SPEAKS: f32 = 0.01;
/// As many pieces of 10 ms may pass between two words.
const PAUSE: u32 = 60;

/// Bends loud sound instead of cutting it off, because several voices together can be louder than speakers go.
fn soften(x: f32) -> f32 {
    const BENDS: f32 = 0.7;
    let over = (x.abs() - BENDS).max(0.) / (1. - BENDS);
    x.clamp(-BENDS, BENDS) + x.signum() * (1. - BENDS) * over.tanh()
}

const fn lane(kind: Kind) -> Lane {
    Lane { whose: 0, kind, again: false }
}

impl Talk {
    /// `calls` says which of the two called.
    pub fn new(now: Instant, me: Part, key: CallKey, places: &[SocketAddr], calls: bool) -> Result<Self> {
        let budget = Budget::new(FIRST_GUESS);
        let split = budget.split();
        let mut line = Line::new(now, places, calls);
        for kind in Kind::ALL {
            for lane in Line::lanes(0, kind) {
                line.open(lane);
                line.expect(lane);
            }
        }
        line.want(budget.wanted());
        Ok(Self {
            me,
            line,
            joined: now,
            connected: false,
            heard: now,
            is_quiet: false,
            is_back: false,
            speaker: Speaker::new(split.voice)?,
            voice: Sealer::new(Stream { part: me, kind: Kind::Voice }, &key),
            along: Along {
                speaker: Speaker::stereo(split.voice)?,
                sealer: Sealer::new(Stream { part: me, kind: Kind::ScreenSound }, &key),
                silent: 0,
            },
            key,
            showing: BTreeMap::new(),
            others: BTreeMap::new(),
            hub: None,
            budget,
            split,
            jammed: false,
            next_key: None,
            forget_at: None,
        })
    }

    /// Begins to connect anew, over other addresses or to somebody else, with the same clock as before. So whoever
    /// records sound and pictures does not have to notice. `me` has to be a new part, because it is counted from zero
    /// what is sealed for it.
    pub fn again(&self, now: Instant, me: Part, places: &[SocketAddr], calls: bool) -> Result<Self> {
        debug_assert_ne!(me, self.me);
        let key = self.next_key.as_ref().map_or(&self.key, |(_, key)| key).clone();
        let mut talk = Self::new(now, me, key, places, calls)?;
        talk.joined = self.joined;
        talk.speaker = talk.speaker.after(samples(now - self.joined));
        talk.speaker.want(self.speaker.wanted())?;
        Ok(talk)
    }

    pub fn terms(&mut self) -> Terms {
        self.line.terms()
    }

    /// Connects to one other device.
    pub fn agree(&mut self, theirs: &Terms, part: Part) -> Result<()> {
        self.line.agree(theirs)?;
        self.line.ends_there();
        self.line.look_for(FIRST_LOOK);
        self.others.insert(0, Other::new(part, &[&self.key]));
        Ok(())
    }

    /// Connects to the hub, which passes on what everybody in a group says and shows.
    pub fn agree_with_hub(&mut self, theirs: &Terms) -> Result<()> {
        self.line.agree(theirs)?;
        if !self.line.is_near() {
            self.line.look_for(FIRST_LOOK);
        }
        self.hub = Some(WithHub { wish: Wish::default(), said: None, count: 0, height: 0 });
        self.budget.most =
            Some(Most { voice: u32::MAX, camera: 0, screen: 0, small: u32::MAX, loss: 0., jammed: false });
        Ok(())
    }

    /// Tells the hub what this device draws, and how large. What nobody looks at does not have to travel.
    pub fn wish(&mut self, wish: Wish) {
        if let Some(hub) = self.hub.as_mut().filter(|hub| hub.wish != wish) {
            (hub.wish, hub.said) = (wish, None);
        }
    }

    /// Says to the hub what has to be said, and again after a while, because it may have got lost.
    fn say_wish(&mut self, now: Instant) {
        let Some(hub) = self.hub.as_mut().filter(|_| self.connected) else { return };
        if hub.said.is_none_or(|said| now >= said + OFTEN) {
            hub.said = Some(now);
            hub.count += 1;
            let words = serde_json::to_vec(&hub.wish).expect("plain data");
            self.line.send(now, lane(Kind::Word), hub.count, true, words);
        }
    }

    /// The hub says who is there and what they can take. Returns whether somebody came or went, or lost their connection.
    fn notice(&mut self, notice: &Notice) -> bool {
        // A hub from before says nothing about some of them.
        let known = |bits: u32| if bits == 0 { u32::MAX } else { bits };
        self.budget.most = Some(Most {
            voice: known(notice.voice),
            small: known(notice.small),
            camera: notice.camera,
            screen: notice.screen,
            loss: notice.loss * 100.,
            jammed: notice.jammed,
        });
        if let Some(hub) = &mut self.hub {
            hub.height = notice.height;
        }
        let is_there = |seat: &u16, part: &Part| notice.seats.iter().any(|(other, its)| (other, its) == (seat, part));
        let before = self.others.len();
        self.others.retain(|seat, other| is_there(seat, &other.part));
        let mut changed = self.others.len() != before;
        for &(seat, part) in notice.seats.iter().filter(|(_, part)| *part != self.me).take(MOST) {
            if !self.others.contains_key(&seat) {
                Line::lanes_of(seat).for_each(|lane| self.line.expect(lane));
                let next = self.next_key.as_ref().map(|(_, key)| key);
                let keys: Vec<&CallKey> = [&self.key].into_iter().chain(next).collect();
                self.others.insert(seat, Other::new(part, &keys));
                changed = true;
            }
        }
        for (seat, other) in &mut self.others {
            let lost = notice.lost.contains(seat);
            changed |= std::mem::replace(&mut other.lost, lost) != lost;
        }
        changed
    }

    /// Whether somebody says something at the moment. Short pauses between words count as well.
    pub fn speaks(&self, seat: u16) -> bool {
        self.others.get(&seat).is_some_and(|other| other.speaks > 0)
    }

    /// Whether somebody in a group lost their connection. They may come back in a moment.
    pub fn is_lost(&self, seat: u16) -> bool {
        self.others.get(&seat).is_some_and(|other| other.lost)
    }

    /// How high the camera of this device is drawn where it is the largest, if the hub knows.
    pub fn looked_at(&self) -> Option<u32> {
        self.hub.as_ref().map(|hub| hub.height)
    }

    /// Who else is there, by their seats.
    pub fn others(&self) -> impl Iterator<Item = (u16, Part)> {
        self.others.iter().map(|(seat, other)| (*seat, other.part))
    }

    /// Somebody came to the chat or left it.
    pub fn renew(&mut self, now: Instant, key: CallKey) {
        for other in self.others.values_mut() {
            other.voice.renew(&key);
            other.along.renew(&key);
            other.watching.values_mut().for_each(|watching| watching.opener.renew(&key));
        }
        // Before the devices are connected, nothing is lost by using it at once.
        self.next_key = Some((if self.connected { now + SWITCHING } else { now }, key));
        self.forget_at = Some(now + CHANGING);
        self.switch(now);
    }

    fn switch(&mut self, now: Instant) {
        if let Some((_, key)) = self.next_key.take_if(|(at, _)| now >= *at) {
            self.voice.renew(&key);
            self.along.sealer.renew(&key);
            self.showing.values_mut().for_each(|showed| showed.sealer.renew(&key));
            self.key = key;
        }
    }

    /// Whether voices come through best, or everything there is to hear, such as an instrument.
    pub fn want(&mut self, wanted: Wanted) -> Result<()> {
        self.speaker.want(wanted)
    }

    /// Says 10 ms. Has to be called for silence as well, or the clocks of sound and pictures drift apart.
    pub fn say(&mut self, now: Instant, sound: &Frame) -> Result<()> {
        if let Some(packet) = self.speaker.say(sound)?
            && self.connected
        {
            let (_, sealed) = self.voice.seal(&packet.data, Label { time: packet.time, back: 0 })?;
            self.line.send(now, lane(Kind::Voice), packet.time, true, sealed);
        }
        Ok(())
    }

    /// Plays 10 ms of what the computer plays to the others, if there is room. Silence needs none.
    pub fn play_along(&mut self, now: Instant, sound: &Stereo) -> Result<()> {
        if self.split.sound.is_none() {
            return Ok(());
        }
        let is_silent = sound.as_flattened().iter().all(|x| x.abs() < 1e-5);
        let along = &mut self.along;
        along.silent = if is_silent { along.silent.saturating_add(1) } else { 0 };
        along.speaker.catch_up(samples(now - self.joined));
        if let Some(packet) = along.speaker.say(sound.as_flattened())?
            && self.connected
            && along.silent < SILENT
        {
            let (_, sealed) = along.sealer.seal(&packet.data, Label { time: packet.time, back: 0 })?;
            self.line.send(now, lane(Kind::ScreenSound), packet.time, true, sealed);
        }
        Ok(())
    }

    /// The next 10 ms of what the computers of others play, or `None` if there is nothing to hear.
    pub fn hear_along(&mut self) -> Option<Stereo> {
        let mut all = None;
        for other in self.others.values_mut() {
            let Some(playing) = &mut other.playing else { continue };
            let heard = playing.listener.hear_stereo();
            playing.since += 1;
            if playing.since > SILENT {
                other.playing = None;
            }
            let sum = all.get_or_insert([[0.; 2]; FRAME]);
            sum.as_flattened_mut().iter_mut().zip(heard.as_flattened()).for_each(|(sum, one)| *sum += one);
        }
        all
    }

    /// The next 10 ms to play: everybody at once.
    pub fn hear(&mut self) -> Frame {
        let mut all = SILENCE;
        for other in self.others.values_mut() {
            let heard = other.listener.hear();
            let power = heard.iter().map(|x| x * x).sum::<f32>() / heard.len() as f32;
            other.speaks = if power > SPEAKS * SPEAKS { PAUSE } else { other.speaks.saturating_sub(1) };
            all.iter_mut().zip(heard).for_each(|(sum, one)| *sum += one);
        }
        if self.others.len() > 1 {
            all.iter_mut().for_each(|sum| *sum = soften(*sum));
        }
        all
    }

    /// What the camera and the screen would use if everything fitted, in bits per second. Zero for what is off.
    pub fn show(&mut self, showing: Showing) {
        self.budget.showing = showing;
        self.line.want(self.budget.wanted());
    }

    /// Whether to record the next picture. While earlier ones still wait to be sent, one more would only be late.
    pub fn has_room(&mut self, now: Instant, kind: Kind) -> bool {
        self.connected && self.line.waits(now, lane(kind)) < Duration::from_millis(25)
    }

    /// Sends a picture of the camera or the screen.
    pub fn picture(&mut self, now: Instant, kind: Kind, picture: Picture) -> Result<()> {
        if !self.connected {
            return Ok(());
        }
        let time = (picture.at.as_micros() as u64 * PICTURES / 1_000_000) as u32;
        let stream = Stream { part: self.me, kind };
        let new = || Showed { sealer: Sealer::new(stream, &self.key), sent: Sent::default() };
        let showed = self.showing.entry(kind).or_insert_with(new);
        let back = picture.back;
        let (number, sealed) = showed.sealer.seal(&picture.pack(), Label { time, back })?;
        let pieces: Vec<_> = pieces::cut(number, back, &sealed).collect();
        for (index, piece) in pieces.iter().enumerate() {
            self.line.send(now, lane(kind), time, index + 1 == pieces.len(), piece.clone());
        }
        showed.sent.keep(now, number, time, pieces);
        Ok(())
    }

    /// Sends pieces that got lost once more.
    fn send_again(&mut self, now: Instant, lane: Lane, missing: Vec<Missing>) {
        let Some(showed) = self.showing.get(&lane.kind) else { return };
        let pieces = missing.into_iter().flat_map(|missing| {
            let (time, pieces) = showed.sent.again(missing);
            pieces.iter().map(move |piece| (time, piece.clone()))
        });
        self.line.send_again(now, lane, pieces.collect());
    }

    /// A picture that arrived does not open, so nothing that builds on it will.
    pub fn broken(&mut self, seat: u16, kind: Kind) {
        if let Some(watching) = self.others.get_mut(&seat).and_then(|other| other.watching.get_mut(&kind)) {
            watching.gathering.broken();
        }
    }

    pub fn arrived(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> Result<()> {
        Ok(self.line.arrived(now, from, to, data)?)
    }

    pub fn tick(&mut self, now: Instant) -> Result<()> {
        self.switch(now);
        if self.forget_at.is_some_and(|at| now >= at) {
            for other in self.others.values_mut() {
                other.voice.forget_old();
                other.along.forget_old();
                other.watching.values_mut().for_each(|watching| watching.opener.forget_old());
            }
            self.forget_at = None;
        }
        self.say_wish(now);
        Ok(self.line.tick(now)?)
    }

    pub fn joined(&self) -> Instant {
        self.joined
    }

    pub fn split(&self) -> Split {
        self.split
    }

    pub fn round_trip(&self) -> Duration {
        self.budget.round_trip()
    }

    /// How well this device hears somebody.
    pub fn hearing(&self, seat: u16) -> Hearing {
        self.others.get(&seat).map(|other| other.listener.hearing()).unwrap_or_default()
    }

    /// What to do next. Has to be asked again until it says [`Event::Wait`].
    pub fn step(&mut self, now: Instant) -> Result<Event> {
        loop {
            if let Some(event) = self.pictures(now) {
                return Ok(event);
            }
            if std::mem::take(&mut self.is_back) {
                return Ok(Event::Connected);
            }
            let step = self.line.step()?;
            if matches!(step, Step::Arrived { .. }) {
                (self.heard, self.is_back) = (now, std::mem::take(&mut self.is_quiet));
            }
            match step {
                // Packets leave one at a time, and time has to pass in between, even if it does not.
                Step::Wait(until) if until <= now => self.line.tick(now)?,
                Step::Wait(_) if self.connected && !self.is_quiet && now >= self.heard + QUIET => {
                    // The line itself only notices after many seconds.
                    self.is_quiet = true;
                    return Ok(Event::Interrupted);
                }
                Step::Wait(until) => {
                    let patience = self.patience();
                    let watching = self.others.values().flat_map(|other| other.watching.values());
                    let pictures = watching.filter_map(|watching| watching.gathering.wake(now, patience));
                    let say =
                        self.hub.as_ref().filter(|_| self.connected).map(|hub| hub.said.map_or(now, |at| at + OFTEN));
                    let quiet = (self.connected && !self.is_quiet).then(|| self.heard + QUIET);
                    return Ok(Event::Wait(pictures.chain([until]).chain(say).chain(quiet).min().unwrap_or(until)));
                }
                Step::Transmit { from, to, data } => return Ok(Event::Transmit { from, to, data }),
                Step::Connected if !self.connected => {
                    (self.connected, self.is_quiet, self.heard) = (true, false, now);
                    return Ok(Event::Connected);
                }
                Step::Connected => {}
                Step::Interrupted => {
                    self.connected = false;
                    return Ok(Event::Interrupted);
                }
                Step::Arrived { lane, data, .. } if lane.kind == Kind::Word => {
                    // Only the hub says something here, never another device.
                    if self.hub.is_some()
                        && let Ok(notice) = serde_json::from_slice(&data)
                        && self.notice(&notice)
                    {
                        return Ok(Event::Seats);
                    }
                }
                Step::Arrived { lane, time, data } => self.unpack(now, lane, time, &data),
                Step::Wanted(lane, missing) => self.send_again(now, lane, missing),
                Step::Room(bits) => self.budget.room(bits),
                Step::Health(health) => {
                    if health.jammed && !self.jammed {
                        // Most of it got lost. Sending all of that again would keep the line full for long.
                        self.showing.values_mut().for_each(|showed| showed.sent = Sent::default());
                    }
                    self.jammed = health.jammed;
                    self.budget.health(health);
                }
                Step::WholeWanted(lane) => return Ok(Event::WholeWanted(lane.kind)),
            }
            let split = self.budget.split();
            if split != self.split {
                if split.voice != self.split.voice {
                    self.speaker.tune(split.voice)?;
                }
                if let Some(sound) = split.sound.filter(|sound| Some(*sound) != self.split.sound) {
                    self.along.speaker.tune(sound)?;
                }
                self.split = split;
                return Ok(Event::Split(split));
            }
        }
    }

    fn unpack(&mut self, now: Instant, Lane { whose, kind, .. }: Lane, time: u32, data: &[u8]) {
        let Some(other) = self.others.get_mut(&whose) else { return };
        if let Some(watching) = other.watching.get_mut(&kind) {
            watching.gathering.arrived(now, time, data);
        } else if kind == Kind::Voice {
            let heard = other
                .voice
                .open(data, Label { time, back: 0 })
                .and_then(|(number, data)| other.listener.arrived(&Packet { number: number as u16, time, data }));
            if let Err(error) = heard {
                tracing::debug!("A piece of the voice is of no use: {error}");
            }
        } else if kind == Kind::ScreenSound {
            let new = || Playing { listener: Listener::stereo(), since: 0 };
            let heard = other.along.open(data, Label { time, back: 0 }).and_then(|(number, data)| {
                let playing = other.playing.get_or_insert_with(new);
                playing.since = 0;
                playing.listener.arrived(&Packet { number: number as u16, time, data })
            });
            if let Err(error) = heard {
                tracing::debug!("A piece of what a screen plays is of no use: {error}");
            }
        }
    }

    /// How long to wait for the rest of a picture: enough to ask for a lost piece three times, and short enough that nobody
    /// waits long for a new beginning.
    fn patience(&self) -> Duration {
        (self.budget.round_trip() * 4 + Duration::from_millis(60)).min(Duration::from_millis(500))
    }

    fn pictures(&mut self, now: Instant) -> Option<Event> {
        let patience = self.patience();
        let again = (self.budget.round_trip() * 2).max(Duration::from_millis(200));
        let others = self.others.iter_mut().flat_map(|(seat, other)| {
            let Other { listener, playing, watching, .. } = other;
            // What a screen shows belongs to what it plays, or to the person while that is silent.
            let voice = listener.hearing().waits;
            let along = playing.as_ref().map_or(voice, |playing| playing.listener.hearing().waits);
            let waits = move |kind| Duration::from_millis(if kind == Kind::Screen { along } else { voice }.into());
            watching.iter_mut().map(move |(kind, watching)| (*seat, *kind, watching, waits(*kind)))
        });
        for (whose, kind, watching, waits) in others {
            let lane = Lane { whose, ..lane(kind) };
            while let Some(sealed) = watching.gathering.next(now, patience) {
                let label = Label { time: sealed.time, back: sealed.back };
                let at = Duration::from_micros(u64::from(sealed.time) * 1_000_000 / PICTURES);
                let opened = watching.opener.open(&sealed.data, label).ok();
                let opened = opened.filter(|(number, _)| *number as u16 == sealed.number);
                match opened.and_then(|(_, data)| Picture::unpack(at, sealed.back, data)) {
                    Some(picture) => {
                        let shown = watching.moments.next(now, at, waits);
                        return Some(Event::Picture(whose, kind, picture, shown));
                    }
                    None => watching.gathering.broken(),
                }
            }
            let tail = self.line.tail(now, lane);
            let missing = watching.gathering.missing(now, self.budget.round_trip(), tail);
            if !missing.is_empty() {
                self.line.ask_for(lane, &missing);
            }
            if watching.gathering.should_ask(now, again) {
                self.line.ask_for_whole(lane);
            }
        }
        None
    }
}
