//! TVs and boxes with Google TV or Android TV, which many makers build in. Two lines go to such a device:
//!
//! - Its remote control needs to be allowed once: the TV shows a code, and somebody enters it here. From then on, this home
//!   shows a certificate that the TV knows.
//! - What can be seen and played on it goes through Google Cast, as with everything that has it. That works for everybody
//!   at home, also before somebody has allowed the other one.

use std::{collections::BTreeSet, net::SocketAddr, sync::Arc, time::Duration};

use data_encoding::{BASE64, HEXUPPER_PERMISSIVE};
use rcgen::{CertificateParams, DnType, KeyPair, PKCS_RSA_SHA256, RsaKeySize};
use rustls::{
    AlertDescription,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName},
};
use serde::{Deserialize, Serialize};
use aws_lc_rs::digest::{Context, SHA256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf},
    net::TcpStream,
    sync::{mpsc, watch},
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream};

use crate::{
    Button, Can, Found, Order, Player, Plays, Problem, Result, Says, Secret, State, Way,
    http::{Lasts, connect},
    packets::{Fields, LONGEST, Packet},
    player::{Done, Link},
    refused, strange, tls,
    wake::wake,
};

/// Everything with Google Cast listens there.
const CAST_PORT: u16 = 8009;
/// The TV shows it to whoever is in front of it, and in its list of remote controls.
const NAME: &str = "Private Home Hub";

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
/// How long somebody has for entering the code.
const ENTERED_WITHIN: Duration = Duration::from_secs(5 * 60);
const TRY_EVERY: Duration = Duration::from_secs(10);
/// It says every five seconds that it's still there.
const DEAD_AFTER: Duration = Duration::from_secs(16);
const TURNS_ON_WITHIN: Duration = Duration::from_secs(25);
/// As long as somebody holds a button down for its second meaning.
const HELD_FOR: Duration = Duration::from_millis(700);

/// The fields of a message to or from the remote control.
pub(crate) mod field {
    pub const ABOUT: u32 = 1;
    pub const ACTIVE: u32 = 2;
    pub const ERROR: u32 = 3;
    pub const PING: u32 = 8;
    pub const PONG: u32 = 9;
    pub const KEY: u32 = 10;
    pub const APP: u32 = 20;
    pub const EDIT: u32 = 21;
    pub const KEYBOARD: u32 = 22;
    pub const IS_ON: u32 = 40;
    pub const VOLUME: u32 = 50;
    pub const OPEN: u32 = 90;
}

/// What both sides can do, as a sum: pings, buttons, text, whether it's on, the volume, and opening apps.
const ABILITIES: u64 = 1 | 2 | 4 | 32 | 64 | 512;

/// How a button is pressed.
pub(crate) mod press {
    pub const BEGINS: u64 = 1;
    pub const ENDS: u64 = 2;
    pub const SHORT: u64 = 3;
}

const POWER: u64 = 26;

fn key(button: Button) -> Option<u64> {
    Some(match button {
        Button::Up => 19,
        Button::Down => 20,
        Button::Left => 21,
        Button::Right => 22,
        Button::Ok => 23,
        Button::Back => 4,
        Button::Home => 3,
        Button::Settings => 176,
        Button::Info => 165,
        Button::Guide => 172,
        Button::Source => 178,
        Button::VolumeUp => 24,
        Button::VolumeDown => 25,
        Button::Mute => 164,
        Button::ChannelUp => 166,
        Button::ChannelDown => 167,
        Button::Digit0 => 7,
        Button::Digit1 => 8,
        Button::Digit2 => 9,
        Button::Digit3 => 10,
        Button::Digit4 => 11,
        Button::Digit5 => 12,
        Button::Digit6 => 13,
        Button::Digit7 => 14,
        Button::Digit8 => 15,
        Button::Digit9 => 16,
        Button::Red => 183,
        Button::Green => 184,
        Button::Yellow => 185,
        Button::Blue => 186,
        Button::Play => 126,
        Button::Pause => 127,
        Button::Stop => 86,
        Button::Rewind => 89,
        Button::Forward => 90,
        Button::Record => 130,
        Button::Subtitles => 175,
        // There is no such key.
        Button::Exit | Button::Channels => return None,
    })
}

/// The TV only says and opens apps by their technical names. These two are on every one of them.
const ALWAYS: [&str; 2] = ["com.google.android.youtube.tv", "com.netflix.ninja"];
const APPS: [(&str, &str); 24] = [
    ("com.google.android.youtube.tv", "YouTube"),
    ("com.netflix.ninja", "Netflix"),
    ("com.disney.disneyplus", "Disney+"),
    ("com.amazon.amazonvideo.livingroom", "Prime Video"),
    ("com.apple.atve.androidtv.appletv", "Apple TV"),
    ("com.wbd.stream", "HBO Max"),
    ("com.hulu.livingroomplus", "Hulu"),
    ("com.cbs.ott", "Paramount+"),
    ("com.peacocktv.peacockandroid", "Peacock"),
    ("com.spotify.tv.android", "Spotify"),
    ("com.google.android.youtube.tvmusic", "YouTube Music"),
    ("com.google.android.youtube.tvkids", "YouTube Kids"),
    ("com.google.android.youtube.tvunplugged", "YouTube TV"),
    ("com.plexapp.android", "Plex"),
    ("org.jellyfin.androidtv", "Jellyfin"),
    ("org.xbmc.kodi", "Kodi"),
    ("org.videolan.vlc", "VLC"),
    ("tv.twitch.android.app", "Twitch"),
    ("com.google.android.tv", "Live TV"),
    ("com.sony.dtv.tvx", "TV"),
    ("com.android.vending", "Play Store"),
    ("com.valvesoftware.steamlink", "Steam Link"),
    ("com.nvidia.geforcenow", "GeForce NOW"),
    ("com.dazn", "DAZN"),
];
/// What is there while nobody uses an app.
const HOMES: [&str; 5] = [
    "com.google.android.apps.tv.launcherx",
    "com.google.android.tvlauncher",
    "com.google.android.leanbacklauncher",
    "com.google.android.apps.tv.dreamx",
    "com.google.android.backdrop",
];

fn name_of(app: &str) -> Option<&'static str> {
    APPS.iter().find(|(name, _)| *name == app).map(|(_, words)| *words)
}

/// What this home shows the TV, and what it has seen there.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Known {
    key: String,
    certificate: String,
    /// The apps that were open at some time, because the TV has no list of them.
    #[serde(default)]
    apps: BTreeSet<String>,
}

impl Known {
    /// A key of this kind is the only one that such a TV takes, and a small computer needs a moment for it.
    async fn new() -> Result<Self> {
        let make = || -> Result<Self, rcgen::Error> {
            let key = KeyPair::generate_rsa_for(&PKCS_RSA_SHA256, RsaKeySize::_2048)?;
            let mut about = CertificateParams::default();
            about.distinguished_name.push(DnType::CommonName, NAME);
            let certificate = BASE64.encode(about.self_signed(&key)?.der());
            Ok(Self { key: BASE64.encode(key.serialized_der()), certificate, apps: BTreeSet::new() })
        };
        tokio::task::spawn_blocking(make).await.map_err(strange)?.map_err(strange)
    }

    fn read(secret: &Secret) -> Option<Self> {
        serde_json::from_str(secret.reveal()).ok()
    }

    fn write(&self) -> Secret {
        Secret::new(serde_json::to_string(self).unwrap_or_default())
    }

    fn certificate(&self) -> Result<Vec<u8>> {
        BASE64.decode(self.certificate.as_bytes()).map_err(strange)
    }

    async fn connect(&self, to: SocketAddr) -> Result<TlsStream<TcpStream>> {
        let key = BASE64.decode(self.key.as_bytes()).map_err(strange)?;
        let key = PrivateKeyDer::try_from(key).map_err(strange)?;
        let config = tls::config_as(CertificateDer::from(self.certificate()?), key).map_err(strange)?;
        let stream = connect(to).await?;
        let sealed = TlsConnector::from(Arc::new(config)).connect(ServerName::IpAddress(to.ip().into()), stream);
        timeout(ANSWERS_WITHIN, sealed).await.map_err(|_| Problem::Silent)?.map_err(|error| why(&error))
    }
}

/// The TV doesn't know this home, or not any more.
const UNKNOWN: &str = "It has to be allowed on the TV again";

fn why(error: &std::io::Error) -> Problem {
    use AlertDescription::{AccessDenied, BadCertificate, CertificateRequired, CertificateUnknown, UnknownCA};
    let inner = error.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>());
    match inner {
        Some(rustls::Error::AlertReceived(
            AccessDenied | BadCertificate | CertificateRequired | CertificateUnknown | UnknownCA,
        )) => Problem::Refused(UNKNOWN.into()),
        _ => Problem::Lost,
    }
}

/// Reads one message after the other.
pub(crate) async fn next(from: &mut (impl AsyncReadExt + Unpin)) -> Result<Vec<u8>> {
    let (mut length, mut place) = (0_usize, 0);
    loop {
        let byte = from.read_u8().await.map_err(|error| why(&error))?;
        length |= usize::from(byte & 0x7F) << place;
        place += 7;
        if byte & 0x80 == 0 {
            break;
        }
        if place > 28 {
            return Err(strange("A message has no end"));
        }
    }
    if length > LONGEST {
        return Err(strange("A message is too long"));
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes).await.map_err(|error| why(&error))?;
    Ok(bytes)
}

async fn send(to: &mut (impl AsyncWriteExt + Unpin), message: Packet) -> Result<()> {
    let sent = async {
        to.write_all(&message.with_length()).await?;
        to.flush().await
    };
    timeout(ANSWERS_WITHIN, sent).await.map_err(|_| Problem::Silent)?.map_err(|error| why(&error))
}

/// The fields of a message while the TV gets to know this home.
pub(crate) mod meet {
    pub const VERSION: u32 = 1;
    pub const STATUS: u32 = 2;
    pub const REQUEST: u32 = 10;
    pub const REQUEST_HEARD: u32 = 11;
    pub const OPTIONS: u32 = 20;
    pub const CONFIGURATION: u32 = 30;
    pub const CONFIGURATION_HEARD: u32 = 31;
    pub const SECRET: u32 = 40;
    pub const SECRET_HEARD: u32 = 41;

    pub const FINE: u64 = 200;
}

/// Six digits and letters, of which the first two say whether the others fit.
const DIGITS: u64 = 6;

/// The TV shows its code for as long as this is there.
struct Meets {
    line: TlsStream<TcpStream>,
    known: Known,
    until: Instant,
}

impl Meets {
    async fn begin(address: SocketAddr) -> Result<Self> {
        let known = Known::new().await?;
        let line = known.connect(SocketAddr::new(address.ip(), address.port() + 1)).await?;
        let mut this = Self { line, known, until: Instant::now() + ENTERED_WITHIN };
        let code = || Packet::default().number(1, 3).number(2, DIGITS);
        let request = Packet::default().bytes(1, "atvremote").bytes(2, NAME);
        this.say(meet::REQUEST, &request).await?;
        this.hears(meet::REQUEST_HEARD).await?;
        this.say(meet::OPTIONS, &Packet::default().packet(1, &code()).number(3, 1)).await?;
        this.hears(meet::OPTIONS).await?;
        this.say(meet::CONFIGURATION, &Packet::default().packet(1, &code()).number(2, 1)).await?;
        this.hears(meet::CONFIGURATION_HEARD).await?;
        Ok(this)
    }

    async fn say(&mut self, field: u32, what: &Packet) -> Result<()> {
        let message = Packet::default().number(meet::VERSION, 2).number(meet::STATUS, meet::FINE).packet(field, what);
        send(&mut self.line, message).await
    }

    async fn hears(&mut self, field: u32) -> Result<()> {
        let heard = timeout(ANSWERS_WITHIN, next(&mut self.line)).await.map_err(|_| Problem::Silent)??;
        let says = Fields::read(&heard).ok_or_else(|| strange("A message can't be read"))?;
        match says.number(meet::STATUS) {
            meet::FINE if says.has(field) => Ok(()),
            402 => refused(REFUSED),
            status => Err(strange(format!("it said {status}"))),
        }
    }

    /// Returns when somebody has closed it on the TV.
    async fn ends(&mut self) {
        tokio::select! {
            _ = next(&mut self.line) => {}
            () = sleep_until(self.until) => {}
        }
    }

    /// What the TV wants to hear. Nobody has told it anything yet, so somebody can still correct a wrong code.
    fn secret(&self, code: &str) -> Result<Vec<u8>> {
        let theirs = self.line.get_ref().1.peer_certificates().and_then(|all| all.first()).map(|one| one.to_vec());
        secret(&self.known.certificate()?, &theirs.unwrap_or_default(), code)
    }

    async fn finish(mut self, secret: Vec<u8>) -> Result<Known> {
        self.say(meet::SECRET, &Packet::default().bytes(1, secret)).await?;
        self.hears(meet::SECRET_HEARD).await?;
        Ok(self.known)
    }
}

const WRONG: &str = "That isn't the code on the TV. Check it and try again.";
const REFUSED: &str = "The TV didn't accept the code. Select “Show code” to get a new one.";

/// What both sides can work out only with the code. The TV is who it says it is if the first two digits fit, because they
/// come from the certificates of both.
pub(crate) fn secret(ours: &[u8], theirs: &[u8], code: &str) -> Result<Vec<u8>> {
    let code: String = code.chars().filter(|letter| !letter.is_whitespace() && *letter != '-').collect();
    let code = HEXUPPER_PERMISSIVE.decode(code.as_bytes()).ok().filter(|code| code.len() * 2 == DIGITS as usize);
    let Some(code) = code else { return refused("The code has six characters, each a digit or a letter from A to F") };
    let mut all = Context::new(&SHA256);
    for certificate in [ours, theirs] {
        let (modulus, exponent) = key_in(certificate).ok_or_else(|| strange("its certificate has another kind of key"))?;
        all.update(modulus);
        all.update(exponent);
    }
    all.update(&code[1..]);
    let secret = all.finish().as_ref().to_vec();
    if secret[0] == code[0] { Ok(secret) } else { refused(WRONG) }
}

/// The two numbers of the key that a certificate is for, without zeros before them.
fn key_in(certificate: &[u8]) -> Option<(&[u8], &[u8])> {
    const SEQUENCE: u8 = 0x30;
    const NUMBER: u8 = 0x02;
    const BITS: u8 = 0x03;
    /// The version, which old ones leave out.
    const VERSION: u8 = 0xA0;
    fn part<'a>(bytes: &mut &'a [u8], kind: Option<u8>) -> Option<&'a [u8]> {
        let found = *bytes.split_off_first()?;
        let first = usize::from(*bytes.split_off_first()?);
        let length = match first {
            0..=0x7F => first,
            // That many bytes say how long it is.
            0x81..=0x84 => bytes.split_off(..first - 0x80)?.iter().fold(0, |all, byte| all << 8 | usize::from(*byte)),
            _ => return None,
        };
        let inside = bytes.split_off(..length)?;
        kind.is_none_or(|kind| kind == found).then_some(inside)
    }
    let mut whole = certificate;
    let mut signed = part(&mut whole, Some(SEQUENCE))?;
    let mut about = part(&mut signed, Some(SEQUENCE))?;
    if about.first() == Some(&VERSION) {
        part(&mut about, None)?;
    }
    // Its number, how it's signed, by whom, for how long, and for whom.
    for _ in 0..5 {
        part(&mut about, None)?;
    }
    let mut key = part(&mut about, Some(SEQUENCE))?;
    part(&mut key, Some(SEQUENCE))?;
    let mut numbers = part(&mut key, Some(BITS))?.strip_prefix(&[0])?;
    let mut numbers = part(&mut numbers, Some(SEQUENCE))?;
    let mut number = || {
        let number = part(&mut numbers, Some(NUMBER))?;
        number.iter().position(|byte| *byte != 0).map(|first| &number[first..])
    };
    Some((number()?, number()?))
}

/// The line to the remote control of a TV that knows this home.
struct Remote {
    to: WriteHalf<TlsStream<TcpStream>>,
    hears: mpsc::Receiver<Result<Vec<u8>>>,
    _reads: Lasts,
    last: Instant,
    /// None until it has said so, which is when it listens.
    is_on: Option<bool>,
    app: String,
    /// How loud it is, and how loud it can be.
    volume: (u64, u64),
    is_muted: bool,
    /// The field on the screen that takes text, and two numbers that say which one.
    has_field: bool,
    counts: (u64, u64),
}

impl Remote {
    async fn open(found: &Found, known: &Known) -> Result<Self> {
        let line = known.connect(found.address).await?;
        let (from, to): (ReadHalf<_>, _) = tokio::io::split(line);
        // Half a message mustn't be lost when something else happens.
        let (heard, hears) = mpsc::channel(16);
        let reads = tokio::spawn(async move {
            let mut from = BufReader::new(from);
            loop {
                let message = next(&mut from).await;
                let is_over = message.is_err();
                if heard.send(message).await.is_err() || is_over {
                    return;
                }
            }
        });
        Ok(Self {
            to,
            hears,
            _reads: Lasts(reads.abort_handle()),
            last: Instant::now(),
            is_on: None,
            app: String::new(),
            volume: (0, 0),
            is_muted: false,
            has_field: false,
            counts: (0, 0),
        })
    }

    async fn say(&mut self, field: u32, what: &Packet) -> Result<()> {
        send(&mut self.to, Packet::default().packet(field, what)).await
    }

    async fn heard(&mut self) -> Result<Vec<u8>> {
        tokio::select! {
            message = self.hears.recv() => {
                self.last = Instant::now();
                message.unwrap_or(Err(Problem::Lost))
            }
            () = sleep_until(self.last + DEAD_AFTER) => Err(Problem::Silent),
        }
    }

    async fn hear(&mut self, message: &[u8]) -> Result<()> {
        let says = Fields::read(message).ok_or_else(|| strange("A message can't be read"))?;
        if let Some(ping) = says.inside(field::PING) {
            return self.say(field::PONG, &Packet::default().number(1, ping.number(1))).await;
        }
        if let Some(about) = says.inside(field::ABOUT) {
            let home = Packet::default().number(3, 1).bytes(4, "1").bytes(5, "atvremote").bytes(6, "1.0.0");
            let answer = Packet::default().number(1, about.number(1) & ABILITIES).packet(2, &home);
            return self.say(field::ABOUT, &answer).await;
        }
        if says.has(field::ACTIVE) {
            return self.say(field::ACTIVE, &Packet::default().number(1, ABILITIES)).await;
        }
        if let Some(on) = says.inside(field::IS_ON) {
            self.is_on = Some(on.number(1) != 0);
        }
        if let Some(volume) = says.inside(field::VOLUME) {
            (self.volume, self.is_muted) = ((volume.number(7), volume.number(6)), volume.number(8) != 0);
        }
        if let Some(app) = says.inside(field::APP) {
            let (about, status) = (app.inside(1).unwrap_or_default(), app.inside(2));
            let name = about.text(12);
            if name != self.app {
                (self.app, self.has_field) = (name, false);
            }
            self.counts = (about.number(1), status.map_or(0, |status| status.number(1)));
        }
        if let Some(shown) = says.inside(field::KEYBOARD) {
            self.has_field = true;
            if let Some(status) = shown.inside(2) {
                self.counts.1 = status.number(1);
            }
        }
        if let Some(edit) = says.inside(field::EDIT) {
            self.counts = (edit.number(1), edit.number(2));
        }
        if says.has(field::ERROR) {
            tracing::debug!("A TV didn't understand something");
        }
        Ok(())
    }

    async fn press(&mut self, key: u64, how: u64) -> Result<()> {
        self.say(field::KEY, &Packet::default().number(1, key).number(2, how)).await
    }

    async fn write(&mut self, text: &str) -> Result<()> {
        // Where it ends, in the way that the TV counts.
        let end = text.encode_utf16().count() as u64;
        let field = Packet::default().number(1, end).number(2, end).bytes(3, text);
        let edit = Packet::default().number(1, 1).packet(2, &field);
        let all = Packet::default().number(1, self.counts.0).number(2, self.counts.1).packet(3, &edit);
        self.say(field::EDIT, &all).await
    }

    /// Without Google Cast, there are only the two buttons for that.
    async fn loud(&mut self, percent: f64) -> Result<()> {
        let (now, most) = self.volume;
        if most == 0 {
            return refused("It can't do this");
        }
        let wanted = (percent.clamp(0., 100.) * most as f64 / 100.).round() as u64;
        let button = if wanted > now { Button::VolumeUp } else { Button::VolumeDown };
        for _ in 0..wanted.abs_diff(now).min(100) {
            self.press(key(button).unwrap_or_default(), press::SHORT).await?;
        }
        Ok(())
    }
}

/// Goes on for as long as somebody needs the TV.
pub(crate) async fn live(at: &mut watch::Receiver<Found>, link: &mut Link) -> Result<()> {
    loop {
        let found = at.borrow_and_update().clone();
        let cast = Found {
            way: Way::Cast,
            address: found.cast.unwrap_or_else(|| SocketAddr::new(found.address.ip(), CAST_PORT)),
            description: None,
            ..found.clone()
        };
        let (cast, said) = Player::new(cast, None, link.ear.clone());
        let mut tv = Tv { found, cast, plays: None, remote: None, meets: None, apps: BTreeSet::new() };
        tv.known(link);
        if !tv.go_on(said, at, link).await {
            return Ok(());
        }
    }
}

struct Tv {
    found: Found,
    cast: Player,
    /// What it says through Google Cast, if it can be reached there.
    plays: Option<State>,
    remote: Option<Remote>,
    meets: Option<Meets>,
    apps: BTreeSet<String>,
}

impl Tv {
    /// Returns whether it's to begin anew, because the TV is somewhere else now.
    async fn go_on(
        &mut self,
        mut said: mpsc::UnboundedReceiver<Says>,
        at: &mut watch::Receiver<Found>,
        link: &mut Link,
    ) -> bool {
        let mut next_try = Instant::now();
        // What it was turned on for, and until when that is worth a try.
        let mut turns_on: Option<(Done, Instant)> = None;
        loop {
            let is_on = self.remote.as_ref().and_then(|remote| remote.is_on);
            let is_there = is_on == Some(true) || link.secret.is_none() && self.plays.is_some();
            if let Some((done, _)) = turns_on.take_if(|_| is_there) {
                done.is(Ok(()));
            }
            link.say(self.state(link.secret.is_some()));
            let tries = self.remote.is_none() && link.secret.is_some();
            let gives_up = turns_on.as_ref().map(|(_, until)| *until);
            tokio::select! {
                says = said.recv() => match says {
                    Some(Says::State(state)) => self.plays = Some(state),
                    Some(Says::Gone(_)) => self.plays = None,
                    Some(Says::Secret(_)) => {}
                    None => return true,
                },
                message = heard(&mut self.remote) => {
                    let done = match (message, &mut self.remote) {
                        (Ok(message), Some(remote)) => remote.hear(&message).await,
                        (Err(problem), _) => Err(problem),
                        (Ok(_), None) => Ok(()),
                    };
                    self.remembers(link);
                    if let Err(problem) = done {
                        self.ends(&problem, link);
                        next_try = Instant::now() + Duration::from_secs(1);
                    }
                }
                () = sleep_until(next_try), if tries => {
                    next_try = Instant::now() + if turns_on.is_some() { Duration::from_secs(1) } else { TRY_EVERY };
                    let known = link.secret.as_ref().and_then(Known::read);
                    let opened = match known {
                        Some(known) => Remote::open(&self.found, &known).await,
                        None => refused(UNKNOWN),
                    };
                    match opened {
                        Ok(remote) => self.remote = Some(remote),
                        Err(problem) => self.ends(&problem, link),
                    }
                }
                () = sleep_until(gives_up.unwrap_or_else(Instant::now)), if gives_up.is_some() => {
                    if let Some((done, _)) = turns_on.take() {
                        done.is(refused("The TV doesn't respond. Turn it on once with its own remote control."));
                    }
                }
                () = closed(&mut self.meets) => self.meets = None,
                seen = at.changed() => {
                    if seen.is_err() {
                        return false;
                    }
                    let new = at.borrow_and_update().clone();
                    if (new.address, new.cast) != (self.found.address, self.found.cast) {
                        return true;
                    }
                    (self.found, next_try) = (new, Instant::now());
                }
                asked = link.next() => {
                    let Some((order, done)) = asked else { return false };
                    if order == Order::On && self.remote.is_none() && (link.secret.is_some() || self.plays.is_none()) {
                        if let Err(error) = wake(&self.found.adapters, self.found.address.ip()).await {
                            tracing::debug!(name = self.found.name, %error, "A TV can't be woken");
                        }
                        (turns_on, next_try) = (Some((done, Instant::now() + TURNS_ON_WITHIN)), Instant::now());
                        continue;
                    }
                    self.carry_out(order, done, link).await;
                }
            }
        }
    }

    fn known(&mut self, link: &Link) {
        self.apps = link.secret.as_ref().and_then(Known::read).map(|known| known.apps).unwrap_or_default();
    }

    /// The app that is open now can be opened again later.
    fn remembers(&mut self, link: &mut Link) {
        let Some(app) = self.remote.as_ref().map(|remote| remote.app.clone()) else { return };
        if name_of(&app).is_none() || !self.apps.insert(app) {
            return;
        }
        if let Some(mut known) = link.secret.as_ref().and_then(Known::read) {
            known.apps.clone_from(&self.apps);
            link.keep(Some(known.write()));
        }
    }

    fn ends(&mut self, problem: &Problem, link: &mut Link) {
        tracing::debug!(name = self.found.name, %problem, "The line to a TV has ended");
        self.remote = None;
        if *problem == Problem::Refused(UNKNOWN.into()) {
            link.keep(None);
        }
    }

    fn state(&self, is_allowed: bool) -> State {
        let mut state = self.plays.clone().unwrap_or_default();
        state.needs_permission = !is_allowed;
        state.shows_code = self.meets.is_some();
        let Some(remote) = self.remote.as_ref().filter(|remote| remote.is_on.is_some()) else {
            if self.plays.is_none() {
                state.is_on = Some(false);
                state.can = vec![Can::On];
            }
            return state;
        };
        state.is_on = remote.is_on;
        state.can.extend([Can::On, Can::Off]);
        if remote.is_on == Some(false) {
            (state.app, state.plays) = (None, Plays::Nothing);
            (state.title, state.by, state.album, state.picture) = (None, None, None, None);
            return state;
        }
        state.can.extend([Can::App, Can::Mute]);
        state.is_muted = state.is_muted.or(Some(remote.is_muted));
        if remote.volume.1 > 0 {
            state.can.push(Can::Volume);
            state.volume = state.volume.or(Some((remote.volume.0 as f64 * 100. / remote.volume.1 as f64).round()));
        }
        if remote.has_field {
            state.can.push(Can::Type);
        }
        if !HOMES.contains(&&*remote.app) {
            state.app = name_of(&remote.app).map(str::to_owned).or(state.app);
        }
        let apps = ALWAYS.into_iter().chain(self.apps.iter().map(String::as_str)).filter_map(name_of);
        let apps: BTreeSet<String> = apps.map(str::to_owned).collect();
        state.apps = apps.into_iter().collect();
        state.buttons = Button::ALL.iter().copied().filter(|button| key(*button).is_some()).collect();
        state.can.sort_unstable();
        state.can.dedup();
        state
    }

    async fn carry_out(&mut self, order: Order, done: Done, link: &mut Link) {
        let has = |can: Can| self.plays.as_ref().is_some_and(|plays| plays.can.contains(&can));
        let goes_through_cast = match &order {
            Order::Show(_) => true,
            Order::Volume(_) => has(Can::Volume),
            Order::Mute(_) => has(Can::Mute),
            Order::Play => has(Can::Play),
            Order::Pause => has(Can::Pause),
            Order::Stop => has(Can::Stop),
            Order::Next => has(Can::Next),
            Order::Previous => has(Can::Previous),
            _ => false,
        };
        if goes_through_cast {
            let did = self.cast.order(order);
            // It may take a while, and a button mustn't wait for that.
            tokio::spawn(async move { done.is(did.await) });
            return;
        }
        let did = match order {
            Order::Ask => match Meets::begin(self.found.address).await {
                Ok(meets) => {
                    self.meets = Some(meets);
                    Ok(())
                }
                Err(Problem::Silent) => refused("Turn on the TV first. It shows a code on its screen."),
                Err(problem) => Err(problem),
            },
            Order::Code(code) => match self.meets.take() {
                Some(meets) => match meets.secret(&code) {
                    Ok(secret) => match meets.finish(secret).await {
                        Ok(known) => {
                            link.keep(Some(Known { apps: self.apps.clone(), ..known }.write()));
                            Ok(())
                        }
                        Err(Problem::Lost) => refused(REFUSED),
                        Err(problem) => Err(problem),
                    },
                    Err(problem) => {
                        self.meets = Some(meets);
                        Err(problem)
                    }
                },
                None => refused("The TV doesn't show a code any more. Select “Show code” to get a new one."),
            },
            order => match &mut self.remote {
                Some(remote) => remote.carry_out(order).await,
                None if link.secret.is_none() => refused("Someone has to allow this on the TV first"),
                None => refused("The TV is off"),
            },
        };
        if let Err(problem @ (Problem::Lost | Problem::Silent)) = &did {
            self.ends(problem, link);
        }
        done.is(did);
    }
}

impl Remote {
    async fn carry_out(&mut self, order: Order) -> Result<()> {
        let mut button = None;
        match order {
            Order::On if self.is_on != Some(true) => self.press(POWER, press::SHORT).await?,
            Order::Off if self.is_on != Some(false) => self.press(POWER, press::SHORT).await?,
            Order::On | Order::Off => {}
            Order::Volume(percent) => self.loud(percent).await?,
            Order::Mute(is_muted) if is_muted != self.is_muted => button = Some(Button::Mute),
            Order::Mute(_) => {}
            Order::Play => button = Some(Button::Play),
            Order::Pause => button = Some(Button::Pause),
            Order::Stop => button = Some(Button::Stop),
            Order::Next => self.press(87, press::SHORT).await?,
            Order::Previous => self.press(88, press::SHORT).await?,
            Order::Press(wanted) => button = Some(wanted),
            Order::Hold(wanted) => {
                let Some(key) = key(wanted) else { return refused("The TV has no such button") };
                self.press(key, press::BEGINS).await?;
                sleep(HELD_FOR).await;
                self.press(key, press::ENDS).await?;
            }
            Order::Type(text) => self.write(&text).await?,
            Order::App(name) => {
                let Some((app, _)) = APPS.iter().find(|(_, words)| *words == name) else {
                    return refused("The TV has no such app");
                };
                let link = format!("market://launch?id={app}");
                self.say(field::OPEN, &Packet::default().bytes(1, link)).await?;
            }
            Order::Source(_) | Order::Show(_) | Order::Ask | Order::Code(_) => return refused("It can't do this"),
        }
        let Some(button) = button else { return Ok(()) };
        let Some(key) = key(button) else { return refused("The TV has no such button") };
        self.press(key, press::SHORT).await
    }
}

async fn heard(remote: &mut Option<Remote>) -> Result<Vec<u8>> {
    match remote {
        Some(remote) => remote.heard().await,
        None => std::future::pending().await,
    }
}

async fn closed(meets: &mut Option<Meets>) {
    match meets {
        Some(meets) => meets.ends().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_of_a_key_are_found_in_its_certificate() {
        let key = KeyPair::generate_rsa_for(&PKCS_RSA_SHA256, RsaKeySize::_2048).unwrap();
        let certificate = CertificateParams::default().self_signed(&key).unwrap();
        let (modulus, exponent) = key_in(certificate.der()).unwrap();
        assert_eq!((modulus.len(), exponent), (256, &[1, 0, 1][..]));
        assert!(modulus[0] >= 0x80, "no zeros before it");
        let whole = certificate.der();
        for length in [0, 1, 10, 100, whole.len() / 2] {
            assert!(key_in(&whole[..length]).is_none());
        }
    }

    #[test]
    fn a_code_fits_only_this_tv() {
        let make = || {
            let key = KeyPair::generate_rsa_for(&PKCS_RSA_SHA256, RsaKeySize::_2048).unwrap();
            CertificateParams::default().self_signed(&key).unwrap().der().to_vec()
        };
        let (ours, theirs, other) = (make(), make(), make());
        let code_for = |theirs: &[u8]| {
            (0..=255).map(|first| format!("{first:02x}1f A0")).find(|code| secret(&ours, theirs, code).is_ok()).unwrap()
        };
        let code = code_for(&theirs);
        let known = secret(&ours, &theirs, &code.to_uppercase()).unwrap();
        assert_eq!((known.len(), known[0]), (32, u8::from_str_radix(&code[..2], 16).unwrap()));
        assert_ne!(secret(&ours, &other, &code).ok(), Some(known));
        for wrong in ["", "12", "1234567", "GG0000"] {
            assert!(secret(&ours, &theirs, wrong).unwrap_err().to_string().contains("six characters"), "{wrong}");
        }
    }
}
