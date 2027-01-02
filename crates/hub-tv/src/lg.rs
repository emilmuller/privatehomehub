//! TVs of LG with webOS, from 2014 on. One connection carries questions, answers and everything that the TV says when
//! something is new. The buttons of the remote control go through a second one, whose address the TV gives out.
//!
//! What can be seen and played on it goes through UPnP, as with other TVs.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};

use futures::{SinkExt, StreamExt};
use rustls::pki_types::ServerName;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};
use url::Url;

use crate::{
    Button, Can, Ear, Found, Order, Plays, Problem, Result, Secret, State,
    http::connect,
    player::{Done, Link},
    refused,
    renderer::Transport,
    strange, tls,
    tv::{LOOK_EVERY, Look, Tv, Waiting},
    upnp::{Description, News},
    wake::{adapter_at, wake},
};

/// Where it listens. Older ones only do so at the other port, without a seal.
pub(crate) const PORT: u16 = 3001;
const OPEN_PORT: u16 = 3000;

const ANSWERS_WITHIN: Duration = Duration::from_secs(6);
/// Somebody has to find the old remote control and press a button there.
const ALLOWED_WITHIN: Duration = Duration::from_secs(45);
const TURNS_ON_WITHIN: Duration = Duration::from_secs(25);

/// What this home wants to do with the TV. Newer ones refuse the long list with a signature that others send.
const WANTS: [&str; 20] = [
    "CONTROL_AUDIO",
    "CONTROL_DISPLAY",
    "CONTROL_INPUT_JOYSTICK",
    "CONTROL_INPUT_MEDIA_PLAYBACK",
    "CONTROL_INPUT_MEDIA_RECORDING",
    "CONTROL_INPUT_TEXT",
    "CONTROL_INPUT_TV",
    "CONTROL_MOUSE_AND_KEYBOARD",
    "CONTROL_POWER",
    "LAUNCH",
    "LAUNCH_WEBAPP",
    "READ_APP_STATUS",
    "READ_CURRENT_CHANNEL",
    "READ_INPUT_DEVICE_LIST",
    "READ_INSTALLED_APPS",
    "READ_NETWORK_STATE",
    "READ_POWER_STATE",
    "READ_RUNNING_APPS",
    "READ_SETTINGS",
    "READ_TV_CHANNEL_LIST",
];

/// What the TV goes on saying, and what each of them is called here.
const FOLLOWED: [(&str, &str); 6] = [
    ("power", "com.webos.service.tvpower/power/getPowerState"),
    ("app", "com.webos.applicationManager/getForegroundAppInfo"),
    ("volume", "audio/getVolume"),
    ("apps", "com.webos.applicationManager/listLaunchPoints"),
    ("inputs", "tv/getExternalInputList"),
    ("keyboard", "com.webos.service.ime/registerRemoteKeyboard"),
];
const LIVE_TV: &str = "com.webos.app.livetv";
const TV: &str = "TV";

fn key(button: Button) -> &'static str {
    match button {
        Button::Up => "UP",
        Button::Down => "DOWN",
        Button::Left => "LEFT",
        Button::Right => "RIGHT",
        Button::Ok => "ENTER",
        Button::Back => "BACK",
        Button::Home => "HOME",
        Button::Exit => "EXIT",
        Button::Settings => "MENU",
        Button::Info => "INFO",
        Button::Guide => "GUIDE",
        Button::Source => "INPUT_HUB",
        Button::VolumeUp => "VOLUMEUP",
        Button::VolumeDown => "VOLUMEDOWN",
        Button::Mute => "MUTE",
        Button::ChannelUp => "CHANNELUP",
        Button::ChannelDown => "CHANNELDOWN",
        Button::Channels => "LIST",
        Button::Digit0 => "0",
        Button::Digit1 => "1",
        Button::Digit2 => "2",
        Button::Digit3 => "3",
        Button::Digit4 => "4",
        Button::Digit5 => "5",
        Button::Digit6 => "6",
        Button::Digit7 => "7",
        Button::Digit8 => "8",
        Button::Digit9 => "9",
        Button::Red => "RED",
        Button::Green => "GREEN",
        Button::Yellow => "YELLOW",
        Button::Blue => "BLUE",
        Button::Play => "PLAY",
        Button::Pause => "PAUSE",
        Button::Stop => "STOP",
        Button::Rewind => "REWIND",
        Button::Forward => "FASTFORWARD",
        Button::Record => "RECORD",
        Button::Subtitles => "CC",
    }
}

/// Sealed or not.
trait Wire: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> Wire for T {}

struct Line(WebSocketStream<Box<dyn Wire>>);

impl Line {
    async fn to(url: &str, at: SocketAddr, is_sealed: bool) -> Result<Self> {
        let open = async {
            let stream = connect(at).await?;
            let wire: Box<dyn Wire> = match is_sealed {
                true => {
                    let name = ServerName::IpAddress(at.ip().into());
                    Box::new(TlsConnector::from(tls::config()).connect(name, stream).await.map_err(strange)?)
                }
                false => Box::new(stream),
            };
            let (line, _) = client_async(url, wire).await.map_err(|_| Problem::Lost)?;
            Ok(Self(line))
        };
        timeout(ANSWERS_WITHIN, open).await.map_err(|_| Problem::Silent)?
    }

    async fn open(address: SocketAddr) -> Result<Self> {
        let sealed = Self::to(&format!("wss://{address}/"), address, true).await;
        if sealed.is_ok() || address.port() != PORT {
            return sealed;
        }
        let old = SocketAddr::new(address.ip(), OPEN_PORT);
        Self::to(&format!("ws://{old}/"), old, false).await
    }

    async fn send(&mut self, says: &str) -> Result<()> {
        let sent = timeout(ANSWERS_WITHIN, self.0.send(Message::text(says))).await;
        sent.map_err(|_| Problem::Silent)?.map_err(|_| Problem::Lost)
    }

    /// The next thing that the TV says.
    async fn hear(&mut self) -> Result<Value> {
        loop {
            match self.0.next().await {
                Some(Ok(Message::Text(text))) => return Ok(serde_json::from_str(&text).unwrap_or_default()),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Problem::Lost),
                Some(Ok(_)) => {}
            }
        }
    }

    /// The answer to something that was asked before anything else goes through this line.
    async fn ask_first(&mut self, says: Value) -> Result<Value> {
        self.send(&says.to_string()).await?;
        timeout(ANSWERS_WITHIN, self.hear()).await.map_err(|_| Problem::Silent)?
    }

    /// Says who this is. Somebody new has to be allowed on the screen, and only waits for that if it `asks`.
    async fn register(&mut self, link: &mut Link, asks: bool) -> Result<()> {
        let known = link.secret.as_ref().map(Known::read);
        let manifest = json!({ "manifestVersion": 1, "appVersion": "1.0", "permissions": WANTS });
        let mut about = json!({ "forcePairing": false, "pairingType": "PROMPT", "manifest": manifest });
        if let Some(known) = known.as_ref().filter(|_| !asks) {
            about["client-key"] = json!(known.key);
        }
        self.send(&json!({ "id": "register", "type": "register", "payload": about }).to_string()).await?;
        let until = Instant::now() + if asks { ALLOWED_WITHIN } else { ANSWERS_WITHIN };
        loop {
            let heard = tokio::time::timeout_at(until, self.hear()).await;
            let says = match heard {
                Ok(says) => says?,
                Err(_) if asks => return refused("Nobody allowed it on the TV"),
                Err(_) => return Err(Problem::Silent),
            };
            match says["type"].as_str().unwrap_or_default() {
                "registered" => {
                    if let Some(key) = says["payload"]["client-key"].as_str() {
                        let adapters = known.map(|known| known.adapters).unwrap_or_default();
                        link.keep(Some(Known { key: key.to_owned(), adapters }.write()));
                    }
                    return Ok(());
                }
                // It doesn't know this home any more, and asks on its screen now.
                "response" if !asks && says["payload"]["pairingType"] == json!("PROMPT") => {
                    link.keep(None);
                    return refused("It has to be allowed on the TV again");
                }
                "error" if asks => return refused("It was denied on the TV"),
                // One that is just starting says no for a moment.
                "error" => return Err(Problem::Lost),
                _ => {}
            }
        }
    }
}

/// What the TV gave this home, and what wakes it. Only a TV that is on says the latter, so it's kept together.
#[derive(Debug, Clone, Default, PartialEq)]
struct Known {
    key: String,
    adapters: BTreeSet<String>,
}

impl Known {
    fn read(secret: &Secret) -> Self {
        let mut words = secret.reveal().split(' ');
        let key = words.next().unwrap_or_default().to_owned();
        Self { key, adapters: words.map(str::to_owned).collect() }
    }

    fn write(&self) -> Secret {
        let words: Vec<&str> = std::iter::once(&self.key).chain(&self.adapters).map(String::as_str).collect();
        Secret::new(words.join(" "))
    }
}

/// What such a TV says about itself before anybody has allowed anything.
pub(crate) struct About {
    pub id: String,
    pub model: Option<String>,
}

pub(crate) async fn about(address: SocketAddr) -> Result<About> {
    let mut line = Line::open(address).await?;
    let hello = line.ask_first(json!({ "id": "hello", "type": "hello", "payload": {} })).await?;
    let id = hello["payload"]["deviceUUID"].as_str().ok_or_else(|| strange("It isn't a TV of LG"))?.to_owned();
    // Not all of them tell everybody.
    let system = json!({ "id": "system", "type": "request", "uri": "ssap://system/getSystemInfo", "payload": {} });
    let system = line.ask_first(system).await.unwrap_or_default();
    Ok(About { id, model: system["payload"]["modelName"].as_str().map(str::to_owned) })
}

/// Whether it's on, by what it says about its power. One with a quick start listens also while it's off.
fn is_on(power: &Value) -> bool {
    let Some(state) = power["state"].as_str() else { return true };
    let goes = power["processing"].as_str().unwrap_or_default().to_lowercase();
    !["Power Off", "Active Standby", "Suspend"].contains(&state)
        && !["power off", "active standby", "suspend"].iter().any(|word| goes.contains(word))
}

/// One that is on.
pub(crate) struct Lg {
    found: Found,
    line: Line,
    /// For the buttons. It's only there once somebody has pressed one.
    pointer: Option<Line>,
    asked: u32,
    transport: Option<Transport>,
    /// What is sent to it to play says itself when something is new.
    news: News,
    /// What it has said last about each of [`FOLLOWED`].
    says: BTreeMap<&'static str, Value>,
}

impl Tv for Lg {
    async fn look(found: &Found, link: &mut Link) -> Look<Self> {
        let Ok(line) = Line::open(found.address).await else { return Look::Off };
        if link.secret.is_none() {
            return Look::Deaf;
        }
        match Self::begin(found, line, link).await {
            Ok(tv) if tv.is_on() => Look::Hears(tv),
            Ok(_) => Look::Off,
            Err(problem) => {
                tracing::debug!(name = found.name, %problem, "A TV doesn't listen");
                Look::Deaf
            }
        }
    }

    async fn ask(found: &Found, link: &mut Link) -> Result<()> {
        let Ok(mut line) = Line::open(found.address).await else {
            return refused("Turn on the TV first. It asks on its screen whether you allow this.");
        };
        line.register(link, true).await
    }

    async fn turn_on(found: &Found, link: &mut Link) -> Result<()> {
        let mut adapters = link.secret.as_ref().map(|secret| Known::read(secret).adapters).unwrap_or_default();
        adapters.extend(found.adapters.iter().cloned());
        let adapters: Vec<String> = adapters.into_iter().collect();
        let (until, mut tries) = (Instant::now() + TURNS_ON_WITHIN, 0);
        while Instant::now() < until {
            if tries % 3 == 0
                && let Err(error) = wake(&adapters, found.address.ip()).await
            {
                tracing::debug!(name = found.name, %error, "A TV can't be woken");
            }
            tries += 1;
            sleep(Duration::from_secs(1)).await;
            let Ok(line) = Line::open(found.address).await else { continue };
            // Without permission, nobody knows more than that it listens.
            if link.secret.is_none() {
                return Ok(());
            }
            match Self::begin(found, line, link).await {
                Ok(tv) if tv.is_on() => return Ok(()),
                // One with a quick start listens already, and some do it when they are asked like that.
                Ok(mut tv) => drop(tv.request("system/turnOn", json!({})).await),
                Err(_) => {}
            }
        }
        refused("The TV doesn't respond. Turn on “Turn on via Wi-Fi” in the network settings of the TV.")
    }

    async fn serve(mut self, link: &mut Link, first: Option<Waiting>) -> Result<()> {
        let mut played = self.playing().await;
        link.say(self.state(&played));
        if let Some((order, done, _)) = first {
            self.carry_out(order, done).await?;
        }
        let mut looks = Instant::now() + LOOK_EVERY;
        loop {
            tokio::select! {
                says = self.line.hear() => {
                    let says = says?;
                    self.take_in(&says);
                    if !self.is_on() {
                        return Err(Problem::Lost);
                    }
                }
                () = self.news.wait() => played = self.playing().await,
                () = sleep_until(looks) => {
                    looks = Instant::now() + LOOK_EVERY;
                    // A TV that was unplugged says nothing at all.
                    self.request("audio/getStatus", json!({})).await.or_else(Problem::unless_gone)?;
                }
                asked = link.next() => {
                    let Some((order, done)) = asked else { return Ok(()) };
                    if self.carry_out(order, done).await? {
                        return Err(Problem::Lost);
                    }
                }
            }
            link.say(self.state(&played));
        }
    }
}

impl Lg {
    async fn begin(found: &Found, mut line: Line, link: &mut Link) -> Result<Self> {
        line.register(link, false).await?;
        let mut tv = Self::new(found.clone(), line, &link.ear).await;
        tv.follow(link).await?;
        Ok(tv)
    }

    async fn new(found: Found, line: Line, ear: &Arc<Ear>) -> Self {
        let about = match &found.description {
            Some(place) => Description::get(place).await.ok(),
            None => None,
        };
        let transport = about.as_ref().and_then(|about| about.service("AVTransport")).cloned().map(Transport);
        let news = News::of(ear, &transport.iter().map(|one| &one.0).collect::<Vec<_>>());
        Self { found, line, pointer: None, asked: 0, transport, news, says: BTreeMap::new() }
    }

    /// Asks for everything that it goes on saying from then on.
    async fn follow(&mut self, link: &mut Link) -> Result<()> {
        for (name, place) in FOLLOWED {
            let ask = json!({ "id": name, "type": "subscribe", "uri": format!("ssap://{place}"), "payload": {} });
            self.line.send(&ask.to_string()).await?;
        }
        // The answers to those come first.
        let about = self.request("com.webos.service.connectionmanager/getinfo", json!({})).await;
        let about = about.or_else(Problem::unless_gone)?;
        if let Some(mut known) = link.secret.as_ref().map(Known::read) {
            let adapters = ["wiredInfo", "wifiInfo"].iter().filter_map(|name| about[name]["macAddress"].as_str());
            known.adapters.extend(adapters.map(str::to_owned));
            known.adapters.extend(adapter_at(self.found.address.ip()));
            link.keep(Some(known.write()));
        }
        Ok(())
    }

    /// Asks one thing. What else the TV says until then isn't lost.
    async fn request(&mut self, place: &str, with: Value) -> Result<Value> {
        self.asked += 1;
        let id = format!("ask {}", self.asked);
        let ask = json!({ "id": id, "type": "request", "uri": format!("ssap://{place}"), "payload": with });
        self.line.send(&ask.to_string()).await?;
        let answered = async {
            loop {
                let says = self.line.hear().await?;
                if says["id"] != json!(id) {
                    self.take_in(&says);
                    continue;
                }
                let payload = says["payload"].clone();
                if says["type"] == json!("error") || payload["returnValue"] == json!(false) {
                    let why = says["error"].as_str().or(payload["errorText"].as_str()).unwrap_or_default();
                    tracing::debug!(place, why, "A TV says no");
                    return refused("The TV can't do this right now");
                }
                return Ok(payload);
            }
        };
        timeout(ANSWERS_WITHIN, answered).await.map_err(|_| Problem::Silent)?
    }

    fn take_in(&mut self, says: &Value) {
        let Some((name, _)) = FOLLOWED.iter().find(|(name, _)| says["id"] == json!(name)) else { return };
        if says["type"] != json!("error") && says["payload"].is_object() {
            self.says.insert(name, says["payload"].clone());
        }
    }

    fn said(&self, name: &str) -> &Value {
        self.says.get(name).unwrap_or(&Value::Null)
    }

    fn is_on(&self) -> bool {
        is_on(self.said("power"))
    }

    /// The things in one of its lists, by what people call them. The first one of several with the same name counts.
    fn listed(&self, what: &str, list: &str, name: &str, id: &str) -> BTreeMap<String, String> {
        let text = |one: &Value, field: &str| one[field].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        let all = self.said(what)[list].as_array().into_iter().flatten().rev();
        all.filter_map(|one| Some((text(one, name)?, text(one, id)?))).collect()
    }

    fn apps(&self) -> BTreeMap<String, String> {
        let mut apps = self.listed("apps", "launchPoints", "title", "id");
        // Those are its sources.
        apps.retain(|_, id| id != LIVE_TV && !id.starts_with("com.webos.app.hdmi"));
        apps
    }

    async fn playing(&self) -> State {
        let mut state = State::default();
        if let Some(transport) = &self.transport {
            let _ = transport.playing(&mut state).await;
        }
        state
    }

    /// `played` is what somebody has sent to it.
    fn state(&self, played: &State) -> State {
        let mut state = State { is_on: Some(true), buttons: Button::ALL.to_vec(), ..played.clone() };
        state.can = vec![Can::Off, Can::Source];
        let volume = self.said("volume");
        // Newer ones have everything about it one level deeper.
        let volume = volume.get("volumeStatus").unwrap_or(volume);
        // With some amplifiers, nobody knows how loud they are.
        state.volume = volume["volume"].as_f64().filter(|volume| *volume >= 0.);
        state.is_muted = volume["muteStatus"].as_bool().or(volume["muted"].as_bool()).or(volume["mute"].as_bool());
        if state.volume.is_some() {
            state.can.extend([Can::Volume, Can::Mute]);
        }
        let (apps, sources) = (self.apps(), self.listed("inputs", "devices", "label", "appId"));
        let now = self.said("app")["appId"].as_str().unwrap_or_default();
        let called = |all: &BTreeMap<String, String>| all.iter().find(|(_, id)| *id == now).map(|(name, _)| name.clone());
        state.source = if now == LIVE_TV { Some(TV.into()) } else { called(&sources) };
        state.app = called(&apps);
        state.sources = std::iter::once(TV.to_owned()).chain(sources.into_keys()).collect();
        state.apps = apps.into_keys().collect();
        if !state.apps.is_empty() {
            state.can.push(Can::App);
        }
        if self.said("keyboard")["currentWidget"]["focus"] == json!(true) {
            state.can.push(Can::Type);
        }
        if self.transport.is_some() {
            state.can.push(Can::Show);
            if state.plays != Plays::Nothing {
                state.can.extend([Can::Play, Can::Pause, Can::Stop]);
            }
        }
        state
    }

    /// Says whether the TV is off now.
    async fn carry_out(&mut self, order: Order, done: Done) -> Result<bool> {
        let turns_off = order == Order::Off;
        let did = self.try_to(order).await;
        let is_off = turns_off && did.is_ok();
        let is_lost = matches!(did, Err(Problem::Lost | Problem::Silent));
        done.is(did);
        if is_lost { Err(Problem::Lost) } else { Ok(is_off) }
    }

    async fn try_to(&mut self, order: Order) -> Result<()> {
        let cannot = || Problem::Refused("This TV can't do this over the network".into());
        let (place, with) = match order {
            Order::On | Order::Ask | Order::Code(_) => return Ok(()),
            Order::Off => ("system/turnOff", json!({})),
            Order::Volume(volume) => ("audio/setVolume", json!({ "volume": volume.round().clamp(0., 100.) as u8 })),
            Order::Mute(is_muted) => ("audio/setMute", json!({ "mute": is_muted })),
            Order::Play => return self.goes_on("Play", "media.controls/play").await,
            Order::Pause => return self.goes_on("Pause", "media.controls/pause").await,
            Order::Stop => return self.goes_on("Stop", "media.controls/stop").await,
            Order::Next => ("media.controls/fastForward", json!({})),
            Order::Previous => ("media.controls/rewind", json!({})),
            Order::Source(source) if source == TV => ("system.launcher/launch", json!({ "id": LIVE_TV })),
            Order::Source(source) => match self.listed("inputs", "devices", "label", "id").remove(&source) {
                Some(id) => ("tv/switchInput", json!({ "inputId": id })),
                None => return refused(format!("The TV has no source with the name {source}")),
            },
            Order::App(app) => match self.apps().remove(&app) {
                Some(id) => ("system.launcher/launch", json!({ "id": id })),
                None => return refused(format!("{app} isn't installed on the TV")),
            },
            // Here, nobody can hold one down.
            Order::Press(button) | Order::Hold(button) => return self.press(button).await,
            Order::Type(text) => ("com.webos.service.ime/insertText", json!({ "text": text, "replace": 1 })),
            Order::Show(medium) => return self.transport.as_ref().ok_or_else(cannot)?.show(&medium).await,
        };
        self.request(place, with).await.map(drop)
    }

    async fn press(&mut self, button: Button) -> Result<()> {
        let says = format!("type:button\nname:{}\n\n", key(button));
        // The TV closes it when nobody has used it for a while.
        if let Some(pointer) = &mut self.pointer
            && pointer.send(&says).await.is_ok()
        {
            return Ok(());
        }
        let place = self.request("com.webos.service.networkinput/getPointerInputSocket", json!({})).await?;
        let place = place["socketPath"].as_str().ok_or_else(|| strange("It doesn't say where the buttons go"))?;
        let url = Url::parse(place).map_err(strange)?;
        // The TV could name any other computer there.
        let at = SocketAddr::new(self.found.address.ip(), url.port_or_known_default().unwrap_or(PORT));
        let mut pointer = Line::to(place, at, url.scheme() == "wss").await?;
        pointer.send(&says).await?;
        self.pointer = Some(pointer);
        Ok(())
    }

    /// What was sent to the TV hears of this directly. An app hears it from the TV.
    async fn goes_on(&mut self, action: &str, place: &str) -> Result<()> {
        if let Some(transport) = &self.transport {
            let mut now = State::default();
            if transport.playing(&mut now).await.is_ok() && now.plays != Plays::Nothing {
                return match action {
                    "Play" => transport.play().await,
                    _ => transport.tell(action).await,
                };
            }
        }
        self.request(place, json!({})).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tv_with_a_quick_start_says_that_it_is_off() {
        assert!(is_on(&Value::Null), "old ones say nothing");
        assert!(is_on(&json!({ "state": "Active" })));
        assert!(is_on(&json!({ "state": "Screen Off" })), "music goes on without a picture");
        assert!(!is_on(&json!({ "state": "Active Standby" })));
        assert!(!is_on(&json!({ "state": "Active", "processing": "Request Power Off Logo" })));
    }

    #[test]
    fn a_key_is_kept_together_with_what_wakes_the_tv() {
        let adapters = ["64:1c:ae:00:00:01", "64:1c:ae:00:00:02"].map(str::to_owned).into();
        let known = Known { key: "a1b2c3".into(), adapters };
        assert_eq!(Known::read(&known.write()), known);
        assert_eq!(Known::read(&Secret::new("a1b2c3")), Known { key: "a1b2c3".into(), ..Known::default() });
    }
}
