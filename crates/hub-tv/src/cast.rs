//! Google Cast, for Chromecasts and everything that has it built in. Both sides send each other JSON in small packets, all
//! the time over the same line. A device runs one app at a time, and each app that plays something says what it is.

use std::{collections::HashMap, time::Duration};

use rustls::pki_types::ServerName;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf},
    net::TcpStream,
    time::{Instant, MissedTickBehavior, interval, sleep_until, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream};

use crate::{
    Can, Found, Medium, Order, Plays, Problem, Result, State,
    http::connect,
    player::{Done, Link},
    refused, strange, tls,
};

const DEVICE: &str = "receiver-0";
const HOME: &str = "sender-0";

pub(crate) mod about {
    pub const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
    pub const PULSE: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
    pub const DEVICE: &str = "urn:x-cast:com.google.cast.receiver";
    pub const MEDIA: &str = "urn:x-cast:com.google.cast.media";
}

/// The app that every device has, which plays what it gets the address of.
const PLAYS_ANYTHING: &str = "CC1AD845";
/// What is on the screen while nobody uses it.
const IDLE: &str = "E8C28D3C";

const ASK_EVERY: Duration = Duration::from_secs(5);
/// It answers each time. A device that has lost its power says nothing more.
const DEAD_AFTER: Duration = Duration::from_secs(12);
const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
/// An app has to be loaded from the internet first.
const LOADS_WITHIN: Duration = Duration::from_secs(25);
/// More than any message. Without that, somebody could fill the memory.
const LONGEST: usize = 1024 * 1024;

/// What an app can do with what it plays, as a sum.
mod takes {
    pub const PAUSE: u64 = 1;
    pub const NEXT: u64 = 64;
    pub const PREVIOUS: u64 = 128;
}

/// One message. The two sides and their apps have names, and `about` says what it is for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Message {
    pub from: String,
    pub to: String,
    pub about: String,
    pub says: String,
}

impl Message {
    /// Each field is its number and kind in one byte, its length and its text (protobuf).
    pub fn write(&self) -> Vec<u8> {
        let mut all = vec![0x08, 0];
        for (number, text) in [(2, &self.from), (3, &self.to), (4, &self.about)] {
            put(&mut all, number, text);
        }
        // What it says is text.
        all.extend([0x28, 0]);
        put(&mut all, 6, &self.says);
        let mut packet = u32::try_from(all.len()).unwrap_or_default().to_be_bytes().to_vec();
        packet.append(&mut all);
        packet
    }

    pub fn read(mut bytes: &[u8]) -> Option<Self> {
        let mut message = Self { from: String::new(), to: String::new(), about: String::new(), says: String::new() };
        while !bytes.is_empty() {
            let tag = number(&mut bytes)?;
            match tag & 7 {
                0 => drop(number(&mut bytes)?),
                2 => {
                    let length = usize::try_from(number(&mut bytes)?).ok()?;
                    let text = bytes.split_off(..length)?;
                    let text = || String::from_utf8_lossy(text).into_owned();
                    match tag >> 3 {
                        2 => message.from = text(),
                        3 => message.to = text(),
                        4 => message.about = text(),
                        6 => message.says = text(),
                        _ => {}
                    }
                }
                _ => return None,
            }
        }
        Some(message)
    }
}

fn put(all: &mut Vec<u8>, field: u8, text: &str) {
    all.push(field << 3 | 2);
    let mut length = text.len();
    while length > 0x7F {
        all.push(length as u8 | 0x80);
        length >>= 7;
    }
    all.push(length as u8);
    all.extend(text.as_bytes());
}

fn number(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for place in 0..10 {
        let byte = *bytes.split_off_first()?;
        number |= u64::from(byte & 0x7F) << (7 * place);
        if byte & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}

/// Reads one message after the other.
pub(crate) async fn next(from: &mut (impl AsyncReadExt + Unpin)) -> Result<Message> {
    let length = from.read_u32().await.map_err(|_| Problem::Lost)? as usize;
    if length > LONGEST {
        return Err(strange("A message is too long"));
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes).await.map_err(|_| Problem::Lost)?;
    Message::read(&bytes).ok_or_else(|| strange("A message can't be read"))
}

/// Who waits for the answer to a question.
struct Waits {
    done: Done,
    until: Instant,
}

struct Line {
    to: WriteHalf<TlsStream<TcpStream>>,
    last: u64,
    waits: HashMap<u64, Waits>,
    /// What to play once the app for that is there.
    next: Option<(Medium, Done, Instant)>,
    /// The app that runs, and where it listens.
    app: Option<App>,
    media: Option<Media>,
    /// What can be done with what is playing, see [`takes`].
    media_takes: u64,
    state: State,
}

#[derive(Debug, Clone, PartialEq)]
struct App {
    id: String,
    session: String,
    at: String,
    has_media: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Media {
    session: i64,
}

/// Stays connected until something goes wrong.
pub(crate) async fn live(found: &Found, link: &mut Link) -> Result<()> {
    let stream = connect(found.address).await?;
    let name = ServerName::IpAddress(found.address.ip().into());
    let sealed = TlsConnector::from(tls::config()).connect(name, stream);
    let sealed = timeout(ANSWERS_WITHIN, sealed).await.map_err(|_| Problem::Silent)?.map_err(strange)?;
    let (from, to) = tokio::io::split(sealed);
    let mut line = Line {
        to,
        last: 0,
        waits: HashMap::new(),
        next: None,
        app: None,
        media: None,
        media_takes: 0,
        state: State::default(),
    };
    line.say(DEVICE, about::CONNECTION, &json!({ "type": "CONNECT" })).await?;
    line.ask(DEVICE, about::DEVICE, json!({ "type": "GET_STATUS" }), None).await?;
    let ended = line.go_on(from, link).await;
    line.waits.drain().for_each(|(_, one)| one.done.is(Err(Problem::Lost)));
    if let Some((_, done, _)) = line.next.take() {
        done.is(Err(Problem::Lost));
    }
    ended
}

impl Line {
    async fn go_on(&mut self, from: ReadHalf<TlsStream<TcpStream>>, link: &mut Link) -> Result<()> {
        // Half a message mustn't be lost when something else happens.
        let (heard, mut hears) = tokio::sync::mpsc::channel(16);
        let _reads = crate::http::Lasts(
            tokio::spawn(async move {
                let mut from = from;
                loop {
                    let message = next(&mut from).await;
                    let is_over = message.is_err();
                    if heard.send(message).await.is_err() || is_over {
                        return;
                    }
                }
            })
            .abort_handle(),
        );
        let mut pulse = interval(ASK_EVERY);
        pulse.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut last = Instant::now();
        loop {
            tokio::select! {
                message = hears.recv() => {
                    last = Instant::now();
                    self.hear(&message.unwrap_or(Err(Problem::Lost))?, link).await?;
                }
                _ = pulse.tick() => {
                    self.say(DEVICE, about::PULSE, &json!({ "type": "PING" })).await?;
                    self.give_up();
                }
                () = sleep_until(last + DEAD_AFTER) => return Err(Problem::Silent),
                asked = link.next() => {
                    let Some((order, done)) = asked else { return Ok(()) };
                    self.carry_out(order, done).await?;
                }
            }
        }
    }

    async fn say(&mut self, to: &str, about: &str, says: &Value) -> Result<()> {
        let message = Message { from: HOME.into(), to: to.into(), about: about.into(), says: says.to_string() };
        self.to.write_all(&message.write()).await.map_err(|_| Problem::Lost)?;
        self.to.flush().await.map_err(|_| Problem::Lost)
    }

    /// The device answers with the same number.
    async fn ask(&mut self, to: &str, about: &str, mut says: Value, done: Option<Done>) -> Result<()> {
        self.last += 1;
        says["requestId"] = self.last.into();
        if let Some(done) = done {
            self.waits.insert(self.last, Waits { done, until: Instant::now() + ANSWERS_WITHIN });
        }
        self.say(to, about, &says).await
    }

    /// Nobody waits forever for an answer.
    fn give_up(&mut self) {
        let now = Instant::now();
        for (_, one) in self.waits.extract_if(|_, one| one.until < now) {
            one.done.is(Err(Problem::Silent));
        }
        if let Some((_, done, _)) = self.next.take_if(|(_, _, until)| *until < now) {
            done.is(refused("The app that plays it didn't start"));
        }
    }

    async fn hear(&mut self, message: &Message, link: &mut Link) -> Result<()> {
        let says: Value = serde_json::from_str(&message.says).unwrap_or_default();
        let kind = says["type"].as_str().unwrap_or_default();
        match (&*message.about, kind) {
            (about::PULSE, "PING") => {
                let to = message.from.clone();
                return self.say(&to, about::PULSE, &json!({ "type": "PONG" })).await;
            }
            (about::CONNECTION, "CLOSE") if message.from == DEVICE => return Err(Problem::Lost),
            // An app has ended. The device says next what is there instead.
            (about::CONNECTION, "CLOSE") => {
                if self.app.as_ref().is_some_and(|app| app.at == message.from) {
                    (self.app, self.media) = (None, None);
                }
            }
            (about::DEVICE, "RECEIVER_STATUS") => {
                self.device_is(&says["status"]).await?;
                link.say(self.state.clone());
            }
            (about::MEDIA, "MEDIA_STATUS") => {
                self.media_is(&says["status"]);
                link.say(self.state.clone());
            }
            _ => {}
        }
        if let Some(one) = says["requestId"].as_u64().and_then(|number| self.waits.remove(&number)) {
            one.done.is(match kind {
                "LAUNCH_ERROR" => refused("The app can't be started"),
                "LOAD_FAILED" | "LOAD_CANCELLED" => refused("It can't play this"),
                "INVALID_REQUEST" | "INVALID_PLAYER_STATE" => refused("It can't do this with what is playing"),
                _ => Ok(()),
            });
        }
        Ok(())
    }

    async fn device_is(&mut self, status: &Value) -> Result<()> {
        let app = status["applications"].as_array().and_then(|all| all.first());
        let is_idle =
            app.is_none_or(|app| app["isIdleScreen"] == json!(true) || app["appId"].as_str() == Some(IDLE));
        let has = |about: &str| {
            let all = app.and_then(|app| app["namespaces"].as_array());
            all.is_some_and(|all| all.iter().any(|one| one["name"].as_str() == Some(about)))
        };
        let text = |name: &str| app.and_then(|app| app[name].as_str()).map(str::to_owned);
        let runs = text("appId").zip(text("sessionId")).filter(|_| !is_idle).map(|(id, session)| App {
            at: text("transportId").unwrap_or_else(|| session.clone()),
            id,
            session,
            has_media: has(about::MEDIA),
        });
        let volume = &status["volume"];
        let state = &mut self.state;
        state.volume = volume["level"].as_f64().map(|level| (level * 100.).round());
        state.is_muted = volume["muted"].as_bool();
        state.app = text("displayName").filter(|_| !is_idle);
        state.can = vec![Can::Show];
        if volume["controlType"].as_str() != Some("fixed") {
            state.can.extend([Can::Volume, Can::Mute]);
        }
        if runs.is_some() {
            state.can.push(Can::Stop);
        }
        if runs != self.app {
            self.media = None;
            self.media_is(&Value::Null);
            self.app.clone_from(&runs);
            if let Some(App { at, .. }) = runs.filter(|app| app.has_media) {
                self.say(&at, about::CONNECTION, &json!({ "type": "CONNECT" })).await?;
                self.ask(&at, about::MEDIA, json!({ "type": "GET_STATUS" }), None).await?;
                self.load().await?;
            }
        } else {
            self.media_can();
        }
        Ok(())
    }

    /// Now that the app is there, it can have what it's for.
    async fn load(&mut self) -> Result<()> {
        let Some(app) = self.app.clone().filter(|app| app.id == PLAYS_ANYTHING) else { return Ok(()) };
        let Some((medium, done, _)) = self.next.take() else { return Ok(()) };
        let mut metadata = json!({ "metadataType": 0, "title": medium.title });
        if let Some(picture) = medium.picture {
            metadata["images"] = json!([{ "url": picture }]);
        }
        let media = json!({
            "contentId": medium.address,
            "contentType": medium.kind,
            "streamType": "BUFFERED",
            "metadata": metadata,
        });
        let load = json!({ "type": "LOAD", "sessionId": app.session, "autoplay": true, "media": media });
        self.ask(&app.at, about::MEDIA, load, Some(done)).await
    }

    fn media_is(&mut self, status: &Value) {
        let all = status.as_array();
        // Nothing new about the one that plays is no news of its end.
        let one = all.and_then(|all| all.first()).filter(|one| one["playerState"].as_str() != Some("IDLE"));
        let state = &mut self.state;
        let Some(one) = one else {
            self.media = None;
            state.plays = Plays::Nothing;
            (state.title, state.by, state.album, state.picture) = (None, None, None, None);
            self.media_can();
            return;
        };
        self.media = one["mediaSessionId"].as_i64().map(|session| Media { session });
        state.plays = if one["playerState"].as_str() == Some("PAUSED") { Plays::Paused } else { Plays::Playing };
        // It says what it is only when that is new.
        if let Some(about) = one["media"].get("metadata") {
            let text = |names: &[&str]| {
                let found = names.iter().find_map(|name| about[*name].as_str().filter(|text| !text.is_empty()));
                found.map(str::to_owned)
            };
            state.title = text(&["title"]);
            state.by = text(&["artist", "albumArtist", "seriesTitle", "subtitle", "studio"]);
            state.album = text(&["albumName"]);
            state.picture = about["images"][0]["url"].as_str().map(str::to_owned);
        }
        self.media_takes = one["supportedMediaCommands"].as_u64().unwrap_or(self.media_takes);
        self.media_can();
    }

    fn media_can(&mut self) {
        const OF_MEDIA: [Can; 4] = [Can::Play, Can::Pause, Can::Next, Can::Previous];
        let takes = self.media_takes;
        let can = &mut self.state.can;
        can.retain(|one| !OF_MEDIA.contains(one));
        if self.media.is_none() {
            return;
        }
        if takes & takes::PAUSE != 0 {
            can.extend([Can::Play, Can::Pause]);
        }
        let others = [(takes::NEXT, Can::Next), (takes::PREVIOUS, Can::Previous)];
        can.extend(others.iter().filter(|(bit, _)| takes & bit != 0).map(|(_, can)| *can));
    }

    async fn carry_out(&mut self, order: Order, done: Done) -> Result<()> {
        let of_media = |kind: &str| json!({ "type": kind });
        match order {
            Order::Volume(volume) => {
                let volume = json!({ "level": volume.clamp(0., 100.) / 100. });
                let set = json!({ "type": "SET_VOLUME", "volume": volume });
                self.ask(DEVICE, about::DEVICE, set, Some(done)).await
            }
            Order::Mute(is_muted) => {
                let set = json!({ "type": "SET_VOLUME", "volume": { "muted": is_muted } });
                self.ask(DEVICE, about::DEVICE, set, Some(done)).await
            }
            Order::Play => self.tell_media(of_media("PLAY"), done).await,
            Order::Pause => self.tell_media(of_media("PAUSE"), done).await,
            Order::Next => self.tell_media(json!({ "type": "QUEUE_UPDATE", "jump": 1 }), done).await,
            Order::Previous => self.tell_media(json!({ "type": "QUEUE_UPDATE", "jump": -1 }), done).await,
            Order::Stop | Order::Off => match self.app.clone() {
                Some(app) => {
                    let stop = json!({ "type": "STOP", "sessionId": app.session });
                    self.ask(DEVICE, about::DEVICE, stop, Some(done)).await
                }
                None => {
                    done.is(Ok(()));
                    Ok(())
                }
            },
            Order::Show(medium) => {
                if let Some((_, before, _)) = self.next.replace((medium, done, Instant::now() + LOADS_WITHIN)) {
                    before.is(refused("Something else was started instead"));
                }
                if self.app.as_ref().is_some_and(|app| app.id == PLAYS_ANYTHING) {
                    return self.load().await;
                }
                self.ask(DEVICE, about::DEVICE, json!({ "type": "LAUNCH", "appId": PLAYS_ANYTHING }), None).await
            }
            Order::Ask => {
                done.is(Ok(()));
                Ok(())
            }
            Order::On | Order::Source(_) | Order::App(_) | Order::Press(_) | Order::Hold(_) | Order::Type(_) => {
                done.is(refused("It can't do this"));
                Ok(())
            }
        }
    }

    async fn tell_media(&mut self, mut says: Value, done: Done) -> Result<()> {
        let Some((app, media)) = self.app.clone().zip(self.media.clone()) else {
            done.is(refused("Nothing is playing"));
            return Ok(());
        };
        says["mediaSessionId"] = media.session.into();
        self.ask(&app.at, about::MEDIA, says, Some(done)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_the_same_on_the_other_side() {
        let long = "ø".repeat(300);
        let message =
            Message { from: HOME.into(), to: DEVICE.into(), about: about::PULSE.into(), says: long };
        let packet = message.write();
        assert_eq!(u32::from_be_bytes(packet[..4].try_into().unwrap()) as usize, packet.len() - 4);
        assert_eq!(Message::read(&packet[4..]), Some(message));
        assert_eq!(Message::read(&[0x12, 200, 1]), None, "it's longer than what came");
        assert_eq!(Message::read(&[0x0D, 1, 2, 3, 4]), None, "nobody sends this kind");
    }
}
