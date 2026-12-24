//! The way between the hub and a browser, for guests who join a call from a web page.
//!
//! A browser only talks WebRTC as it comes: with SDP, with pictures cut into packets by itself, and with as many streams
//! as were agreed at the beginning. To the hub in the middle this looks like a [`Line`](crate::line::Line) anyway: it
//! takes and gives pieces and sealed sound, and only this knows that something else travels underneath.
//!
//! The browser gets a row of slots for sound and pictures. Everybody else in the call takes one of them when they come,
//! and frees it when they go.

use std::{
    collections::{BTreeMap, VecDeque},
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
    bwe::{Bitrate, BweKind},
    change::SdpOffer,
    channel::ChannelId,
    media::{Frequency, KeyframeRequestKind, MediaData, MediaTime, Mid},
    net::{Protocol, Receive},
    rtp::{Extension, ExtensionMap},
};

use crate::{
    Kind, LineError, Result,
    disguise::{Note, put_on, take_off},
    line::{Health, Lane, Step},
    pieces::{Gathering, cut},
};

/// What the page of a guest asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub sdp: String,
    /// What each of the streams that the guest sends is.
    pub gives: Vec<(Kind, String)>,
    /// Sound and pictures of the others. Each pair is for one person.
    pub people: Vec<(String, String)>,
    /// The same for shared screens and what they play. There are rarely two of them.
    pub screens: Vec<(String, String)>,
}

/// Where the hub can be reached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    pub own: Vec<SocketAddr>,
    /// What others on the internet see instead of one of its own addresses, and which one that is.
    pub outside: Vec<(SocketAddr, SocketAddr)>,
    /// Whether the guest gets to know the addresses in this home. Only makes sense for somebody who is there too.
    pub tells_home: bool,
}

/// How long to wait for a piece of a picture before asking for a new beginning.
const PATIENCE: Duration = Duration::from_millis(400);
/// How long somebody needs to send a piece again. Nobody measures that from here.
const ROUND_TRIP: Duration = Duration::from_millis(60);
/// What fits through before anybody measured it.
const FIRST_GUESS: u32 = 1_500_000;
/// More addresses do not make it likelier to find a way.
const MOST_PLACES: usize = 32;

/// The time on the packets of one slot. It goes on evenly when somebody else takes the slot, because browsers throw
/// away what seems to be from another time.
struct Clock {
    rate: u32,
    of: Option<(u16, Kind)>,
    at: Instant,
    theirs: u32,
    ours: u64,
}

impl Clock {
    fn new(now: Instant, rate: u32) -> Self {
        // Something that comes a little too late must not be before the beginning.
        Self { rate, of: None, at: now, theirs: 0, ours: u64::from(rate) * 60 }
    }

    fn read(&mut self, now: Instant, of: (u16, Kind), time: u32) -> u64 {
        if self.of != Some(of) {
            let passed = now.saturating_duration_since(self.at).as_secs_f64();
            self.ours += (passed * f64::from(self.rate)) as u64 + 1;
            (self.of, self.theirs, self.at) = (Some(of), time, now);
        }
        let passed = time.wrapping_sub(self.theirs) as i32;
        let ours = self.ours.saturating_add_signed(i64::from(passed));
        if passed > 0 {
            (self.theirs, self.ours, self.at) = (time, ours, now);
        }
        ours
    }
}

struct Slot {
    whose: Option<u16>,
    sound: (Mid, Clock),
    picture: (Mid, Clock),
    /// Which stream it shows. Another one can only begin with a whole picture.
    shows: Option<Kind>,
    used: Instant,
}

impl Slot {
    fn new(now: Instant, (sound, picture): &(String, String)) -> Self {
        let sound = (Mid::from(sound.as_str()), Clock::new(now, 48_000));
        let picture = (Mid::from(picture.as_str()), Clock::new(now, 90_000));
        Self { whose: None, sound, picture, shows: None, used: now }
    }

    fn free(&mut self) {
        (self.whose, self.shows) = (None, None);
    }
}

/// What the hub tells the page: the same as every device, and who is in which slot.
#[derive(Serialize)]
struct Word<'a> {
    notice: &'a serde_json::Value,
    people: Vec<Option<u16>>,
    screens: Vec<Option<u16>>,
}

pub struct Browser {
    rtc: Rtc,
    now: Instant,
    gives: Vec<(Mid, Kind)>,
    people: Vec<Slot>,
    screens: Vec<Slot>,
    gatherings: BTreeMap<(u16, Kind), Gathering>,
    /// When to look for missing pieces again.
    look: Option<Instant>,
    words: Option<ChannelId>,
    notice: serde_json::Value,
    steps: VecDeque<Step>,
}

fn is_at_home(place: IpAddr) -> bool {
    match place {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

impl Browser {
    /// Takes the offer of a page. Returns the answer for it, as SDP.
    pub fn new(now: Instant, places: &Places, offer: &Offer) -> Result<(Self, String)> {
        // Neither who speaks when nor how somebody holds their phone is the business of the hub.
        let mut extensions = ExtensionMap::empty();
        extensions.set(2, Extension::AbsoluteSendTime);
        extensions.set(3, Extension::TransportSequenceNumber);
        extensions.set(4, Extension::RtpMid);
        let mut rtc = RtcConfig::new()
            .clear_codecs()
            .enable_opus(true, false)
            .enable_h264(true)
            .set_extension_map(extensions)
            .enable_bwe(Some(Bitrate::from(u64::from(FIRST_GUESS))))
            // Whoever plays the sound puts it in order.
            .set_reordering_size_audio(0)
            .set_reordering_size_video(400)
            .set_send_buffer_video(4000)
            .set_stats_interval(Some(Duration::from_secs(1)))
            .build(now);
        let own = places.own.iter().filter_map(|place| Candidate::host(*place, "udp").ok());
        let outside = places.outside.iter();
        let outside = outside.filter_map(|(seen, own)| Candidate::server_reflexive(*seen, *own, "udp").ok());
        for candidate in own.chain(outside) {
            rtc.add_local_candidate(candidate);
        }
        // Browsers hide addresses behind names that only mean something in their own network.
        let is_known = |line: &&str| !(line.starts_with("a=candidate:") && line.contains(".local "));
        let mut found = 0;
        let sdp: String = offer.sdp.lines().filter(is_known).flat_map(|line| [line.trim_end(), "\r\n"]).collect();
        found += sdp.matches("a=candidate:").count();
        if found > MOST_PLACES * offer.gives.len().max(1) * 4 {
            return Err(LineError::Terms("it has too many addresses"));
        }
        let sdp = SdpOffer::from_sdp_string(&sdp).map_err(|error| {
            tracing::debug!("The offer of a guest cannot be read: {error}");
            LineError::Terms("its offer makes no sense")
        })?;
        let answer = rtc.sdp_api().accept_offer(sdp)?.to_sdp_string();
        let browser = Self {
            now,
            gives: offer.gives.iter().map(|(kind, mid)| (Mid::from(mid.as_str()), *kind)).collect(),
            people: offer.people.iter().map(|mids| Slot::new(now, mids)).collect(),
            screens: offer.screens.iter().map(|mids| Slot::new(now, mids)).collect(),
            gatherings: BTreeMap::new(),
            look: None,
            words: None,
            notice: serde_json::Value::Null,
            steps: VecDeque::new(),
            rtc,
        };
        let all = browser.people.iter().chain(&browser.screens).flat_map(|slot| [slot.sound.0, slot.picture.0]);
        if all.chain(browser.gives.iter().map(|(mid, _)| *mid)).any(|mid| browser.rtc.media(mid).is_none()) {
            return Err(LineError::Terms("it names streams that are not in its offer"));
        }
        let answer = browser.answer(&answer, places.tells_home);
        Ok((browser, answer))
    }

    /// Sound and pictures of one person belong together, so that browsers play them at the same time. And nobody outside
    /// learns the addresses in this home.
    fn answer(&self, sdp: &str, tells_home: bool) -> String {
        let slots = self.people.iter().chain(&self.screens).enumerate();
        let mids: BTreeMap<String, usize> = slots
            .flat_map(|(index, slot)| [slot.sound.0, slot.picture.0].map(|mid| (mid.to_string(), index)))
            .collect();
        let mut answer = String::with_capacity(sdp.len());
        for (index, part) in sdp.split("\r\nm=").enumerate() {
            let mid = part.lines().find_map(|line| line.strip_prefix("a=mid:"));
            let slot = mid.and_then(|mid| mids.get(mid));
            if index > 0 {
                answer.push_str("m=");
            }
            for line in part.lines() {
                if let Some(candidate) = line.strip_prefix("a=candidate:") {
                    // The fifth word is the address.
                    let place = candidate.split(' ').nth(4).and_then(|place| place.parse().ok());
                    if !tells_home && place.is_none_or(is_at_home) {
                        continue;
                    }
                }
                match (line.strip_prefix("a=msid:"), slot) {
                    (Some(_), Some(slot)) => answer.push_str(&format!("a=msid:slot-{slot} {}", mid.unwrap_or("0"))),
                    _ => answer.push_str(line),
                }
                answer.push_str("\r\n");
            }
        }
        answer
    }

    /// Somebody else may send now. All of their streams go into the same slot.
    pub fn open(&mut self, lane: Lane) {
        let is_there = self.people.iter().any(|slot| slot.whose == Some(lane.whose));
        if lane.kind == Kind::Word || is_there {
            return;
        }
        // The one that is free for the longest time, so that nothing late comes to the wrong one.
        let free = self.people.iter_mut().filter(|slot| slot.whose.is_none()).min_by_key(|slot| slot.used);
        match free {
            Some(slot) => slot.whose = Some(lane.whose),
            None => tracing::debug!("A guest has no slot left for somebody"),
        }
    }

    /// Somebody else is gone.
    pub fn close(&mut self, whose: u16) {
        for slot in self.people.iter_mut().chain(&mut self.screens).filter(|slot| slot.whose == Some(whose)) {
            slot.free();
        }
        self.gatherings.retain(|(other, _), _| *other != whose);
    }

    fn slot(&mut self, now: Instant, whose: u16, kind: Kind) -> Option<&mut Slot> {
        if !matches!(kind, Kind::Screen | Kind::ScreenSound) {
            return self.people.iter_mut().find(|slot| slot.whose == Some(whose));
        }
        let own = self.screens.iter().position(|slot| slot.whose == Some(whose));
        let index = own.or_else(|| {
            let mut slots = self.screens.iter().enumerate();
            let free = slots.clone().find(|(_, slot)| slot.whose.is_none());
            // Somebody who stopped sharing does not say so here. Their slot is free after a while.
            let quiet = || slots.find(|(_, slot)| now >= slot.used + Duration::from_secs(1));
            Some(free.or_else(quiet)?.0)
        })?;
        if own.is_none() {
            self.screens[index].free();
            self.screens[index].whose = Some(whose);
            self.tell();
        }
        Some(&mut self.screens[index])
    }

    /// Sends what somebody said or showed, or what the hub says.
    pub fn send(&mut self, now: Instant, lane: Lane, time: u32, data: &[u8]) {
        self.now = now;
        match lane.kind {
            Kind::Word => {
                self.notice = serde_json::from_slice(data).unwrap_or_default();
                self.tell();
            }
            kind if kind.is_picture() => {
                self.gatherings.entry((lane.whose, kind)).or_default().arrived(now, time, data);
                self.gather(now);
            }
            kind => {
                let note = Note { whose: lane.whose, kind: kind as u8, back: 0, time };
                let Some(slot) = self.slot(now, lane.whose, kind) else { return };
                slot.used = now;
                let (mid, clock) = &mut slot.sound;
                let (mid, ours) = (*mid, clock.read(now, (lane.whose, kind), time));
                self.write(now, mid, MediaTime::new(ours, Frequency::FORTY_EIGHT_KHZ), note.on(data));
            }
        }
    }

    fn tell(&mut self) {
        let whose = |slots: &[Slot]| slots.iter().map(|slot| slot.whose).collect();
        let word = Word { notice: &self.notice, people: whose(&self.people), screens: whose(&self.screens) };
        let word = serde_json::to_vec(&word).expect("plain data");
        if let Some(mut channel) = self.words.and_then(|words| self.rtc.channel(words))
            && let Err(error) = channel.write(false, &word)
        {
            tracing::debug!("A guest cannot be told anything: {error}");
        }
    }

    /// Sends the pictures that are complete, and asks for what is missing.
    fn gather(&mut self, now: Instant) {
        let mut complete = Vec::new();
        self.look = None;
        for (&(whose, kind), gathering) in &mut self.gatherings {
            let lane = Lane { whose, kind, again: false };
            while let Some(picture) = gathering.next(now, PATIENCE) {
                complete.push((lane, picture));
            }
            let missing = gathering.missing(now, ROUND_TRIP, Duration::ZERO);
            if !missing.is_empty() {
                self.steps.push_back(Step::Wanted(lane, missing));
            }
            if gathering.should_ask(now, PATIENCE) {
                self.steps.push_back(Step::WholeWanted(lane));
            }
            let look = gathering.wake(now, PATIENCE);
            self.look = [self.look, look].into_iter().flatten().min();
        }
        for (Lane { whose, kind, .. }, picture) in complete {
            let Some(slot) = self.slot(now, whose, kind) else { continue };
            let is_whole = picture.back == 0;
            if is_whole {
                slot.shows = Some(kind);
            }
            if slot.shows == Some(kind) {
                slot.used = now;
                let (mid, clock) = &mut slot.picture;
                let (mid, ours) = (*mid, clock.read(now, (whose, kind), picture.time));
                let note = Note { whose, kind: kind as u8, back: picture.back, time: picture.time };
                let picture = put_on(is_whole, &note.on(&picture.data));
                self.write(now, mid, MediaTime::new(ours, Frequency::NINETY_KHZ), picture);
            }
        }
    }

    fn write(&mut self, now: Instant, mid: Mid, time: MediaTime, data: Vec<u8>) {
        let Some(format) = self.rtc.media(mid).and_then(|media| media.remote_pts().first().copied()) else { return };
        let Some(writer) = self.rtc.writer(mid) else { return };
        // It only cuts what was written when it looks at the clock.
        let written = writer.write(format, now, time, data).map_err(LineError::from).and_then(|()| self.tick(now));
        if let Err(error) = written {
            tracing::debug!("Something could not be sent to a guest: {error}");
        }
    }

    /// Asks for pieces that did not arrive. What got lost on the way from a browser was asked for again already, and
    /// somebody waited for it. So it will not come any more, and only a new beginning helps.
    pub fn ask_for(&mut self, lane: Lane) {
        self.ask_for_whole(lane);
    }

    pub fn ask_for_whole(&mut self, lane: Lane) {
        let Some((mid, _)) = self.gives.iter().find(|(_, kind)| *kind == lane.kind) else { return };
        if let Some(mut writer) = self.rtc.writer(*mid) {
            // There is nothing to ask for as long as nothing came.
            _ = writer.request_keyframe(None, KeyframeRequestKind::Pli);
        }
    }

    /// How long the oldest packet has been waiting to be sent.
    pub fn waits(&mut self, now: Instant, lane: Lane) -> Duration {
        let Some(slot) = self.slot(now, lane.whose, lane.kind) else { return Duration::ZERO };
        let mid = if lane.kind.is_picture() { slot.picture.0 } else { slot.sound.0 };
        let mut direct = self.rtc.direct_api();
        let first = direct.stream_tx_by_mid(mid, None).and_then(|stream| stream.queue_info()?.first_unsent());
        first.map_or(Duration::ZERO, |first| now.saturating_duration_since(first))
    }

    /// How much would be sent if everything fitted, in bits per second.
    pub fn want(&mut self, bits: u32) {
        self.rtc.bwe().set_bitrate(Bitrate::ZERO, Bitrate::from(u64::from(bits)));
    }

    pub fn is_for(&self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> bool {
        let accepts = |packet| self.rtc.accepts(&Input::Receive(now, packet));
        Receive::new(Protocol::Udp, from, to, data).is_ok_and(accepts)
    }

    pub fn arrived(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> Result<()> {
        self.now = now;
        let Ok(packet) = Receive::new(Protocol::Udp, from, to, data) else { return Ok(()) };
        self.rtc.handle_input(Input::Receive(now, packet))?;
        self.settle()
    }

    pub fn tick(&mut self, now: Instant) -> Result<()> {
        self.now = now;
        self.rtc.handle_input(Input::Timeout(now))?;
        self.settle()?;
        if self.look.is_some_and(|look| look <= now) {
            self.gather(now);
        }
        Ok(())
    }

    fn settle(&mut self) -> Result<()> {
        loop {
            match self.poll()? {
                Step::Wait(_) => return Ok(()),
                step => self.steps.push_back(step),
            }
        }
    }

    pub fn step(&mut self) -> Result<Step> {
        self.steps.pop_front().map_or_else(|| self.poll(), Ok)
    }

    fn poll(&mut self) -> Result<Step> {
        loop {
            let event = match self.rtc.poll_output()? {
                Output::Timeout(until) => return Ok(Step::Wait(self.look.map_or(until, |look| look.min(until)))),
                Output::Transmit(packet) => {
                    let (from, to) = (packet.source, packet.destination);
                    return Ok(Step::Transmit { from, to, data: packet.contents.into() });
                }
                Output::Event(event) => event,
            };
            match event {
                Event::Connected => return Ok(Step::Connected),
                Event::IceConnectionStateChange(IceConnectionState::Disconnected) => return Ok(Step::Interrupted),
                Event::IceConnectionStateChange(IceConnectionState::Connected | IceConnectionState::Completed)
                    if self.rtc.is_connected() =>
                {
                    return Ok(Step::Connected);
                }
                Event::ChannelOpen(words, _) => {
                    self.words = Some(words);
                    self.tell();
                }
                Event::ChannelData(said) => {
                    let lane = Lane { whose: 0, kind: Kind::Word, again: false };
                    return Ok(Step::Arrived { lane, time: 0, data: said.data });
                }
                Event::MediaData(media) => self.came(&media),
                Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                    return Ok(Step::Room(estimate.as_u64().min(u64::from(u32::MAX)) as u32));
                }
                Event::KeyframeRequest(request) => {
                    let mut slots = self.people.iter().chain(&self.screens);
                    let slot = slots.find(|slot| slot.picture.0 == request.mid);
                    if let Some((whose, kind)) = slot.and_then(|slot| Some((slot.whose?, slot.shows?))) {
                        return Ok(Step::WholeWanted(Lane { whose, kind, again: false }));
                    }
                }
                Event::PeerStats(stats) => {
                    let way = stats.selected_candidate_pair.and_then(|pair| pair.current_round_trip_time);
                    let (round_trip, loss) = (stats.rtt.or(way), stats.egress_loss_fraction.unwrap_or(0.));
                    return Ok(Step::Health(Health { round_trip, loss, jammed: false }));
                }
                Event::Closed => return Err(LineError::Terms("it went away")),
                _ => {}
            }
        }
    }

    /// The guest said or showed something.
    fn came(&mut self, media: &MediaData) {
        let Some((_, kind)) = self.gives.iter().find(|(mid, _)| *mid == media.mid) else { return };
        let lane = Lane { whose: 0, kind: *kind, again: false };
        if !kind.is_picture() {
            if let Some((note, sealed)) = Note::read(&media.data) {
                self.steps.push_back(Step::Arrived { lane, time: note.time, data: sealed.to_vec() });
            }
            return;
        }
        let Some(contents) = take_off(&media.data) else { return };
        let Some((note, sealed)) = Note::read(&contents) else { return };
        // Behind the epoch is the number of the picture.
        let Some(&[_, number @ ..]) = sealed.first_chunk::<5>() else { return };
        for piece in cut(u32::from_be_bytes(number), note.back, sealed) {
            self.steps.push_back(Step::Arrived { lane, time: note.time, data: piece });
        }
    }
}
