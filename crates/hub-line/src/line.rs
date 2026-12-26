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
    rtp::{RtpPacket, RtpWrite, SeqNo, Ssrc},
};

use crate::{
    Kind, LineError, Result,
    again::{self, Gaps, Heard, Said},
    jam::{CALM, Peek, Peeked, Report, Watch},
    pieces::Missing,
    spare::{Mended, Mender, Spares},
};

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
    /// What got lost the first time has a lane of its own, so it does not wait behind other things.
    pub again: bool,
}

impl Lane {
    fn mid(self) -> Mid {
        Mid::from(format!("{}-{}{}", self.whose, self.kind as u8, u8::from(self.again)).as_str())
    }

    /// The same on both sides.
    fn ssrc(self) -> Ssrc {
        let whose = 1 + u32::from(self.whose);
        Ssrc::from(whose << 8 | (self.kind as u32) << 2 | u32::from(self.again) << 1)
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
    /// A moment ago more was sent than fits, so much of it did not arrive. That says nothing about what gets lost later.
    pub jammed: bool,
}

/// Kinds of packets. What is in them is sealed, so the names of the codecs mean nothing.
const SOUND: u8 = 96;
const PICTURE: u8 = 98;

/// What a line has room for before anybody measured it. It takes less than a second to find out that there is more, and
/// much longer to drain a line that was given too much.
pub const FIRST_GUESS: u32 = 1_500_000;

/// The same between two devices in one network.
const FIRST_GUESS_NEAR: u32 = 12_000_000;

/// The share of a slow line that is used. Something has to be left over, or things would begin to wait again.
const SPARE: f64 = 0.85;
/// ...and so much is, whatever WebRTC thinks.
const LEAST_SURE: f64 = 0.7;
/// A jam should be over after about this long.
const PASSES: Duration = Duration::from_millis(300);
/// No line is so slow that less than this fits.
const LEAST: u32 = 24_000;
/// Enough for a voice and nothing else.
const VOICE_ONLY: u32 = 100_000;

/// When asking for a lost piece of a voice takes longer than this, the packets after it bring it sooner.
const SHORT: Duration = Duration::from_millis(30);

/// When asking for a lost piece of a picture takes longer than this, it needs spare ones.
const QUICK: Duration = Duration::from_millis(120);
/// ...and also when more than this share gets lost.
const FEW: f64 = 0.04;

/// How long a line looks for more room than it needs, see [`Line::look_for`].
const FIRST: Duration = Duration::from_millis(1000);
/// How often it looks for more in the first seconds, and later.
const OFTEN: Duration = Duration::from_millis(600);
const BEGINNING: Duration = Duration::from_secs(8);
const LATER: Duration = Duration::from_secs(4);

/// After a jam a line is careful: it only peeks whether there is more room now, and looks closer if that seems to be so.
/// When that was in vain it waits twice as long before the next time, because every look delays the voice a little on a
/// slow line. In case peeking tells nothing, it also looks after the longest pause.
const REST: Duration = Duration::from_secs(2);
const PAUSES: (Duration, Duration) = (Duration::from_secs(4), Duration::from_secs(30));
/// How long a careful look takes, and when it is clear what came of it.
const GLANCE: Duration = Duration::from_millis(20);
const CLEAR: Duration = Duration::from_millis(1000);
const SOON: Duration = Duration::from_millis(250);
/// Addresses need so many bytes a packet on the way...
const ADDRESSES: usize = 28;
/// ...and this is all there is around what is sent.
const AROUND: usize = ADDRESSES + 36;
/// Where the other end says that there is a jam.
const JAMS: Lane = Lane { whose: 0, kind: Kind::Word, again: false };
/// Words are said again by those who say them, so what looks for more room can use that lane.
const PEEKS: Lane = Lane { whose: 0, kind: Kind::Word, again: true };
/// How often a line that became slow is asked whether it has become better, and what counts as better.
const PEEK: Duration = Duration::from_millis(1000);
const BETTER: f64 = 1.5;
/// ...and how many have to say the same before a line believes that a little more fits than it thought.
const AGREE: usize = 3;

/// If more than this gets lost, and so much more than usual, then it may be because too much is sent.
const LOSES: f64 = 0.05;
const LOSES_MORE: f64 = 1.5;
const LOSES_MANY: f64 = 0.1;
const LOSES_SOME: f64 = 0.01;
/// A voice is said twice if there is so much room, the second time after so long. Things get lost together, but rarely
/// for so long.
const REPEATS_FROM: u32 = 800_000;
const REPEAT: Duration = Duration::from_millis(30);
/// After so long it is clear whether less gets lost when less is sent.
const TRIAL: Duration = Duration::from_millis(1300);
/// If more gets lost again so soon after a trial, and less in the next one, then it was no chance.
const DOUBTS: Duration = Duration::from_secs(5);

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
    measured: bool,
    /// How many times as much was sent as what was new when somebody heard of the room the last time.
    told: f64,
    looks: Option<Looks>,
    now: Instant,
    ends_there: bool,
    /// Whether everything that arrives is late.
    watch: Watch,
    /// What was sent piles up on the way.
    jammed: Option<Jammed>,
    /// Until when what gets lost is because of a jam.
    recovers: Option<Instant>,
    round_trip: Option<Duration>,
    /// Sound that is missing here, and what was said here, in case the other end misses it.
    gaps: BTreeMap<Lane, Gaps>,
    said: BTreeMap<Lane, Said>,
    heard: BTreeMap<Lane, Heard>,
    /// What is said a second time soon.
    repeats: VecDeque<(Instant, Lane, u32, Vec<u8>)>,
    careful: Option<Careful>,
    sent: Sent,
    /// When the other end said the last time that nothing waits.
    calm: Option<Instant>,
    losses: Losses,
    spares: BTreeMap<Lane, Spares>,
    menders: BTreeMap<Lane, Mender>,
    peeked: Peeked,
    /// Some of what was sent a moment ago, to be sent once more. Only while the encryption begins.
    twice: VecDeque<(Instant, Step)>,
}

/// How much was sent in the last moments.
struct Sent {
    since: Instant,
    bytes: usize,
    /// Those of them that were sent for the first time.
    new: usize,
    /// How many times as much is sent as what is new, on average.
    times: f64,
    /// In bits a second, in the two moments before.
    rates: [f64; 2],
}

/// Some lines lose things all the time, however little is sent. Others lose what does not fit. Only sending less for a
/// moment tells which it is.
#[derive(Default)]
struct Losses {
    /// The share that gets lost at the moment. Rises quickly and falls slowly.
    now: f64,
    /// The share that gets lost on average.
    usual: f64,
    /// The same before it became much.
    before: f64,
    were_much: bool,
    trial: Option<Trial>,
    /// When less got lost with less. That can be chance.
    helped: Option<Instant>,
    /// Trials are in vain where things get lost all the time, so there are fewer and fewer of them.
    pause: Option<(Instant, Duration)>,
    climb: Option<Climb>,
}

/// After less got lost with less, there is a little more every now and then, until something gets lost again. What looks
/// for more room otherwise sends many packets at once, and on such a line they get lost.
struct Climb {
    next: Instant,
    pause: Duration,
    /// What was fine.
    good: u32,
    /// What was too much.
    top: u32,
}

struct Trial {
    since: Instant,
    lost: f64,
    /// How much was sent before.
    room: u32,
    /// What got lost since, and how often somebody said so.
    now: (f64, u32),
}

struct Jammed {
    since: Instant,
    /// It should be over by then, in case nobody says so.
    until: Instant,
    /// What the line had room for before.
    before: u32,
    /// What it has room for now. `None` as long as this is only a guess.
    fits: Option<u32>,
}

struct Careful {
    /// When to look the next time, or before that if a peek shows more room.
    next: Instant,
    soonest: Instant,
    peek: Instant,
    pause: Duration,
    seemed_better: bool,
    /// What the last peeks said, the newest last.
    peeks: VecDeque<u32>,
    /// When it looked for more room, and how much there was.
    looked: Option<(Instant, u32)>,
    /// All that fitted during the last jam.
    fits: u32,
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

/// All packets of a handshake have to arrive before anybody hears anything, and if one gets lost, the encryption only
/// tries again after a second. They are few and small, so they are sent twice, but not at once: things get lost together.
const AGAIN: Duration = Duration::from_millis(30);

/// More does not come before both ends are sure.
const MOST_EARLY: usize = 8;

/// The first packets of the encryption (RFC 7983).
fn is_handshake(data: &[u8]) -> bool {
    matches!(data.first(), Some(20..=63))
}

impl Careful {
    fn new(now: Instant, fits: u32, pause: Duration) -> Self {
        let mut careful = Self {
            next: now,
            soonest: now,
            peek: now,
            pause,
            seemed_better: false,
            peeks: VecDeque::new(),
            looked: None,
            fits,
        };
        careful.rest(now);
        careful
    }

    fn rest(&mut self, now: Instant) {
        (self.next, self.soonest, self.peek) = (now + PAUSES.1, now + REST, now + REST);
    }
}

impl Sent {
    const MOMENT: Duration = Duration::from_millis(500);

    fn add(&mut self, now: Instant, bytes: usize, is_new: bool) {
        self.pass(now);
        self.bytes += bytes;
        self.new += if is_new { bytes } else { 0 };
    }

    fn pass(&mut self, now: Instant) {
        let took = now - self.since;
        if took >= Self::MOMENT {
            self.rates = [self.bytes as f64 * 8. / took.as_secs_f64(), self.rates[0]];
            if self.new > 0 {
                self.times += ((self.bytes as f64 / self.new as f64).min(2.) - self.times) / 2.;
            }
            (self.since, self.bytes, self.new) = (now, 0, 0);
        }
    }

    fn most(&mut self, now: Instant) -> f64 {
        self.pass(now);
        self.rates[0].max(self.rates[1])
    }
}

/// Packets with sound, pictures or nothing at all are numbered, reports are not (RFC 5761).
fn is_numbered(data: &[u8]) -> bool {
    matches!(data, [128..=191, kind, ..] if !(64..96).contains(&(kind & 0x7f)))
}

impl Line {
    pub fn new(now: Instant, places: &[SocketAddr], starts: bool) -> Self {
        let mut config = RtcConfig::new()
            .clear_codecs()
            .set_rtp_mode(true)
            .set_dtls_version(DtlsVersion::Dtls13)
            .enable_bwe(Some(Bitrate::from(u64::from(FIRST_GUESS))))
            // Otherwise it says how much fitted on average in the last three seconds, which is far too late on a line that
            // has just become slow.
            .set_bwe_smoothing(false)
            .set_send_buffer_audio(100)
            .set_send_buffer_video(4000)
            .set_stats_interval(Some(Duration::from_secs(1)))
            // What they say is known already, and on a slow line they would take the room of a voice.
            .set_rtcp_report_interval_audio(Duration::from_secs(5))
            .set_rtcp_report_interval_video(Duration::from_secs(5));
        for (kind, codec) in [(SOUND, Codec::Opus), (PICTURE, Codec::H264)] {
            let (rate, channels) = match codec {
                Codec::Opus => (Frequency::FORTY_EIGHT_KHZ, Some(2)),
                _ => (Frequency::NINETY_KHZ, None),
            };
            let format = FormatParams::default();
            config.codec_config().add_config(kind.into(), None, codec, rate, channels, format);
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
            measured: false,
            told: 1.,
            looks: None,
            now,
            watch: Watch::default(),
            jammed: None,
            recovers: None,
            round_trip: None,
            gaps: BTreeMap::new(),
            said: BTreeMap::new(),
            heard: BTreeMap::new(),
            repeats: VecDeque::new(),
            careful: None,
            ends_there: false,
            sent: Sent { since: now, bytes: 0, new: 0, times: 1., rates: [0.; 2] },
            calm: None,
            losses: Losses::default(),
            spares: BTreeMap::new(),
            menders: BTreeMap::new(),
            peeked: Peeked::default(),
            twice: VecDeque::new(),
        }
    }

    /// Everything that a stream of a device needs, on both ends.
    pub fn lanes(whose: u16, kind: Kind) -> impl Iterator<Item = Lane> {
        [false, true].into_iter().map(move |again| Lane { whose, kind, again })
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
            // What got lost is asked for elsewhere: pictures in `pieces`, which knows best what is still worth asking for, and
            // sound in `again`.
            direct.expect_stream_rx(lane.ssrc(), None, lane.mid(), None).suppress_nack(true);
        }
    }

    pub fn open(&mut self, lane: Lane) {
        if self.sending.insert(lane) {
            self.declare(lane);
            let mut direct = self.rtc.direct_api();
            direct.declare_stream_tx(lane.ssrc(), None, lane.mid(), None);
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
        let lost = self.loses_pictures();
        let number = self.numbers.entry(lane).or_insert_with(|| SeqNo::from(0));
        let kind = if lane.kind.is_picture() { PICTURE } else { SOUND };
        self.sent.add(now, data.len() + AROUND, !lane.again);
        let number = number.inc();
        let spares = if lane.kind.is_picture() && !lane.again {
            self.spares.entry(lane).or_default().sent(*number as u16, time, &data, last, lost)
        } else {
            Vec::new()
        };
        if lane.kind.is_sound() && !lane.again {
            self.said.entry(lane).or_default().keep(*number as u16, time, &data);
            if self.is_worth_repeating() {
                self.repeats.push_back((now + REPEAT, Lane { again: true, ..lane }, time, data.clone()));
            }
        }
        let packet = RtpWrite::new(kind.into(), number, time, now, data).marker(last).nackable(false);
        match self.rtc.direct_api().stream_tx(&lane.ssrc()) {
            Some(stream) => stream.write_rtp(packet),
            None => tracing::debug!("{lane:?} is not open"),
        }
        // Among what is sent again, only spare packets are the last of something.
        spares.into_iter().for_each(|spare| self.send(now, Lane { again: true, ..lane }, time, true, spare));
    }

    /// The other end looks at the pictures itself. Nobody passes them on.
    pub fn ends_there(&mut self) {
        self.ends_there = true;
    }

    /// The share of the packets of pictures that gets lost and needs spare ones. When only a few get lost and the way is
    /// short, asking for them is quick enough, because pictures wait a moment anyway to come evenly. Then all the room is
    /// for what is new. If somebody else passes them on, that takes twice as long.
    fn loses_pictures(&self) -> f64 {
        let is_quick = self.round_trip.is_some_and(|trip| trip < QUICK);
        let is_rare = self.losses.usual < FEW && self.losses.now < FEW * 4.;
        if is_quick && is_rare && self.ends_there { 0. } else { self.losses.now }
    }

    /// Whether to say everything twice: things get lost, asking for them would take too long, and there is plenty of room.
    fn is_worth_repeating(&self) -> bool {
        self.losses.now > LOSES_SOME
            && self.room > REPEATS_FROM
            && self.jammed.is_none()
            && self.round_trip.is_none_or(|trip| trip >= SHORT)
    }

    /// Sends a piece of a picture that got lost once more. Where so much gets lost it may well happen again, so it goes
    /// twice, but not at once: things get lost together.
    pub fn send_again(&mut self, now: Instant, lane: Lane, pieces: Vec<(u32, Vec<u8>)>) {
        let times = if self.losses.now > LOSES_MANY { 2 } else { 1 };
        for (time, piece) in std::iter::repeat_n(&pieces, times).flatten() {
            self.send(now, Lane { again: true, ..lane }, *time, false, piece.clone());
        }
    }

    /// How long after a picture the packets come that may still make it whole.
    pub fn tail(&self, now: Instant, lane: Lane) -> Duration {
        let mender = self.menders.get(&Lane { again: false, ..lane });
        mender.map_or(Duration::ZERO, |mender| mender.tail(now)).max(self.watch.shuffle())
    }

    /// Asks for pieces of pictures that did not arrive.
    pub fn ask_for(&mut self, lane: Lane, missing: &[Missing]) {
        self.rtc.direct_api().send_app_specific_feedback(lane.ssrc(), lane.ssrc(), Missing::write(missing));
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
        let looks = |careful: &Careful| careful.looked.is_some_and(|(at, _)| self.now < at + GLANCE);
        let looks = self.careful.as_ref().is_none_or(looks);
        let wants = if looks { u64::from(wants) + u64::from(count) } else { 0 };
        self.rtc.bwe().set_bitrate(Bitrate::ZERO, Bitrate::from(wants));
    }

    /// Looks again as long as less fits than is wanted. By itself, WebRTC only does that after many seconds, and what the
    /// first look finds is often far too little.
    fn look_again(&mut self, now: Instant) {
        if self.looks.is_none() && self.rtc.is_connected() {
            self.looks = Some(Looks { begun: now, next: now + OFTEN, count: 0 });
        }
        if self.jammed.is_some() {
            return;
        }
        if let Some(careful) = &mut self.careful {
            match careful.looked {
                Some((at, _)) if now < at + GLANCE => return,
                // As long as each look finds more, the next one follows soon.
                Some((at, before)) if now < at + CLEAR && (now < at + SOON || self.room <= before / 4 * 5) => {}
                Some((_, before)) => {
                    careful.looked = None;
                    if self.room > before / 4 * 5 {
                        (careful.next, careful.pause) = (now, PAUSES.0);
                    } else {
                        (careful.next, careful.soonest) = (now + PAUSES.1, now + careful.pause);
                        careful.pause = (careful.pause * 2).min(PAUSES.1);
                    }
                }
                None if self.room >= self.wants => self.careful = None,
                None if now >= careful.next => {
                    careful.looked = Some((now, self.room));
                    if let Some(looks) = &mut self.looks {
                        looks.count += 1;
                    }
                }
                None => {
                    if now >= careful.peek {
                        careful.peek = now + PEEK;
                        let packets = Peek::packets(careful.fits.min(self.room), AROUND);
                        let which = self.numbers.get(&PEEKS).map_or(0, |number| **number as u32);
                        packets.for_each(|packet| self.send(now, PEEKS, which, false, packet));
                    }
                    return;
                }
            }
            self.look();
        } else if let Some(looks) = self.looks.as_mut().filter(|looks| now >= looks.next) {
            looks.next = now + if now < looks.begun + BEGINNING { OFTEN } else { LATER };
            looks.count += u32::from(self.room < self.wants);
            self.look();
        }
    }

    /// What to make of it when WebRTC thinks that so much fits.
    fn believe(&mut self, estimate: u32) -> bool {
        if !std::mem::replace(&mut self.measured, true) {
            // Until now it was only a guess.
            self.room = estimate;
            return true;
        }
        if self.jammed.as_ref().is_some_and(|jammed| jammed.fits.is_some()) {
            return false;
        }
        if estimate >= self.room {
            let looks = self.careful.as_ref().is_some_and(|careful| careful.looked.is_some());
            let most = match &mut self.careful {
                // The line has become better.
                Some(careful) if looks && estimate / 5 * 4 > careful.fits => {
                    careful.fits = u32::MAX;
                    u32::MAX
                }
                // What did not fit a moment ago does not fit now either.
                Some(careful) => (f64::from(careful.fits) * SPARE) as u32,
                None => u32::MAX,
            };
            let is_more = estimate.min(most) > self.room;
            self.room = self.room.max(estimate.min(most));
            return is_more;
        }
        // When packets come a little later than before, WebRTC believes that no more fits than what was sent just then. That
        // is right if all the room was used. If only a voice was sent there would be no room for pictures for a long time.
        // And on some lines packets are late all the time without waiting for each other.
        // What fitted during a jam still fits. If not, there will be another one, and it says so sooner.
        let least = self.careful.as_ref().filter(|careful| careful.fits < u32::MAX);
        let estimate = estimate.max(least.map_or(0, |careful| (f64::from(careful.fits) * LEAST_SURE) as u32));
        if estimate >= self.room {
            return false;
        }
        // At home nearly every line is fine, so nobody has to say so first.
        let unknown = self.is_near && self.careful.is_none();
        let is_calm = self.calm.map_or(unknown, |at| self.now < at + CALM * 5 / 2);
        if !is_calm && self.sent.most(self.now) * 1.5 > f64::from(self.room) {
            self.room = estimate;
            return true;
        }
        if estimate < self.room / 4 * 3 {
            // It also decides how fast packets leave.
            self.rtc.bwe().reset(Bitrate::from(u64::from(self.room)));
        }
        false
    }

    /// The other end says how things arrive there.
    fn heard(&mut self, now: Instant, report: Report) {
        match report {
            Report::Jam { waits, fits } => self.jam(now, waits, fits),
            Report::Over => self.jam_is_over(now),
            Report::Calm { lost } => {
                self.calm = Some(now);
                let lost = f64::from(lost) / 100.;
                self.losses.now += (lost - self.losses.now) * if lost > self.losses.now { 0.5 } else { 0.05 };
                self.loses(now, lost);
            }
            Report::Peeked { fits } => self.peeked(now, fits),
        }
    }

    /// So many bits a second seem to fit through.
    fn peeked(&mut self, now: Instant, fits: u32) {
        let Some(careful) = self.careful.as_mut().filter(|careful| careful.looked.is_none()) else { return };
        let seems_better = f64::from(fits) > f64::from(careful.fits) * BETTER;
        // Packets that come a little closer to each other by chance look like that as well, but not twice.
        if seems_better && now >= careful.soonest {
            if careful.seemed_better {
                careful.next = now;
            }
            careful.peek = now;
        }
        careful.seemed_better = seems_better;
        // What arrived while everything piled up is sometimes less than what fits, for example because something got lost as
        // well. If several peeks in a row agree on more, that is right.
        careful.peeks.push_back(fits);
        if careful.peeks.len() > AGREE {
            careful.peeks.pop_front();
        }
        if careful.peeks.len() == AGREE {
            careful.fits = careful.fits.max(careful.peeks.iter().copied().min().unwrap_or_default());
        }
        let room = (f64::from(fits.min(careful.fits)) * SPARE) as u32;
        if self.jammed.is_none() && self.losses.trial.is_none() && room > self.room {
            self.room = room;
            self.rtc.bwe().reset(Bitrate::from(u64::from(room)));
            self.say_room();
        }
    }

    /// Nothing waits on the way, but this share of it gets lost.
    fn loses(&mut self, now: Instant, lost: f64) {
        if self.jammed.is_some() || self.recovers.is_some_and(|until| now < until) {
            return;
        }
        let sent = self.sent.most(now);
        let losses = &mut self.losses;
        // Once is chance.
        let is_much = lost > LOSES + losses.usual * LOSES_MORE;
        let was_much = std::mem::replace(&mut losses.were_much, is_much);
        let room = if let Some(trial) = &mut losses.trial {
            if now >= trial.since + CALM {
                trial.now = (trial.now.0 + lost, trial.now.1 + 1);
            }
            if now < trial.since + TRIAL {
                return;
            }
            let (before, much, less) = (trial.room, trial.lost, trial.now.0 / f64::from(trial.now.1));
            tracing::debug!("With less, {:.0} % instead of {:.0} % got lost", less * 100., much * 100.);
            losses.trial = None;
            let helped = less < much / 2.;
            // Where hardly anything got lost before, it is clear. Elsewhere it has to happen twice.
            let is_sure = losses.before < LOSES_SOME || losses.helped.is_some_and(|at| now < at + DOUBTS);
            if helped && is_sure {
                (losses.helped, losses.pause) = (None, None);
                losses.climb = Some(Climb { next: now, pause: PAUSES.0, good: self.room, top: before });
                self.climb(now, false);
                return;
            }
            losses.helped = helped.then_some(now);
            if !helped {
                let pause = losses.pause.map_or(PAUSES.0, |(_, pause)| (pause * 2).min(PAUSES.1));
                losses.pause = Some((now + pause, pause));
                losses.usual = losses.usual.max(less);
            }
            before
        } else {
            if !is_much {
                losses.before = losses.usual;
            }
            losses.usual += (lost - losses.usual) / 10.;
            if losses.climb.is_some() {
                self.climb(now, is_much && was_much);
                return;
            }
            let sent = sent.min(f64::from(self.room));
            let rests = losses.pause.is_some_and(|(until, _)| now < until);
            if !is_much || !was_much || rests || sent < f64::from(VOICE_ONLY) {
                return;
            }
            tracing::debug!("{:.0} % get lost, so now there is less for a moment", lost * 100.);
            losses.trial = Some(Trial { since: now, lost, room: self.room, now: (0., 0) });
            ((sent * (1. - lost) * SPARE) as u32).max(VOICE_ONLY)
        };
        self.room = room;
        self.rtc.bwe().reset(Bitrate::from(u64::from(room)));
        self.say_room();
    }

    fn climb(&mut self, now: Instant, is_too_high: bool) {
        let Some(climb) = &mut self.losses.climb else { return };
        let room = if is_too_high {
            climb.next = now + climb.pause;
            climb.pause = (climb.pause * 2).min(PAUSES.1);
            climb.good
        } else if now < climb.next {
            return;
        } else {
            climb.good = self.room;
            climb.next = now + CLEAR;
            (self.room / 5 * 7).min(climb.top)
        };
        tracing::debug!("Now there are {} kbit/s", room / 1000);
        // If as much as before does fit now, this is an ordinary line again.
        let is_done = room >= climb.top;
        self.careful = (!is_done).then(|| Careful::new(now, (f64::from(room) / SPARE) as u32, PAUSES.1));
        if is_done {
            self.losses.climb = None;
        }
        self.room = room;
        self.rtc.bwe().reset(Bitrate::from(u64::from(room)));
        self.look();
        self.say_room();
    }

    fn jam(&mut self, now: Instant, waits: Duration, all: u32) {
        self.losses.climb = None;
        self.calm = None;
        let fits = (f64::from(all) * SPARE) as u32;
        let jammed = self.jam_begins(now);
        jammed.until = now + waits * 2 + Duration::from_millis(200);
        let fits = fits.min(jammed.before).max(LEAST);
        let is_new = jammed.fits.is_none_or(|before| fits.abs_diff(before) > before / 15);
        if is_new {
            tracing::debug!("A line is jammed for {waits:?}, {} kbit/s fit", fits / 1000);
            jammed.fits = Some(fits);
            self.room = fits;
            let pause = self.careful.as_ref().map_or(PAUSES.0, |careful| careful.pause);
            self.careful = Some(Careful::new(now, all, pause));
            self.look();
            self.rtc.bwe().reset(Bitrate::from(u64::from(fits)));
            // The longer everything waits, the less is sent meanwhile.
            let rest = 1. - waits.as_secs_f64() / PASSES.as_secs_f64();
            self.steps.push_back(Step::Room((f64::from(fits) * rest.max(0.125)) as u32));
        } else if let Some(careful) = &mut self.careful {
            // The longer it lasts the better it is known.
            careful.fits = all;
        }
    }

    /// Everything that arrives is late, and there is much less of it than before. When a connection gets that bad, it is
    /// usually bad both ways, but what the other end says about it comes late as well. So this end makes room already.
    fn guess(&mut self, now: Instant, waits: Duration) {
        let jammed = self.jam_begins(now);
        if jammed.fits.is_none() {
            jammed.until = (now + waits + Duration::from_millis(250)).min(jammed.since + Duration::from_secs(1));
            self.steps.push_back(Step::Room(VOICE_ONLY.min(self.room)));
        }
    }

    fn jam_begins(&mut self, now: Instant) -> &mut Jammed {
        if self.jammed.is_none() {
            let health = Health { round_trip: self.round_trip, loss: 0., jammed: true };
            self.steps.push_back(Step::Health(health));
        }
        let before = self.room;
        self.jammed.get_or_insert(Jammed { since: now, until: now, before, fits: None })
    }

    fn jam_is_over(&mut self, now: Instant) {
        let Some(jammed) = self.jammed.take() else { return };
        self.recovers = Some(now + CLEAR);
        if let Some(fits) = jammed.fits {
            // Meanwhile WebRTC has seen how late everything was, and made it even less.
            self.rtc.bwe().reset(Bitrate::from(u64::from(fits)));
            self.room = fits;
        }
        if let Some(careful) = &mut self.careful {
            careful.rest(now);
        }
        self.say_room();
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

    /// What can be put together now that this came, and whether it was only a spare packet.
    fn mend(&mut self, lane: Lane, packet: &RtpPacket) -> (Vec<Mended>, bool) {
        let mender = self.menders.entry(Lane { again: false, ..lane }).or_default();
        let header = &packet.header;
        match (lane.again, header.marker) {
            (true, true) => (mender.spare(self.now, &packet.payload), true),
            (true, false) => (Vec::new(), false),
            (false, _) => (mender.came(self.now, header.sequence_number, header.timestamp, &packet.payload), false),
        }
    }

    /// The room for what is new. Spare packets and what is sent again need the rest.
    fn for_new(&mut self) -> Step {
        self.told = self.sent.times;
        Step::Room((f64::from(self.room) / self.sent.times) as u32)
    }

    fn say_room(&mut self) {
        let step = self.for_new();
        self.steps.push_back(step);
    }

    /// A packet with sound came. Asks for those that are missing before it if that is quick enough to be of use, and
    /// says in which lane it belongs.
    fn listen(&mut self, lane: Lane, packet: &RtpPacket) -> Lane {
        let first = Lane { again: false, ..lane };
        let gaps = self.gaps.entry(first).or_default();
        // One that was sent again has another number, but it only comes when it was asked for, and is not asked for twice in
        // that time.
        if !lane.again && self.round_trip.is_some_and(|trip| trip < SHORT) {
            let missing = gaps.came(self.now, packet.header.sequence_number, self.watch.shuffle());
            if !missing.is_empty() {
                let mut direct = self.rtc.direct_api();
                direct.send_app_specific_feedback(lane.ssrc(), lane.ssrc(), again::write(&missing));
            }
        }
        first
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
            self.now = now;
            self.watch.came(now, data.len() + ADDRESSES, is_numbered(data));
            self.rtc.handle_input(input)?;
            self.settle()?;
        }
        Ok(accepts)
    }

    pub fn tick(&mut self, now: Instant) -> Result<()> {
        self.now = now;
        if self.jammed.as_ref().is_some_and(|jammed| now >= jammed.until) {
            self.jam_is_over(now);
        }
        while let Some((_, lane, time, data)) = self.repeats.pop_front_if(|(at, ..)| now >= *at) {
            self.send(now, lane, time, true, data);
        }
        while let Some((_, step)) = self.twice.pop_front_if(|(at, _)| now >= *at) {
            self.steps.push_back(step);
        }
        self.sent.pass(now);
        if (self.sent.times - self.told).abs() > 0.05 && self.measured && self.jammed.is_none() {
            self.say_room();
        }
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
                Output::Timeout(until) => {
                    let twice = self.twice.front().map(|(at, _)| *at);
                    let repeat = self.repeats.front().map(|(at, ..)| *at);
                    return Ok(Step::Wait([twice, repeat].into_iter().flatten().fold(until, Instant::min)));
                }
                Output::Transmit(packet) => {
                    let (from, to) = (packet.source, packet.destination);
                    let data = Vec::from(packet.contents);
                    if is_handshake(&data) {
                        let step = Step::Transmit { from, to, data: data.clone() };
                        self.twice.push_back((self.now + AGAIN, step));
                    }
                    return Ok(Step::Transmit { from, to, data });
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
                    let known = &packet.header.ext_vals;
                    if let (Some(sent), Some(number)) = (known.abs_send_time, known.transport_cc)
                        && let Some(report) = self.watch.packet(self.now, sent, number)
                    {
                        let mut direct = self.rtc.direct_api();
                        direct.send_app_specific_feedback(JAMS.ssrc(), JAMS.ssrc(), report.write());
                        if let Report::Jam { waits, fits } = report
                            && self.watch.is_much_less(fits)
                        {
                            self.guess(self.now, waits);
                        }
                    }
                    let Some(lane) = Lane::of(packet.header.ssrc) else { continue };
                    if lane == PEEKS {
                        let bytes = packet.payload.len() + AROUND;
                        let time = packet.header.timestamp;
                        if let Some(report) = self.peeked.came(self.now, time, bytes) {
                            let mut direct = self.rtc.direct_api();
                            direct.send_app_specific_feedback(JAMS.ssrc(), JAMS.ssrc(), report.write());
                        }
                        continue;
                    }
                    let lane = if lane.kind.is_sound() { self.listen(lane, &packet) } else { lane };
                    if lane.kind.is_sound() && !self.heard.entry(lane).or_default().came(packet.header.timestamp) {
                        continue;
                    }
                    if lane.kind.is_picture() {
                        let (mended, is_spare) = self.mend(lane, &packet);
                        let mended = mended.into_iter().map(|(time, data)| Step::Arrived { lane, time, data });
                        self.steps.extend(mended);
                        if is_spare {
                            match self.steps.pop_front() {
                                Some(step) => return Ok(step),
                                None => continue,
                            }
                        }
                    }
                    Step::Arrived { lane, time: packet.header.timestamp, data: packet.payload.to_vec() }
                }
                Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                    let estimate = estimate.as_u64().min(u64::from(u32::MAX)) as u32;
                    if !self.believe(estimate) || self.jammed.is_some() {
                        continue;
                    }
                    self.for_new()
                }
                Event::AppSpecificFeedback(said) if said.media_ssrc == JAMS.ssrc() => {
                    if let Some(report) = Report::read(&said.payload) {
                        self.heard(self.now, report);
                    }
                    match self.steps.pop_front() {
                        Some(step) => step,
                        None => continue,
                    }
                }
                Event::AppSpecificFeedback(asked) => match Lane::of(asked.media_ssrc) {
                    Some(lane) if lane.kind.is_sound() => {
                        let said = self.said.get(&lane);
                        let found = again::read(&asked.payload).filter_map(|number| said?.find(number));
                        for (time, data) in found.collect::<Vec<_>>() {
                            self.send(self.now, Lane { again: true, ..lane }, time, true, data);
                        }
                        continue;
                    }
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
                    self.round_trip = round_trip.or(self.round_trip);
                    let jammed = self.jammed.is_some() || self.recovers.is_some_and(|until| self.now < until);
                    let loss = if jammed { 0. } else { stats.egress_loss_fraction.unwrap_or(0.) };
                    let loss = loss.max(self.losses.now as f32);
                    Step::Health(Health { round_trip, loss, jammed })
                }
                _ => continue,
            });
        }
    }
}
