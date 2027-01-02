//! TVs of Samsung from 2016 on. They take the buttons of their remote control over the network, after somebody has allowed
//! that on the screen once. The volume and what is played on them goes through UPnP, as with other TVs.
//!
//! When such a TV is off, it still answers for a while and says so. Later it only listens for the packet that wakes it.

use std::{collections::BTreeMap, net::SocketAddr, sync::Arc, time::Duration};

use data_encoding::BASE64;
use futures::{SinkExt, StreamExt, future::join_all};
use hyper::Method;
use rustls::pki_types::ServerName;
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    sync::watch,
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};
use url::form_urlencoded;

use crate::{
    Button, Can, Ear, Found, Order, Plays, Problem, Result, Secret, State,
    http::{ask, connect, get},
    player::{Done, Link},
    refused,
    renderer::Transport,
    strange, tls,
    upnp::{Description, News, Service, mute, set_volume, volume},
    wake::wake,
};

/// What the TV shows when it asks whether it may be controlled.
const NAME: &str = "Private Home Hub";
/// Where it says how it is. The line for the remote control is at the next port.
pub(crate) const PORT: u16 = 8001;
/// Where its volume is, if nobody has said.
pub(crate) const VOLUME: &str = "9197/dmr";

const LOOK_EVERY: Duration = Duration::from_secs(10);
/// Which app is on the screen takes a question for each.
const LOOK_FOR_APPS_EVERY: Duration = Duration::from_secs(30);
/// An app needs a moment until it's there.
const STARTS_WITHIN: Duration = Duration::from_secs(2);
/// Somebody has to find the old remote control and press a button there.
const ALLOWED_WITHIN: Duration = Duration::from_secs(45);
const ANSWERS_WITHIN: Duration = Duration::from_secs(6);
const TURNS_ON_WITHIN: Duration = Duration::from_secs(25);
/// It doesn't hear right away when it has just been turned on.
const LISTENS_WITHIN: Duration = Duration::from_secs(20);
/// After it was turned on, the part that plays and sets the volume comes last.
const PLAYS_WITHIN: Duration = Duration::from_secs(15);
const AGAIN: Duration = Duration::from_secs(1);
const TURNS_OFF_WITHIN: Duration = Duration::from_secs(10);
/// So long a button has to be down for its second meaning.
const HOLDS: Duration = Duration::from_millis(1200);
/// A TV that hangs on the wall as a picture shows the picture after a short press.
const HOLDS_POWER: Duration = Duration::from_millis(3500);

const SOURCES: [(&str, &str); 2] = [("TV", "KEY_TV"), ("HDMI", "KEY_HDMI")];

/// Newer TVs don't say which apps they have, only whether they have a certain one.
const APPS: [&str; 46] = [
    "3201907018807", // Netflix
    "11101200001",   // Netflix
    "111299001912",  // YouTube
    "3201707014489", // YouTube TV
    "3201910019365", // Prime Video
    "3201512006785", // Prime Video
    "3201901017640", // Disney+
    "3202204027038", // Disney+
    "3201807016597", // Apple TV
    "3201908019041", // Apple Music
    "3202301029760", // HBO Max
    "3201601007230", // HBO Max
    "3201606009684", // Spotify
    "3201512006963", // Plex
    "3201710014981", // Paramount+
    "3202110025305", // Paramount+
    "3201803015944", // discovery+
    "3202006021105", // discovery+
    "3201601007625", // Hulu
    "3202006020991", // Peacock
    "3201806016390", // DAZN
    "3202203026841", // Twitch
    "3201808016802", // Pluto TV
    "3201504001965", // Tubi
    "3201608010191", // Deezer
    "3201710014874", // Amazon Music
    "3202008021577", // TikTok
    "3202302030097", // Crunchyroll
    "3201909019175", // BritBox
    "3201602007756", // Red Bull TV
    "3201707014448", // Sling TV
    "3201603008210", // MLB
    "3201911019625", // Fox Sports
    "3201803015836", // Xfinity Stream
    "3201809016952", // PBS Kids
    "3201810017104", // ZEE5
    "111012010001",  // Fandango at Home
    "3202102023078", // GeForce NOW
    "3202203026799", // Xbox
    "3201710015037", // Gallery
    "3201710015016", // SmartThings
    "3201907018784", // Internet
    "3202010022079", // Internet
    "org.tizen.browser",
    "3202009021808", // IPTV Smarters Pro
    "3202102022877", // SmartOne IPTV
];

fn key(button: Button) -> &'static str {
    match button {
        Button::Up => "KEY_UP",
        Button::Down => "KEY_DOWN",
        Button::Left => "KEY_LEFT",
        Button::Right => "KEY_RIGHT",
        Button::Ok => "KEY_ENTER",
        Button::Back => "KEY_RETURN",
        Button::Home => "KEY_HOME",
        Button::Exit => "KEY_EXIT",
        Button::Settings => "KEY_MENU",
        Button::Info => "KEY_INFO",
        Button::Guide => "KEY_GUIDE",
        Button::Source => "KEY_SOURCE",
        Button::VolumeUp => "KEY_VOLUP",
        Button::VolumeDown => "KEY_VOLDOWN",
        Button::Mute => "KEY_MUTE",
        Button::ChannelUp => "KEY_CHUP",
        Button::ChannelDown => "KEY_CHDOWN",
        Button::Channels => "KEY_CH_LIST",
        Button::Digit0 => "KEY_0",
        Button::Digit1 => "KEY_1",
        Button::Digit2 => "KEY_2",
        Button::Digit3 => "KEY_3",
        Button::Digit4 => "KEY_4",
        Button::Digit5 => "KEY_5",
        Button::Digit6 => "KEY_6",
        Button::Digit7 => "KEY_7",
        Button::Digit8 => "KEY_8",
        Button::Digit9 => "KEY_9",
        Button::Red => "KEY_RED",
        Button::Green => "KEY_GREEN",
        Button::Yellow => "KEY_YELLOW",
        Button::Blue => "KEY_CYAN",
        Button::Play => "KEY_PLAY",
        Button::Pause => "KEY_PAUSE",
        Button::Stop => "KEY_STOP",
        Button::Rewind => "KEY_REWIND",
        Button::Forward => "KEY_FF",
        Button::Record => "KEY_REC",
        Button::Subtitles => "KEY_CAPTION",
    }
}

/// What such a TV says about itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct About {
    pub id: String,
    pub name: String,
    pub model: String,
    pub is_on: bool,
    /// It shows a picture while it's off.
    pub is_frame: bool,
    pub adapter: Option<String>,
}

pub(crate) async fn about(address: SocketAddr) -> Result<About> {
    let answer = get(&format!("http://{address}/api/v2/")).await?;
    let says: Value = serde_json::from_slice(&answer.body).map_err(strange)?;
    let device = &says["device"];
    let text = |name: &str| device[name].as_str().unwrap_or_default().trim().to_owned();
    if text("type") != "Samsung SmartTV" {
        return Err(strange("It isn't a TV of Samsung"));
    }
    Ok(About {
        id: [text("udn"), text("id")].iter().find(|id| !id.is_empty()).map_or_else(String::new, |id| {
            id.trim_start_matches("uuid:").to_owned()
        }),
        name: text("name"),
        model: text("modelName"),
        // Older ones don't answer at all when they are off.
        is_on: text("PowerState") != "standby",
        is_frame: text("FrameTVSupport") == "true",
        adapter: Some(text("wifiMac")).filter(|adapter| !adapter.is_empty()),
    })
}

/// Goes on for as long as somebody needs the TV. One that doesn't answer is off.
pub(crate) async fn live(at: &mut watch::Receiver<Found>, link: &mut Link) -> Result<()> {
    // What the TV was turned on for, and until when that is worth a try.
    let mut waits: Option<(Order, Done, Instant)> = None;
    loop {
        let found = at.borrow_and_update().clone();
        let about = about(found.address).await;
        let mut line = None;
        match &about {
            Ok(about) if about.is_on && link.secret.is_some() => match Line::open(&found, link).await {
                Ok(open) => line = Some(open),
                Err(problem) => tracing::debug!(name = found.name, %problem, "A TV doesn't listen"),
            },
            _ => {}
        }
        if let Some(line) = line {
            let mut tv = Tv::new(found, line, about.is_ok_and(|about| about.is_frame), link).await;
            match tv.serve(link, waits.take()).await {
                Ok(()) => return Ok(()),
                Err(problem) => tracing::debug!(%problem, "The line to a TV has ended"),
            }
            continue;
        }
        let is_on = about.as_ref().is_ok_and(|about| about.is_on);
        if let Some((_, done, _)) = waits.take_if(|(_, _, until)| !is_on || Instant::now() > *until) {
            done.is(Err(Problem::Silent));
        }
        if waits.is_some() {
            sleep(Duration::from_secs(1)).await;
            continue;
        }
        let needs_permission = link.secret.is_none();
        let can = if is_on { Vec::new() } else { vec![Can::On] };
        link.say(State { is_on: Some(is_on), needs_permission, can, ..State::default() });
        let until = Instant::now() + LOOK_EVERY;
        loop {
            tokio::select! {
                () = sleep_until(until) => break,
                // It has said that it's there again.
                _ = at.changed() => break,
                asked = link.next() => {
                    let Some((order, done)) = asked else { return Ok(()) };
                    match order {
                        Order::On => done.is(turn_on(&found, link).await),
                        Order::Off if !is_on => done.is(Ok(())),
                        // Whoever wants to see something wants the TV to be on for that.
                        Order::App(_) | Order::Source(_) | Order::Show(_) if !is_on && !needs_permission => {
                            match turn_on(&found, link).await {
                                Ok(()) => waits = Some((order, done, Instant::now() + LISTENS_WITHIN)),
                                Err(problem) => done.is(Err(problem)),
                            }
                        }
                        Order::Ask => done.is(Line::ask(&found, link).await.map(drop)),
                        _ if needs_permission && is_on => {
                            done.is(refused("Someone has to allow this on the TV first"));
                            continue;
                        }
                        _ if !is_on => {
                            done.is(refused("The TV is off"));
                            continue;
                        }
                        // It was turned on a moment ago.
                        _ => waits = Some((order, done, Instant::now() + LISTENS_WITHIN)),
                    }
                    break;
                }
            }
        }
    }
}

/// Wakes the TV, and says that it's on once it is.
async fn turn_on(found: &Found, link: &mut Link) -> Result<()> {
    let until = Instant::now() + TURNS_ON_WITHIN;
    let (mut has_pressed, mut tries) = (false, 0);
    while Instant::now() < until {
        match about(found.address).await {
            Ok(about) if about.is_on => return Ok(()),
            // It listens already, but the button would turn it off again.
            Ok(_) if !has_pressed && link.secret.is_some() => {
                if let Ok(mut line) = Line::open(found, link).await {
                    line.click("KEY_POWER").await?;
                    has_pressed = true;
                }
            }
            _ => {}
        }
        if tries % 3 == 0
            && let Err(error) = wake(&found.adapters, found.address.ip()).await
        {
            tracing::debug!(name = found.name, %error, "A TV can't be woken");
        }
        tries += 1;
        sleep(Duration::from_secs(1)).await;
    }
    refused("The TV doesn't respond. Turn on “Power On with Mobile” in the network settings of the TV.")
}

/// The line over which the TV hears the buttons.
struct Line(WebSocketStream<TlsStream<TcpStream>>);

impl Line {
    async fn open(found: &Found, link: &mut Link) -> Result<Self> {
        Self::begin(found, link, ANSWERS_WITHIN).await
    }

    /// The TV asks on its screen, and somebody there has to agree.
    async fn ask(found: &Found, link: &mut Link) -> Result<Self> {
        if !about(found.address).await?.is_on {
            return refused("Turn on the TV first. It asks on its screen whether you allow this.");
        }
        Self::begin(found, link, ALLOWED_WITHIN).await
    }

    async fn begin(found: &Found, link: &mut Link, within: Duration) -> Result<Self> {
        let address = SocketAddr::new(found.address.ip(), found.address.port() + 1);
        let sealed = async {
            let stream = connect(address).await?;
            let name = ServerName::IpAddress(address.ip().into());
            TlsConnector::from(tls::config()).connect(name, stream).await.map_err(strange)
        };
        let sealed = timeout(ANSWERS_WITHIN, sealed).await.map_err(|_| Problem::Silent)??;
        let secret = link.secret.as_ref().map(Secret::reveal).filter(|secret| !secret.is_empty());
        let with = form_urlencoded::Serializer::new(String::new())
            .append_pair("name", &BASE64.encode(NAME.as_bytes()))
            .extend_pairs(secret.map(|secret| ("token", secret)))
            .finish();
        let url = format!("wss://{address}/api/v2/channels/samsung.remote.control?{with}");
        let answered = async {
            // What goes wrong here could repeat the address, and that has the secret in it.
            let (mut line, _) = client_async(url, sealed).await.map_err(|_| Problem::Lost)?;
            loop {
                let says = hear(&mut line).await?;
                match says["event"].as_str().unwrap_or_default() {
                    "ms.channel.connect" => {
                        let token = match &says["data"]["token"] {
                            Value::String(token) => Some(token.clone()),
                            Value::Number(token) => Some(token.to_string()),
                            _ => None,
                        };
                        // Without one, it never asks, and every home may control it.
                        let token = token.map(Secret::new).or(link.secret.clone()).unwrap_or_else(|| Secret::new(""));
                        link.keep(Some(token));
                        return Ok(Self(line));
                    }
                    "ms.channel.unauthorized" => {
                        link.keep(None);
                        return refused("It was denied on the TV. To change that, open the Device Connection Manager in the settings of the TV.");
                    }
                    "ms.channel.timeOut" => return refused("Nobody allowed it on the TV"),
                    _ => {}
                }
            }
        };
        timeout(within, answered).await.unwrap_or_else(|_| refused("Nobody allowed it on the TV"))
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<()> {
        let message = json!({ "method": method, "params": params }).to_string();
        let sent = timeout(ANSWERS_WITHIN, self.0.send(Message::text(message))).await;
        sent.map_err(|_| Problem::Silent)?.map_err(|_| Problem::Lost)
    }

    async fn button(&mut self, does: &str, key: &str) -> Result<()> {
        let params = json!({ "Cmd": does, "DataOfCmd": key, "Option": "false", "TypeOfRemote": "SendRemoteKey" });
        self.send("ms.remote.control", params).await
    }

    async fn click(&mut self, key: &str) -> Result<()> {
        self.button("Click", key).await
    }

    async fn hold(&mut self, key: &str, time: Duration) -> Result<()> {
        self.button("Press", key).await?;
        sleep(time).await;
        self.button("Release", key).await
    }
}

/// The next thing that the TV says.
async fn hear(line: &mut WebSocketStream<TlsStream<TcpStream>>) -> Result<Value> {
    loop {
        match line.next().await {
            Some(Ok(Message::Text(text))) => return Ok(serde_json::from_str(&text).unwrap_or_default()),
            Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Problem::Lost),
            Some(Ok(_)) => {}
        }
    }
}

/// One that is on.
struct Tv {
    found: Found,
    line: Line,
    is_frame: bool,
    sound: Option<Service>,
    transport: Option<Transport>,
    ear: Arc<Ear>,
    /// When something is new with these two.
    news: News,
    /// Until then, it's worth a try to find them, if they aren't there yet.
    finds_parts_until: Option<Instant>,
    /// The apps that it has, by their names.
    apps: BTreeMap<String, String>,
    app: Option<String>,
    /// There is a field on the screen for text.
    wants_text: bool,
}

impl Tv {
    async fn new(found: Found, line: Line, is_frame: bool, link: &Link) -> Self {
        let (sound, transport, apps, app) = Default::default();
        let (ear, news) = (link.ear.clone(), News::of(&link.ear, &[]));
        let finds_parts_until = Some(Instant::now() + PLAYS_WITHIN);
        let mut tv =
            Self { found, line, is_frame, sound, transport, ear, news, finds_parts_until, apps, app, wants_text: false };
        tv.find_parts().await;
        tv
    }

    /// Looks for the parts that set the volume and play something. Says whether they are there now.
    async fn find_parts(&mut self) -> bool {
        let place = self.found.description.clone();
        let place = place.unwrap_or_else(|| format!("http://{}:{VOLUME}", self.found.address.ip()));
        let Ok(about) = Description::get(&place).await else {
            // Some TVs don't have them at all.
            self.finds_parts_until.take_if(|until| Instant::now() > *until);
            return false;
        };
        self.finds_parts_until = None;
        self.sound = about.service("RenderingControl").cloned();
        self.transport = about.service("AVTransport").cloned().map(Transport);
        let parts = [self.sound.as_ref(), self.transport.as_ref().map(|one| &one.0)];
        self.news = News::of(&self.ear, &parts.into_iter().flatten().collect::<Vec<_>>());
        true
    }

    async fn serve(&mut self, link: &mut Link, first: Option<(Order, Done, Instant)>) -> Result<()> {
        // Old ones answer that. New ones say nothing, and are asked for each app.
        let installed = json!({ "event": "ed.installedApp.get", "to": "host" });
        self.line.send("ms.channel.emit", installed).await?;
        let mut state = self.look().await;
        link.say(self.with_apps(&state));
        if let Some((order, done, _)) = first {
            self.carry_out(order, done).await?;
        }
        let (mut looks, mut looks_for_apps) = (Instant::now() + LOOK_EVERY, Instant::now());
        loop {
            tokio::select! {
                says = hear(&mut self.line.0) => self.hear(&says?),
                () = self.news.wait() => state = self.look().await,
                () = sleep_until(looks) => {
                    looks = Instant::now() + LOOK_EVERY;
                    if !about(self.found.address).await?.is_on {
                        return Err(Problem::Lost);
                    }
                }
                () = sleep(AGAIN), if self.finds_parts_until.is_some() => {
                    if self.find_parts().await {
                        state = self.look().await;
                    }
                }
                () = sleep_until(looks_for_apps) => {
                    looks_for_apps = Instant::now() + LOOK_FOR_APPS_EVERY;
                    self.look_for_apps().await;
                }
                asked = link.next() => {
                    let Some((order, done)) = asked else { return Ok(()) };
                    if matches!(order, Order::App(_) | Order::Source(_) | Order::Press(Button::Home | Button::Ok)) {
                        looks_for_apps = looks_for_apps.min(Instant::now() + STARTS_WITHIN);
                    }
                    let sets_volume = matches!(order, Order::Volume(_) | Order::Mute(_));
                    if self.carry_out(order, done).await? {
                        return Err(Problem::Lost);
                    }
                    if sets_volume {
                        state = self.look().await;
                    }
                }
            }
            link.say(self.with_apps(&state));
        }
    }

    fn hear(&mut self, says: &Value) {
        match says["event"].as_str().unwrap_or_default() {
            "ms.remote.imeStart" => self.wants_text = true,
            "ms.remote.imeEnd" => self.wants_text = false,
            "ed.installedApp.get" => {
                let text = |one: &Value, name: &str| one[name].as_str().map(str::to_owned);
                let all = says["data"]["data"].as_array().into_iter().flatten();
                let all: BTreeMap<_, _> =
                    all.filter_map(|one| Some((text(one, "name")?, text(one, "appId")?))).collect();
                if !all.is_empty() {
                    self.apps = all;
                }
            }
            _ => {}
        }
    }

    /// The volume and what was sent to it.
    async fn look(&self) -> State {
        let mut state = State { is_on: Some(true), ..State::default() };
        state.buttons = Button::ALL.to_vec();
        state.sources = SOURCES.iter().map(|(name, _)| (*name).to_owned()).collect();
        state.can = vec![Can::Off, Can::Source];
        if let Some(sound) = &self.sound
            && let Ok((volume, is_muted)) = volume(sound).await
        {
            (state.volume, state.is_muted) = (volume, is_muted);
            state.can.extend([Can::Volume, Can::Mute]);
        }
        if let Some(transport) = &self.transport {
            state.can.push(Can::Show);
            let _ = transport.playing(&mut state).await;
            if state.plays != Plays::Nothing {
                state.can.extend([Can::Play, Can::Pause, Can::Stop]);
            }
        }
        state
    }

    fn with_apps(&self, state: &State) -> State {
        let mut state = state.clone();
        state.apps = self.apps.keys().cloned().collect();
        state.app.clone_from(&self.app);
        if !state.apps.is_empty() {
            state.can.push(Can::App);
        }
        if self.wants_text {
            state.can.push(Can::Type);
        }
        state
    }

    /// Which apps there are, and which one is on the screen.
    async fn look_for_apps(&mut self) {
        let ids: Vec<String> = match self.apps.is_empty() {
            true => APPS.iter().map(|id| (*id).to_owned()).collect(),
            false => self.apps.values().cloned().collect(),
        };
        let place = format!("http://{}/api/v2/applications", self.found.address);
        let mut found: Vec<(String, String, bool)> = Vec::new();
        // Not all at once, because a TV is a small computer.
        for some in ids.chunks(6) {
            let asked = some.iter().map(async |id| {
                let answer = get(&format!("{place}/{id}")).await.ok().filter(|answer| answer.status.is_success())?;
                let says: Value = serde_json::from_slice(&answer.body).ok()?;
                Some((says["name"].as_str()?.to_owned(), id.clone(), says["visible"] == json!(true)))
            });
            found.extend(join_all(asked).await.into_iter().flatten());
        }
        self.app = found.iter().find(|(_, _, is_visible)| *is_visible).map(|(name, _, _)| name.clone());
        if self.apps.is_empty() {
            // Of two with the same name, the first one is the newer one.
            found.into_iter().rev().for_each(|(name, id, _)| drop(self.apps.insert(name, id)));
        }
    }

    /// Says whether the TV is off now.
    async fn carry_out(&mut self, order: Order, done: Done) -> Result<bool> {
        let turns_off = order == Order::Off;
        if matches!(order, Order::Volume(_) | Order::Mute(_) | Order::Show(_)) {
            while self.finds_parts_until.is_some() && !self.find_parts().await {
                sleep(AGAIN).await;
            }
        }
        if matches!(order, Order::App(_)) && self.apps.is_empty() {
            self.look_for_apps().await;
        }
        let did = self.try_to(order).await;
        let is_off = turns_off && did.is_ok();
        let is_lost = matches!(did, Err(Problem::Lost | Problem::Silent));
        done.is(did);
        if is_lost { Err(Problem::Lost) } else { Ok(is_off) }
    }

    async fn try_to(&mut self, order: Order) -> Result<()> {
        let cannot = || Problem::Refused("This TV can't do this over the network".into());
        match order {
            Order::On | Order::Ask => Ok(()),
            Order::Off => self.turn_off().await,
            Order::Volume(volume) => set_volume(self.sound.as_ref().ok_or_else(cannot)?, volume).await,
            Order::Mute(is_muted) => mute(self.sound.as_ref().ok_or_else(cannot)?, is_muted).await,
            Order::Play => self.goes_on(Button::Play, "Play").await,
            Order::Pause => self.goes_on(Button::Pause, "Pause").await,
            Order::Stop => self.goes_on(Button::Stop, "Stop").await,
            Order::Next => self.line.click(key(Button::Forward)).await,
            Order::Previous => self.line.click(key(Button::Rewind)).await,
            Order::Source(source) => match SOURCES.iter().find(|(name, _)| *name == source) {
                Some((_, key)) => self.line.click(key).await,
                None => refused(format!("The TV has no source with the name {source}")),
            },
            Order::App(app) => self.start(&app).await,
            Order::Press(button) => self.line.click(key(button)).await,
            Order::Hold(button) => self.line.hold(key(button), HOLDS).await,
            Order::Type(text) => {
                let received = json!({ "event": "custom.remote.textReceived", "to": "broadcast" });
                self.line.send("ms.channel.emit", received).await?;
                let text = BASE64.encode(text.as_bytes());
                let params = json!({ "Cmd": text, "DataOfCmd": "base64", "TypeOfRemote": "SendInputString" });
                self.line.send("ms.remote.control", params).await
            }
            Order::Show(medium) => self.transport.as_ref().ok_or_else(cannot)?.show(&medium).await,
        }
    }

    /// What was sent to the TV hears of this directly. An app only knows the buttons.
    async fn goes_on(&mut self, button: Button, action: &str) -> Result<()> {
        if let Some(transport) = &self.transport {
            let mut now = State::default();
            if transport.playing(&mut now).await.is_ok() && now.plays != Plays::Nothing {
                return match action {
                    "Play" => transport.play().await,
                    _ => transport.tell(action).await,
                };
            }
        }
        self.line.click(key(button)).await
    }

    /// The button turns a TV on as well, so it has to be on right now.
    async fn turn_off(&mut self) -> Result<()> {
        if !about(self.found.address).await.is_ok_and(|about| about.is_on) {
            return Ok(());
        }
        match self.is_frame {
            true => self.line.hold("KEY_POWER", HOLDS_POWER).await?,
            false => self.line.click("KEY_POWER").await?,
        }
        let until = Instant::now() + TURNS_OFF_WITHIN;
        while Instant::now() < until {
            sleep(Duration::from_millis(500)).await;
            if !about(self.found.address).await.is_ok_and(|about| about.is_on) {
                return Ok(());
            }
        }
        refused("The TV didn't turn off")
    }

    async fn start(&mut self, app: &str) -> Result<()> {
        let Some(id) = self.apps.get(app) else { return refused(format!("{app} isn't installed on the TV")) };
        let place = format!("http://{}/api/v2/applications/{id}", self.found.address);
        if ask(Method::POST, &place, &[], String::new()).await?.status.is_success() {
            return Ok(());
        }
        let data = json!({ "action_type": "DEEP_LINK", "appId": id, "metaTag": "" });
        self.line.send("ms.channel.emit", json!({ "event": "ed.apps.launch", "to": "host", "data": data })).await
    }
}
