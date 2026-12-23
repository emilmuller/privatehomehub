//! A call between two devices: everything between the microphone, the camera and the network, and back.
//!
//! The sound that goes in is clean already (`hub-sound`), and pictures are already compressed. Both have one clock: it
//! starts at zero when the device joins.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    time::{Duration, Instant},
};

use hub_sound::{Frame, SILENCE};

use crate::{
    Result,
    budget::{Budget, Showing, Split},
    keys::{CallKey, Kind, Label, Opener, Part, Sealer, Stream},
    line::{FIRST_GUESS, Lane, Line, Step, Terms},
    pieces::{self, Gathering, Missing, Sent},
    voice::{Hearing, Listener, Packet, Speaker},
};

/// A compressed picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Since the device that recorded it joined.
    pub at: Duration,
    /// How many pictures back the one is that it builds on, or zero if it needs no other.
    pub back: u8,
    pub data: Vec<u8>,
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
    Picture(Kind, Picture),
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

struct Watching {
    opener: Opener,
    gathering: Gathering,
}

/// The other side of the call.
struct Other {
    voice: Opener,
    listener: Listener,
    watching: BTreeMap<Kind, Watching>,
}

pub struct Talk {
    me: Part,
    key: CallKey,
    line: Line,
    joined: Instant,
    connected: bool,
    speaker: Speaker,
    voice: Sealer,
    showing: BTreeMap<Kind, Showed>,
    other: Option<Other>,
    budget: Budget,
    split: Split,
    /// The next key, and when to begin sealing with it.
    next_key: Option<(Instant, CallKey)>,
    /// Old keys open nothing anymore after this.
    forget_at: Option<Instant>,
}

/// Not everybody has a new key at the same moment, so it is only used after this long. Until then nobody is cut off.
const SWITCHING: Duration = Duration::from_secs(2);
/// How long things sealed with the key before may still arrive, from others that heard of the new one later.
const CHANGING: Duration = Duration::from_secs(8);

/// When asking for a lost piece of the voice takes longer than this, the packets after it bring it sooner.
const SOON: Duration = Duration::from_millis(30);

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
            for lane in [false, true].map(|again| Lane { again, ..lane(kind) }) {
                if !(lane.again && kind.is_sound()) {
                    line.open(lane);
                    line.expect(lane);
                }
            }
        }
        line.want(budget.wanted());
        Ok(Self {
            me,
            line,
            joined: now,
            connected: false,
            speaker: Speaker::new(split.voice)?,
            voice: Sealer::new(Stream { part: me, kind: Kind::Voice }, &key),
            key,
            showing: BTreeMap::new(),
            other: None,
            budget,
            split,
            next_key: None,
            forget_at: None,
        })
    }

    pub fn terms(&mut self) -> Terms {
        self.line.terms()
    }

    pub fn agree(&mut self, theirs: &Terms, part: Part) -> Result<()> {
        self.line.agree(theirs)?;
        let opener = |kind| Opener::new(Stream { part, kind }, &self.key);
        let watch = |kind| (kind, Watching { opener: opener(kind), gathering: Gathering::default() });
        self.other = Some(Other {
            voice: opener(Kind::Voice),
            listener: Listener::new(),
            watching: [Kind::Camera, Kind::Screen].map(watch).into(),
        });
        Ok(())
    }

    /// Somebody came to the chat or left it.
    pub fn renew(&mut self, now: Instant, key: CallKey) {
        if let Some(other) = &mut self.other {
            other.voice.renew(&key);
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
            self.showing.values_mut().for_each(|showed| showed.sealer.renew(&key));
            self.key = key;
        }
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

    /// The next 10 ms to play.
    pub fn hear(&mut self) -> Frame {
        self.other.as_mut().map_or(SILENCE, |other| other.listener.hear())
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
    pub fn picture(&mut self, now: Instant, kind: Kind, picture: &Picture) -> Result<()> {
        if !self.connected {
            return Ok(());
        }
        let time = (picture.at.as_micros() as u64 * PICTURES / 1_000_000) as u32;
        let stream = Stream { part: self.me, kind };
        let new = || Showed { sealer: Sealer::new(stream, &self.key), sent: Sent::default() };
        let showed = self.showing.entry(kind).or_insert_with(new);
        let (number, sealed) = showed.sealer.seal(&picture.data, Label { time, back: picture.back })?;
        let pieces: Vec<_> = pieces::cut(number, picture.back, &sealed).collect();
        for (index, piece) in pieces.iter().enumerate() {
            self.line.send(now, lane(kind), time, index + 1 == pieces.len(), piece.clone());
        }
        showed.sent.keep(now, number, time, pieces);
        Ok(())
    }

    /// Sends pieces that got lost once more.
    fn send_again(&mut self, now: Instant, lane: Lane, missing: Vec<Missing>) {
        let Some(showed) = self.showing.get(&lane.kind) else { return };
        for missing in missing {
            let (time, pieces) = showed.sent.again(missing);
            for piece in pieces {
                self.line.send(now, Lane { again: true, ..lane }, time, false, piece.clone());
            }
        }
    }

    /// A picture that arrived does not open, so nothing that builds on it will.
    pub fn broken(&mut self, kind: Kind) {
        if let Some(watching) = self.other.as_mut().and_then(|other| other.watching.get_mut(&kind)) {
            watching.gathering.broken();
        }
    }

    pub fn arrived(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> Result<()> {
        self.line.arrived(now, from, to, data)
    }

    pub fn tick(&mut self, now: Instant) -> Result<()> {
        self.switch(now);
        if self.forget_at.is_some_and(|at| now >= at)
            && let Some(other) = &mut self.other
        {
            other.voice.forget_old();
            other.watching.values_mut().for_each(|watching| watching.opener.forget_old());
            self.forget_at = None;
        }
        self.line.tick(now)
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

    pub fn hearing(&self) -> Hearing {
        self.other.as_ref().map(|other| other.listener.hearing()).unwrap_or_default()
    }

    /// What to do next. Has to be asked again until it says [`Event::Wait`].
    pub fn step(&mut self, now: Instant) -> Result<Event> {
        loop {
            if let Some(event) = self.pictures(now) {
                return Ok(event);
            }
            match self.line.step()? {
                // Packets leave one at a time, and time has to pass in between, even if it does not.
                Step::Wait(until) if until <= now => self.line.tick(now)?,
                Step::Wait(until) => {
                    let patience = self.patience();
                    let watching = self.other.iter().flat_map(|other| other.watching.values());
                    let pictures = watching.filter_map(|watching| watching.gathering.wake(now, patience));
                    return Ok(Event::Wait(pictures.chain([until]).min().unwrap_or(until)));
                }
                Step::Transmit { from, to, data } => return Ok(Event::Transmit { from, to, data }),
                Step::Connected if !self.connected => {
                    self.connected = true;
                    return Ok(Event::Connected);
                }
                Step::Connected => {}
                Step::Interrupted => {
                    self.connected = false;
                    return Ok(Event::Interrupted);
                }
                Step::Arrived { lane, time, data } => self.unpack(now, lane.kind, time, &data),
                Step::Wanted(lane, missing) => self.send_again(now, lane, missing),
                Step::Room(bits) => self.budget.room(bits),
                Step::Health(health) => {
                    self.budget.health(health);
                    self.line.ask_again(lane(Kind::Voice), self.budget.round_trip() < SOON);
                }
                Step::WholeWanted(lane) => return Ok(Event::WholeWanted(lane.kind)),
            }
            let split = self.budget.split();
            if split != self.split {
                if split.voice != self.split.voice {
                    self.speaker.tune(split.voice)?;
                }
                self.split = split;
                return Ok(Event::Split(split));
            }
        }
    }

    fn unpack(&mut self, now: Instant, kind: Kind, time: u32, data: &[u8]) {
        let Some(other) = &mut self.other else { return };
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
        for (&kind, watching) in &mut self.other.as_mut()?.watching {
            while let Some(sealed) = watching.gathering.next(now, patience) {
                let label = Label { time: sealed.time, back: sealed.back };
                match watching.opener.open(&sealed.data, label) {
                    Ok((number, data)) if number as u16 == sealed.number => {
                        let at = Duration::from_micros(u64::from(sealed.time) * 1_000_000 / PICTURES);
                        return Some(Event::Picture(kind, Picture { at, back: sealed.back, data }));
                    }
                    _ => watching.gathering.broken(),
                }
            }
            let missing = watching.gathering.missing(now, self.budget.round_trip());
            if !missing.is_empty() {
                self.line.ask_for(lane(kind), &missing);
            }
            if watching.gathering.should_ask(now, again) {
                self.line.ask_for_whole(lane(kind));
            }
        }
        None
    }
}
