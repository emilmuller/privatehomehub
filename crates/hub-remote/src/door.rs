//! Where the page comes from, and what stands behind it: one WebSocket for each phone. The hub says through it how the
//! device is, whenever that changes, and the phone what somebody pressed.

use std::{future::pending, net::SocketAddr, sync::LazyLock, time::Duration};

use axum::{
    Router,
    extract::{
        ConnectInfo, Path, State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use bytes::Bytes;
use data_encoding::BASE64;
use hub_entrance::is_at_home;
use hub_live::Changed;
use hub_plugins::PluginsError;
use hub_protocol::house::{Command, Device, HOLD, HOUSE, PRESS, TYPE};
use hub_views::house::{
    how,
    remote::{Held, REMOTE, RemoteButton},
};
use hub_web_pages::Pages;
use hub_words::Region;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{Instant, MissedTickBehavior, interval, sleep_until, timeout},
};
use uuid::Uuid;

use crate::{
    Remotes,
    seal::{HELLO, Seal, Side, hello},
};

/// What somebody can do with a phone, which is what remote controls are for. Everything else, such as how the device is
/// set up, takes an account.
pub const MAY: &[&str] =
    &["on", "off", PRESS, HOLD, TYPE, "level", "mute", "app", "play", "pause", "stop", "next", "previous"];
/// What a browser may do with the page.
const PAGE_MAY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
                        connect-src 'self' ws:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
/// A code that doesn't work, or not any more. The page says what to do then.
const UNKNOWN: u16 = 4001;
/// A phone answers the first message at once.
const PATIENCE: Duration = Duration::from_secs(10);
const ASKS_EVERY: Duration = Duration::from_secs(20);
/// The screen of the phone is off, or it has left.
const SILENCE: Duration = Duration::from_secs(50);
/// One press changes several things of a TV.
const SETTLES: Duration = Duration::from_millis(40);
/// What is playing counts as measured, but so does how much power each lamp at home uses.
const MEASURED: Duration = Duration::from_millis(300);
/// What somebody presses while the TV is slow. Nobody wants more than that afterwards.
const WAITING: usize = 24;
/// The longest thing that a phone says is a text that somebody types.
const LARGEST: usize = 32 * 1024;

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        [$(($name, &include_bytes!(concat!("../page/", $name))[..])),*]
    };
}

static PAGE: LazyLock<Pages> = LazyLock::new(|| {
    let files =
        files!["app.js", "cipher.js", "favicon.svg", "icons.svg", "index.html", "known.js", "style.css", "touch.png", "way.js"];
    Pages::of(files.map(|(name, content)| (name.to_owned(), Bytes::from_static(content))), PAGE_MAY)
});

pub fn router(remotes: Remotes) -> Router {
    Router::new().route("/{name}", get(page)).route("/{id}/way", get(way)).with_state(remotes)
}

/// A code leads to the page, whichever one it is. The page finds out whether it works.
async fn page(ConnectInfo(from): ConnectInfo<SocketAddr>, Path(name): Path<String>, asks: HeaderMap) -> Response {
    if !is_at_home(from.ip()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let name = if Uuid::try_parse(&name).is_ok() { "" } else { &name };
    PAGE.offer(name, &asks).await
}

async fn way(
    State(remotes): State<Remotes>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Path(id): Path<Uuid>,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !is_at_home(from.ip()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(visit) = remotes.0.visitors.enter(from.ip().to_canonical()) else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    upgrade.max_message_size(LARGEST).max_frame_size(LARGEST).on_upgrade(async move |mut socket| {
        let _visit = visit;
        if talk(&remotes, id, &mut socket).await == Some(End::Unknown) {
            let _ = socket.send(Message::Close(Some(CloseFrame { code: UNKNOWN, reason: "".into() }))).await;
        }
    })
}

#[derive(Debug, PartialEq, Eq)]
enum End {
    Unknown,
}

/// How a device is, as the page shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Now {
    device: Uuid,
    name: String,
    /// For whoever has two with the same name.
    #[serde(skip_serializing_if = "Option::is_none")]
    room: Option<String>,
    /// In one word, such as `Playing`.
    how: String,
    is_tv: bool,
    is_on: Option<bool>,
    reachable: bool,
    can: Vec<String>,
    buttons: Vec<ButtonNow>,
    apps: Vec<String>,
    /// The app on its screen, or the source.
    #[serde(skip_serializing_if = "Option::is_none")]
    app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<f64>,
    is_muted: Option<bool>,
    is_playing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover: Option<Uuid>,
    /// There is a field for text on its screen.
    types: bool,
    needs_permission: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct ButtonNow {
    name: &'static str,
    label: &'static str,
    icon: Option<&'static str>,
    held: &'static str,
}

impl Now {
    pub fn of(device: Device) -> Self {
        let button = |RemoteButton { name, label, icon, held, .. }| {
            let held = match held {
                Held::Nothing => "nothing",
                Held::Repeats => "repeats",
                Held::MeansMore => "more",
            };
            ButtonNow { name, label, icon, held }
        };
        let has = |button: &RemoteButton| RemoteButton::of(&device, button.name).is_some();
        let has_buttons = device.can(PRESS) && !device.details.needs_permission;
        let opens = device.can("app");
        // What is playing has its own place on the page, and so has the app.
        let mut plain = device.clone();
        (plain.details.title, plain.details.by, plain.details.app, plain.mode) = (None, None, None, None);
        let buttons = REMOTE.into_iter().filter(|button| has_buttons && has(button)).map(button).collect();
        Self {
            // Only numbers and times are different from one country to the next, and a player has none of them.
            how: how(&plain, &Region::from_locale("")),
            is_tv: device.what.as_deref() == Some("tv"),
            is_on: device.is_on,
            reachable: device.reachable,
            buttons,
            types: device.can(TYPE),
            volume: device.level,
            is_playing: device.state.as_deref() == Some("playing"),
            can: device.can.into_iter().filter(|command| MAY.contains(&command.as_str())).collect(),
            apps: if opens { device.details.apps } else { Vec::new() },
            app: device.details.app.or(device.mode).filter(|_| device.is_on == Some(true)),
            is_muted: device.details.is_muted,
            title: device.details.title,
            by: device.details.by,
            cover: device.details.cover,
            needs_permission: device.details.needs_permission,
            device: device.id,
            name: device.name,
            room: device.room,
        }
    }
}

#[derive(Serialize)]
struct Says<'a, T> {
    now: &'a T,
}

#[derive(Serialize)]
struct Picture {
    of: Uuid,
    /// A JPEG file in Base64.
    picture: String,
}

#[derive(Serialize)]
struct Done {
    done: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

#[derive(Deserialize)]
struct Asked {
    number: u64,
    #[serde(flatten)]
    command: Command,
}

/// The phone and its key. What it gets is sealed, and nobody else can say anything.
struct Phone<'a> {
    socket: &'a mut WebSocket,
    seal: Seal,
}

impl Phone<'_> {
    async fn say<T: Serialize>(&mut self, what: &T) -> Option<()> {
        let sealed = self.seal.seal(&serde_json::to_vec(what).ok()?);
        self.send(Message::Binary(sealed.into())).await
    }

    /// A phone that doesn't take anything any more is gone.
    async fn send(&mut self, message: Message) -> Option<()> {
        timeout(PATIENCE, self.socket.send(message)).await.ok()?.ok()
    }
}

/// Goes on for as long as the phone is there. Returns nothing once it has left.
async fn talk(remotes: &Remotes, id: Uuid, socket: &mut WebSocket) -> Option<End> {
    let hub = hello();
    socket.send(Message::Binary(hub.to_vec().into())).await.ok()?;
    let first = timeout(PATIENCE, async {
        loop {
            match socket.recv().await?.ok()? {
                Message::Binary(first) => break Some(first),
                Message::Close(_) => break None,
                _ => {}
            }
        }
    });
    let first = first.await.ok()??;
    // So that nothing is missed if it ends right now.
    let mut codes = remotes.0.changed.subscribe();
    // Whoever tries codes doesn't find out which ones there are.
    let Some(code) = remotes.code(id) else { return Some(End::Unknown) };
    let Some((phone, sealed)) = first.split_first_chunk::<HELLO>() else { return Some(End::Unknown) };
    let mut seal = Seal::new(&remotes.key(id), &hub, phone, Side::Hub);
    if seal.open(sealed).is_none() {
        return Some(End::Unknown);
    }
    remotes.used(id);
    let mut phone = Phone { socket, seal };
    let device = code.device;

    let mut news = remotes.0.live.listen_for_all();
    let (orders, mut results) = works(remotes, device);
    let mut covers = JoinSet::new();
    let (mut before, mut cover) = (None, None);
    let mut look_at = Some(Instant::now());
    let mut asks = interval(ASKS_EVERY);
    asks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard_at = Instant::now();
    loop {
        let looks = async {
            match look_at {
                Some(at) => sleep_until(at).await,
                None => pending().await,
            }
        };
        tokio::select! {
            () = looks => {
                look_at = None;
                let now = match remotes.0.plugins.device(device).await {
                    Ok(device) => Now::of(device),
                    Err(PluginsError::NotFound) => return Some(End::Unknown),
                    Err(error) => {
                        tracing::warn!(%error, "A phone doesn't get how a device is");
                        continue;
                    }
                };
                if now.cover != cover {
                    cover = now.cover;
                    covers.abort_all();
                    if let Some(of) = cover {
                        let plugins = remotes.0.plugins.clone();
                        covers.spawn(async move {
                            let picture = plugins.cover(device, of).await.ok()?;
                            Some(Picture { of, picture: BASE64.encode(&picture) })
                        });
                    }
                }
                if before.as_ref() != Some(&now) {
                    phone.say(&Says { now: &now }).await?;
                    before = Some(now);
                }
            }
            new = news.next() => {
                let settles = match new? {
                    Changed::Topics(topics) if topics.measured().contains(HOUSE) => MEASURED,
                    Changed::Topics(topics) if !topics.contains(HOUSE) => continue,
                    _ => SETTLES,
                };
                let at = Instant::now() + settles;
                look_at = Some(look_at.map_or(at, |before| before.min(at)));
            }
            _ = codes.changed() => {
                if remotes.code(id).is_none() {
                    return Some(End::Unknown);
                }
            }
            Some(picture) = covers.join_next() => {
                if let Ok(Some(picture)) = picture {
                    phone.say(&Says { now: &picture }).await?;
                }
            }
            Some(done) = results.recv() => phone.say(&done).await?,
            said = phone.socket.recv() => {
                heard_at = Instant::now();
                match said?.ok()? {
                    Message::Binary(sealed) => {
                        // Something is wrong with the connection, and the page begins a new one.
                        let said = phone.seal.open(&sealed)?;
                        let Ok(asked) = serde_json::from_slice::<Asked>(&said) else { continue };
                        let number = asked.number;
                        if orders.try_send(asked).is_err() {
                            let problem = Some("The device takes too long to respond".into());
                            phone.say(&Done { done: number, problem }).await?;
                        }
                    }
                    Message::Close(_) => return None,
                    _ => {}
                }
            }
            _ = asks.tick() => {
                if heard_at.elapsed() > SILENCE {
                    return None;
                }
                phone.send(Message::Ping(Bytes::new())).await?;
            }
        }
    }
}

/// Does what somebody wants, one after the other. What was pressed last is still done after the phone has left.
fn works(remotes: &Remotes, device: Uuid) -> (mpsc::Sender<Asked>, mpsc::Receiver<Done>) {
    let plugins = remotes.0.plugins.clone();
    let (orders, mut asked) = mpsc::channel::<Asked>(WAITING);
    let (says, results) = mpsc::channel(WAITING);
    tokio::spawn(async move {
        while let Some(Asked { number, command }) = asked.recv().await {
            let problem = if MAY.contains(&&*command.name) {
                match plugins.use_device(device, command, false).await {
                    Ok(()) => None,
                    Err(PluginsError::Refused(words)) => Some(words),
                    Err(error) => {
                        tracing::warn!(%error, "A phone couldn't use a device");
                        Some("Something went wrong on the hub".into())
                    }
                }
            } else {
                Some("This needs the app of your hub".into())
            };
            let _ = says.send(Done { done: number, problem }).await;
        }
    });
    (orders, results)
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::COMMANDS;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_phone_sees_only_what_a_remote_control_is_for() {
        for command in MAY {
            assert!(COMMANDS.iter().any(|(name, _)| name == command), "{command}");
        }
        let tv = json!({
            "id": Uuid::nil(), "plugin": Uuid::nil(), "name": "TV", "kind": "media", "what": "tv", "state": "playing", "is_on": true,
            "can": ["press", "off", "pair"], "reachable": true, "changed_at": "2027-01-02T12:00:00Z",
            "details": { "buttons": ["up", "ok", "jump"], "title": "Aurora", "more_about_the_home": "Attic" },
        });
        let now = Now::of(serde_json::from_value(tv.clone()).unwrap());
        assert_eq!(now.can, ["press", "off"]);
        assert_eq!(
            now.buttons.iter().map(|button| (button.name, button.held)).collect::<Vec<_>>(),
            [("up", "repeats"), ("ok", "more"),]
        );
        assert!(now.is_playing && now.is_tv && !now.types);
        assert_eq!((&*now.how, now.title.as_deref()), ("Playing", Some("Aurora")));
        assert!(!serde_json::to_string(&now).unwrap().contains("Attic"));

        let mut waits = tv;
        waits["details"]["needs_permission"] = true.into();
        assert!(Now::of(serde_json::from_value(waits).unwrap()).buttons.is_empty());
    }
}
