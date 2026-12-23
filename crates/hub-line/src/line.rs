//! The way between two devices, or between a device and the hub that passes a call on.
//!
//! This is WebRTC without a browser and without SDP: it tries all addresses both sides have and takes the best way
//! (ICE), encrypts what travels (DTLS), resends what got lost, and finds out how much fits through without filling up
//! the buffers of routers, which is what makes calls late.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
    bwe::{Bitrate, BweKind},
    config::{DtlsVersion, Fingerprint},
    format::{Codec, FormatParams},
    ice::IceCreds,
    media::{Frequency, KeyframeRequestKind, MediaKind, Mid},
    net::{Protocol, Receive},
    rtp::{RtpWrite, SeqNo, Ssrc},
};

use crate::{Kind, LineError, Result, pieces::Missing};

/// What two devices tell each other before they can connect. It travels as a signal in the chat: sealed for its members
/// and signed, so nobody else can answer in the name of a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terms {
    name: String,
    password: String,
    fingerprint: String,
    /// Where the device can be reached.
    places: Vec<String>,
    /// These are the addresses of somebody in between, and the device is further away than it looks.
    #[serde(default)]
    is_far: bool,
}

impl Terms {
    /// For a device that reaches this one through somebody who passes everything on, and is at `places`.
    pub fn through(self, places: &[SocketAddr]) -> Self {
        Self { places: written(places), is_far: true, ..self }
    }

    /// What the other device says first when it looks for a way to this one.
    pub fn greeting_from(&self, other: &Self) -> Vec<u8> {
        format!("{}:{}", self.name, other.name).into_bytes()
    }
}

fn written(places: &[SocketAddr]) -> Vec<String> {
    places.iter().filter_map(|place| Some(Candidate::host(*place, "udp").ok()?.to_sdp_string())).collect()
}

/// A stream on a line. A hub passes the streams of many people on over one line, so they are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Lane {
    pub whose: u16,
    pub kind: Kind,
    /// Pieces of pictures that got lost the first time have a lane of their own, so they do not wait behind others.
    pub again: bool,
}

impl Lane {
    fn mid(self) -> Mid {
        Mid::from(format!("{}-{}{}", self.whose, self.kind as u8, u8::from(self.again)).as_str())
    }

    /// The same on both sides. Each lane has two: one for packets and one for padding and what is sent again.
    fn ssrc(self) -> Ssrc {
        let whose = 1 + u32::from(self.whose);
        Ssrc::from(whose << 8 | (self.kind as u32) << 2 | u32::from(self.again) << 1)
    }

    fn second(self) -> Ssrc {
        Ssrc::from(*self.ssrc() | 1)
    }

    fn of(ssrc: Ssrc) -> Option<Self> {
        let whose = u16::try_from((*ssrc >> 8).checked_sub(1)?).ok()?;
        let kind = Kind::ALL.into_iter().find(|kind| *kind as u32 == (*ssrc & 0xff) >> 2)?;
        Some(Self { whose, kind, again: *ssrc & 2 != 0 })
    }
}

#[derive(Debug)]
pub enum Step {
    /// Nothing to do until then, unless something arrives or is sent.
    Wait(Instant),
    Transmit {
        from: SocketAddr,
        to: SocketAddr,
        data: Vec<u8>,
    },
    Connected,
    /// Nothing gets through. The line keeps trying, and says [`Step::Connected`] when it does again.
    Interrupted,
    Arrived {
        lane: Lane,
        time: u32,
        data: Vec<u8>,
    },
    /// So many bits per second fit through.
    Room(u32),
    /// Somebody needs a picture that they can begin with.
    WholeWanted(Lane),
    /// Somebody misses these pieces.
    Wanted(Lane, Vec<Missing>),
    Health(Health),
}

/// How the line is doing, about once a second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Health {
    /// How long there and back takes.
    pub round_trip: Option<Duration>,
    /// The share of our packets that got lost, from 0 to 1.
    pub loss: f32,
}

/// Kinds of packets. What is in them is sealed, so the names of the codecs mean nothing.
const SOUND: (u8, u8) = (96, 97);
const PICTURE: (u8, u8) = (98, 99);

/// What a line has room for before anybody measured it. It takes less than a second to find out that there is more, and
/// much longer to drain a line that was given too much.
pub const FIRST_GUESS: u32 = 1_500_000;

/// The same between two devices in one network.
const FIRST_GUESS_NEAR: u32 = 12_000_000;

/// How long a line looks for more room than it needs, see [`Line::look_for`].
const FIRST: Duration = Duration::from_millis(1000);
/// How often it looks for more in the first seconds, and later.
const OFTEN: Duration = Duration::from_millis(600);
const BEGINNING: Duration = Duration::from_secs(8);
const LATER: Duration = Duration::from_secs(4);

/// Whether two addresses look like the same network. A wrong answer only makes the beginning of a call a little worse.
fn is_near(one: SocketAddr, other: SocketAddr) -> bool {
    match (one.ip(), other.ip()) {
        (IpAddr::V4(one), IpAddr::V4(other)) => {
            (one.is_private() || one.is_loopback()) && one.octets()[..3] == other.octets()[..3]
        }
        (IpAddr::V6(one), IpAddr::V6(other)) => one.octets()[..8] == other.octets()[..8],
        _ => false,
    }
}

pub struct Line {
    rtc: Rtc,
    /// The one that called. Settles who begins each step, which both sides have to agree on.
    starts: bool,
    is_near: bool,
    sending: BTreeSet<Lane>,
    receiving: BTreeSet<Lane>,
    numbers: BTreeMap<Lane, SeqNo>,
    places: Vec<SocketAddr>,
    steps: VecDeque<Step>,
    /// From where the other device said hello.
    greeted: Vec<SocketAddr>,
    /// What came from there before this end was sure that it reaches that place as well.
    early: Vec<Early>,
    wants: u32,
    first_look: u32,
    room: u32,
    looks: Option<Looks>,
}

/// How a line finds out that more fits through than it thought.
struct Looks {
    begun: Instant,
    next: Instant,
    /// Wanting a little more than before is what makes WebRTC look.
    count: u32,
}

struct Early {
    from: SocketAddr,
    to: SocketAddr,
    data: Box<[u8]>,
}

/// More does not come before both ends are sure.
const MOST_EARLY: usize = 8;

/// The first packets of the encryption (RFC 7983).
fn is_handshake(data: &[u8]) -> bool {
    matches!(data.first(), Some(20..=63))
}

impl Line {
    pub fn new(now: Instant, places: &[SocketAddr], starts: bool) -> Self {
        let mut config = RtcConfig::new()
            .clear_codecs()
            .set_rtp_mode(true)
            .set_dtls_version(DtlsVersion::Dtls13)
            .enable_bwe(Some(Bitrate::from(u64::from(FIRST_GUESS))))
            .set_send_buffer_audio(100)
            .set_send_buffer_video(4000)
            .set_stats_interval(Some(Duration::from_secs(1)));
        for ((first, again), codec) in [(SOUND, Codec::Opus), (PICTURE, Codec::H264)] {
            let (rate, channels) = match codec {
                Codec::Opus => (Frequency::FORTY_EIGHT_KHZ, Some(2)),
                _ => (Frequency::NINETY_KHZ, None),
            };
            let format = FormatParams::default();
            config.codec_config().add_config(first.into(), Some(again.into()), codec, rate, channels, format);
        }
        let mut rtc = config.build(now);
        for place in places {
            match Candidate::host(*place, "udp") {
                Ok(candidate) => _ = rtc.add_local_candidate(candidate),
                Err(error) => tracing::debug!("An address cannot be used for calls: {error}"),
            }
        }
        let mut direct = rtc.direct_api();
        direct.set_ice_controlling(starts);
        // Each side tells the other when every packet arrived, to find out how much fits through.
        direct.enable_twcc_feedback();
        Self {
            rtc,
            starts,
            is_near: false,
            sending: BTreeSet::new(),
            receiving: BTreeSet::new(),
            numbers: BTreeMap::new(),
            places: places.to_vec(),
            steps: VecDeque::new(),
            greeted: Vec::new(),
            early: Vec::new(),
            wants: 0,
            first_look: 0,
            room: FIRST_GUESS,
            looks: None,
        }
    }

    /// Everything that a stream of a device needs, on both ends.
    pub fn lanes(whose: u16, kind: Kind) -> impl Iterator<Item = Lane> {
        [false, true].into_iter().filter(move |again| !again || kind.is_picture()).map(move |again| Lane {
            whose,
            kind,
            again,
        })
    }

    /// What the hub sends to one device of another one.
    pub fn lanes_of(whose: u16) -> impl Iterator<Item = Lane> {
        let kinds = [Kind::Voice, Kind::Camera, Kind::Screen, Kind::ScreenSound, Kind::Small];
        kinds.into_iter().flat_map(move |kind| Self::lanes(whose, kind))
    }

    pub fn terms(&mut self) -> Terms {
        let direct = self.rtc.direct_api();
        let IceCreds { ufrag: name, pass: password } = direct.local_ice_credentials();
        let fingerprint = direct.local_dtls_fingerprint().to_string();
        Terms { name, password, fingerprint, places: written(&self.places), is_far: false }
    }

    /// Whether both ends seem to be in the same network. Known once they agreed.
    pub fn is_near(&self) -> bool {
        self.is_near
    }

    /// Begins to connect. Only once for each line.
    pub fn agree(&mut self, theirs: &Terms) -> Result<()> {
        let fingerprint: Fingerprint =
            theirs.fingerprint.parse().map_err(|_| LineError::Terms("its fingerprint makes no sense"))?;
        for place in theirs.places.iter().take(32) {
            self.reach(place);
        }
        let theirs_are = theirs.places.iter().filter_map(|place| Candidate::from_sdp_string(place).ok());
        let mut theirs_are = theirs_are.map(|place| place.addr());
        self.is_near = !theirs.is_far && theirs_are.any(|place| self.places.iter().any(|mine| is_near(*mine, place)));
        if self.is_near {
            self.rtc.bwe().reset(Bitrate::from(u64::from(FIRST_GUESS_NEAR)));
        }
        let mut direct = self.rtc.direct_api();
        direct.set_remote_ice_credentials(IceCreds { ufrag: theirs.name.clone(), pass: theirs.password.clone() });
        direct.set_remote_fingerprint(fingerprint);
        direct.start_dtls(self.starts)?;
        Ok(())
    }

    /// Another address of the other device.
    pub fn reach(&mut self, place: &str) {
        match Candidate::from_sdp_string(place) {
            Ok(place) => self.rtc.add_remote_candidate(place),
            Err(error) => tracing::debug!("The other device has an address that makes no sense: {error}"),
        }
    }

    /// Both sides call this before anything is sent on a lane.
    pub fn expect(&mut self, lane: Lane) {
        if self.receiving.insert(lane) {
            self.declare(lane);
            let mut direct = self.rtc.direct_api();
            let stream = direct.expect_stream_rx(lane.ssrc(), Some(lane.second()), lane.mid(), None);
            // WebRTC only remembers the last hundred packets, which is a twentieth of a second for good pictures. So
            // `pieces` finds out what is missing by itself, and knows better what is still worth asking for.
            stream.suppress_nack(lane.kind.is_picture());
        }
    }

    pub fn open(&mut self, lane: Lane) {
        if self.sending.insert(lane) {
            self.declare(lane);
            let mut direct = self.rtc.direct_api();
            let stream = direct.declare_stream_tx(lane.ssrc(), Some(lane.second()), lane.mid(), None);
            let kept = if lane.kind.is_picture() { 4000 } else { 100 };
            // A line that loses a lot needs a lot sent again. The estimate of what fits through counts that in.
            stream.set_rtx_cache(kept, Duration::from_secs(1), Some(0.5));
        }
    }

    fn declare(&mut self, lane: Lane) {
        if self.rtc.media(lane.mid()).is_none() {
            let kind = if lane.kind.is_picture() { MediaKind::Video } else { MediaKind::Audio };
            self.rtc.direct_api().declare_media(lane.mid(), kind);
        }
    }

    /// Sends a packet. `time` is when it was recorded: in samples for sound, in 90,000ths of a second for pictures.
    pub fn send(&mut self, now: Instant, lane: Lane, time: u32, last: bool, data: Vec<u8>) {
        let number = self.numbers.entry(lane).or_insert_with(|| SeqNo::from(0));
        let kind = if lane.kind.is_picture() { PICTURE.0 } else { SOUND.0 };
        let packet = RtpWrite::new(kind.into(), number.inc(), time, now, data).marker(last).nackable(true);
        match self.rtc.direct_api().stream_tx(&lane.ssrc()) {
            Some(stream) => stream.write_rtp(packet),
            None => tracing::debug!("{lane:?} is not open"),
        }
    }

    /// Asks for pieces of pictures that did not arrive.
    pub fn ask_for(&mut self, lane: Lane, missing: &[Missing]) {
        self.rtc.direct_api().send_app_specific_feedback(lane.ssrc(), lane.ssrc(), Missing::write(missing));
    }

    /// Whether to ask again for lost sound. Only makes sense when that is quick enough to still be of use.
    pub fn ask_again(&mut self, lane: Lane, ask: bool) {
        if let Some(stream) = self.rtc.direct_api().stream_rx(&lane.ssrc()) {
            stream.suppress_nack(!ask);
        }
    }

    /// How long the oldest packet has been waiting to be sent.
    pub fn waits(&mut self, now: Instant, lane: Lane) -> Duration {
        let mut direct = self.rtc.direct_api();
        let first = direct.stream_tx(&lane.ssrc()).and_then(|stream| stream.queue_info()?.first_unsent());
        first.map_or(Duration::ZERO, |first| now.saturating_duration_since(first))
    }

    /// How much would be sent if everything fitted, in bits per second. The line only looks for that much room.
    pub fn want(&mut self, bits: u32) {
        self.wants = bits;
        self.look();
    }

    /// Looks for this much in the beginning, even if less is wanted yet. A camera needs a moment to start, and the first
    /// look decides how good its picture is for many seconds.
    pub fn look_for(&mut self, bits: u32) {
        self.first_look = bits;
        self.look();
    }

    fn look(&mut self) {
        let (is_new, count) =
            self.looks.as_ref().map_or((true, 0), |looks| (looks.next < looks.begun + FIRST, looks.count));
        let wants = if is_new { self.wants.max(self.first_look) } else { self.wants };
        self.rtc.bwe().set_bitrate(Bitrate::ZERO, Bitrate::from(u64::from(wants) + u64::from(count)));
    }

    /// Looks again as long as less fits than is wanted. By itself, WebRTC only does that after many seconds, and what the
    /// first look finds is often far too little.
    fn look_again(&mut self, now: Instant) {
        if self.looks.is_none() && self.rtc.is_connected() {
            self.looks = Some(Looks { begun: now, next: now + OFTEN, count: 0 });
        }
        if let Some(looks) = self.looks.as_mut().filter(|looks| now >= looks.next) {
            looks.next = now + if now < looks.begun + BEGINNING { OFTEN } else { LATER };
            looks.count += u32::from(self.room < self.wants);
            self.look();
        }
    }

    pub fn ask_for_whole(&mut self, lane: Lane) {
        if let Some(stream) = self.rtc.direct_api().stream_rx(&lane.ssrc()) {
            stream.request_keyframe(KeyframeRequestKind::Pli);
        }
    }

    /// Whether a packet belongs to this line and not to another one that shares its socket.
    pub fn is_for(&self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> bool {
        let accepts = |packet| self.rtc.accepts(&Input::Receive(now, packet));
        Receive::new(Protocol::Udp, from, to, data).is_ok_and(accepts) || self.is_early(from, data)
    }

    fn is_early(&self, from: SocketAddr, data: &[u8]) -> bool {
        is_handshake(data) && self.greeted.contains(&from)
    }

    /// Something arrived from the network. What makes no sense is ignored, because anybody can send anything.
    pub fn arrived(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> Result<()> {
        if !self.take(now, from, to, data)? {
            // The one that starts is sure a moment earlier. If this got lost, it would only be sent again a second later.
            if self.is_early(from, data) && self.early.len() < MOST_EARLY {
                self.early.push(Early { from, to, data: data.into() });
            }
            return Ok(());
        }
        if !is_handshake(data) && !self.rtc.is_connected() {
            if !self.greeted.contains(&from) && self.greeted.len() < MOST_EARLY {
                self.greeted.push(from);
            }
            for Early { from, to, data } in std::mem::take(&mut self.early) {
                if !self.take(now, from, to, &data)? {
                    self.early.push(Early { from, to, data });
                }
            }
        }
        Ok(())
    }

    fn take(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> Result<bool> {
        let Ok(packet) = Receive::new(Protocol::Udp, from, to, data) else { return Ok(false) };
        let input = Input::Receive(now, packet);
        let accepts = self.rtc.accepts(&input);
        if accepts {
            self.rtc.handle_input(input)?;
            self.settle()?;
        }
        Ok(accepts)
    }

    pub fn tick(&mut self, now: Instant) -> Result<()> {
        self.look_again(now);
        self.rtc.handle_input(Input::Timeout(now))?;
        self.settle()
    }

    /// WebRTC forgets what one input led to when the next comes, so all of it is put aside at once.
    fn settle(&mut self) -> Result<()> {
        loop {
            match self.poll()? {
                Step::Wait(_) => return Ok(()),
                step => self.steps.push_back(step),
            }
        }
    }

    /// What to do next. Has to be asked again until it says [`Step::Wait`].
    pub fn step(&mut self) -> Result<Step> {
        self.steps.pop_front().map_or_else(|| self.poll(), Ok)
    }

    fn poll(&mut self) -> Result<Step> {
        loop {
            let event = match self.rtc.poll_output()? {
                Output::Timeout(until) => return Ok(Step::Wait(until)),
                Output::Transmit(packet) => {
                    let (from, to) = (packet.source, packet.destination);
                    return Ok(Step::Transmit { from, to, data: packet.contents.into() });
                }
                Output::Event(event) => event,
            };
            return Ok(match event {
                Event::Connected => Step::Connected,
                Event::IceConnectionStateChange(IceConnectionState::Disconnected) => Step::Interrupted,
                Event::IceConnectionStateChange(IceConnectionState::Connected | IceConnectionState::Completed)
                    if self.rtc.is_connected() =>
                {
                    Step::Connected
                }
                Event::RtpPacket(packet) => {
                    let Some(lane) = Lane::of(packet.header.ssrc) else { continue };
                    Step::Arrived { lane, time: packet.header.timestamp, data: packet.payload.to_vec() }
                }
                Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                    self.room = estimate.as_u64().min(u64::from(u32::MAX)) as u32;
                    Step::Room(self.room)
                }
                Event::AppSpecificFeedback(asked) => match Lane::of(asked.media_ssrc) {
                    Some(lane) => Step::Wanted(lane, Missing::read(&asked.payload).collect()),
                    None => continue,
                },
                Event::KeyframeRequest(request) => match self.sending.iter().find(|lane| lane.mid() == request.mid) {
                    Some(lane) => Step::WholeWanted(*lane),
                    None => continue,
                },
                Event::PeerStats(stats) => {
                    let way = stats.selected_candidate_pair.and_then(|pair| pair.current_round_trip_time);
                    let round_trip = stats.rtt.or(way);
                    Step::Health(Health { round_trip, loss: stats.egress_loss_fraction.unwrap_or(0.) })
                }
                _ => continue,
            });
        }
    }
}
