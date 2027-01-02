//! Two TVs, a Chromecast and a speaker that exist only in this program. They speak the same languages as the real ones, for
//! tests and to try the remote control without a TV.

mod android;
mod lg;

use std::{
    collections::BTreeMap,
    convert::Infallible,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
};

use bytes::Bytes;
use data_encoding::BASE64;
use futures::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, Response, StatusCode, body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use rcgen::{CertifiedKey, generate_simple_self_signed};
use rustls::{ServerConfig, crypto::aws_lc_rs, pki_types::PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::{accept_hdr_async, tungstenite::Message};

use crate::{
    Found, Way,
    cast::{self, about},
    http::{Lasts, ask},
    upnp::escaped,
};

pub use android::android;
pub use lg::lg;

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const TOKEN: &str = "40213377";

/// What the pretended devices are like right now, and what has happened to them.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub is_on: bool,
    pub volume: u32,
    pub is_muted: bool,
    /// `PLAYING`, `PAUSED_PLAYBACK` or `STOPPED`.
    pub plays: String,
    pub title: String,
    pub by: String,
    /// What it was given to play.
    pub address: String,
    /// The buttons that were pressed, as the device calls them.
    pub pressed: Vec<String>,
    pub app: Option<String>,
    pub typed: Option<String>,
    /// There is a field for text on the screen. In an app, OK opens one and closes it again.
    pub wants_text: bool,
    /// What somebody in front of the TV answers when it asks.
    pub allows: bool,
    /// What it shows on its screen for whoever wants to connect.
    pub code: Option<String>,
    /// A TV that was turned on a moment ago can't set its volume yet.
    pub is_ready: bool,
}

impl Default for Now {
    fn default() -> Self {
        Self {
            is_on: true,
            volume: 20,
            is_muted: false,
            plays: "STOPPED".into(),
            title: String::new(),
            by: String::new(),
            address: String::new(),
            pressed: Vec::new(),
            app: None,
            typed: None,
            wants_text: false,
            allows: true,
            code: None,
            is_ready: true,
        }
    }
}

/// One of them, for as long as somebody has it.
pub struct Pretended {
    pub found: Found,
    pub now: watch::Sender<Now>,
    _serves: Vec<Lasts>,
}

impl Pretended {
    pub fn change(&self, change: impl FnOnce(&mut Now)) {
        self.now.send_modify(change);
    }
}

fn lasting(task: impl Future<Output = ()> + Send + 'static) -> Lasts {
    Lasts(tokio::spawn(task).abort_handle())
}

/// Two ports next to each other, as the real TV has them.
async fn two_ports() -> io::Result<(TcpListener, TcpListener)> {
    loop {
        let one = TcpListener::bind((LOCAL, 0)).await?;
        let next = one.local_addr()?.port().checked_add(1);
        if let Some(next) = next
            && let Ok(two) = TcpListener::bind((LOCAL, next)).await
        {
            return Ok((one, two));
        }
    }
}

fn sealed() -> TlsAcceptor {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(["pretended.local".to_owned()]).expect("the name is fine");
    let key = PrivatePkcs8KeyDer::from(signing_key.serialize_der());
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("the provider knows all versions")
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key.into())
        .expect("the key belongs to the certificate");
    TlsAcceptor::from(Arc::new(config))
}

struct Asked {
    method: Method,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

/// Answers every question with what `answer` makes of it.
async fn serve(listener: TcpListener, answer: impl Fn(Asked) -> (StatusCode, String) + Send + Sync + 'static) {
    let answer = Arc::new(answer);
    let mut lines = JoinSet::new();
    while let Ok((stream, _)) = listener.accept().await {
        let answer = answer.clone();
        lines.spawn(async move {
            let service = service_fn(async |request: Request<Incoming>| {
                let (parts, body) = request.into_parts();
                let body = body.collect().await.map(|body| body.to_bytes()).unwrap_or_default();
                let text = |value: &hyper::header::HeaderValue| value.to_str().unwrap_or_default().to_owned();
                let asked = Asked {
                    method: parts.method,
                    path: parts.uri.path().to_owned(),
                    headers: parts.headers.iter().map(|(name, value)| (name.to_string(), text(value))).collect(),
                    body: String::from_utf8_lossy(&body).into_owned(),
                };
                let (status, says) = match asked.path.as_str() {
                    PICTURE => (StatusCode::OK, Bytes::from_static(include_bytes!("cover.jpg"))),
                    _ => {
                        let (status, says) = answer(asked);
                        (status, Bytes::from(says))
                    }
                };
                let mut answer = Response::new(Full::new(says));
                *answer.status_mut() = status;
                answer.headers_mut().insert("sid", "uuid:pretended".parse().expect("it's a word"));
                Ok::<_, Infallible>(answer)
            });
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
        });
    }
}

/// Tells everybody who wanted to know that something is new.
async fn tell(callbacks: Arc<Mutex<Vec<String>>>, mut now: watch::Receiver<Now>) {
    while now.changed().await.is_ok() {
        now.borrow_and_update();
        let all = callbacks.lock().clone();
        for callback in all {
            let method = Method::from_bytes(b"NOTIFY").expect("it's a word");
            let _ = ask(method, &callback, &[("nt", "upnp:event")], "<e/>".into()).await;
        }
    }
}

/// Where the cover of everything that they play is.
const PICTURE: &str = "/cover.jpg";
const VOLUME: &str = "RenderingControl";
const TRANSPORT: &str = "AVTransport";

fn described(kind: &str, maker: &str, model: &str, name: &str, id: &str, services: &[&str]) -> String {
    let services = services.iter().map(|one| {
        format!(
            "<service><serviceType>urn:schemas-upnp-org:service:{one}:1</serviceType>\
             <controlURL>/control/{one}</controlURL><eventSubURL>/event/{one}</eventSubURL></service>"
        )
    });
    format!(
        "<root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device><deviceType>urn:schemas-upnp-org:device:{kind}:1\
         </deviceType><friendlyName>{name}</friendlyName><roomName>{name}</roomName><manufacturer>{maker}</manufacturer>\
         <modelName>{model}</modelName><UDN>uuid:{id}</UDN><serviceList>{}</serviceList></device></root>",
        services.collect::<String>()
    )
}

/// The value with this name in a question.
fn said(body: &str, name: &str) -> String {
    let document = roxmltree::Document::parse(body).ok();
    let found = document.as_ref().and_then(|all| all.descendants().find(|node| node.tag_name().name() == name));
    found.and_then(|node| node.text()).unwrap_or_default().to_owned()
}

/// What every device with UPnP does.
fn upnp(asked: &Asked, now: &watch::Sender<Now>, callbacks: &Mutex<Vec<String>>) -> (StatusCode, String) {
    if asked.method.as_str() == "SUBSCRIBE" {
        if let Some(callback) = asked.headers.get("callback") {
            callbacks.lock().push(callback.trim_matches(['<', '>']).to_owned());
        }
        return (StatusCode::OK, String::new());
    }
    let action = asked.headers.get("soapaction").and_then(|all| all.trim_matches('"').rsplit('#').next());
    let action = action.unwrap_or_default().to_owned();
    let value = |name: &str| said(&asked.body, name);
    let is = now.borrow().clone();
    let plays = |to: &str| now.send_modify(|now| now.plays = to.into());
    let mut says: Vec<(&str, String)> = Vec::new();
    match &*action {
        "GetVolume" => says.push(("CurrentVolume", is.volume.to_string())),
        "SetVolume" => now.send_modify(|now| now.volume = value("DesiredVolume").parse().unwrap_or(now.volume)),
        "GetMute" => says.push(("CurrentMute", u8::from(is.is_muted).to_string())),
        "SetMute" => now.send_modify(|now| now.is_muted = value("DesiredMute") == "1"),
        "GetTransportInfo" => says.push(("CurrentTransportState", is.plays)),
        "GetPositionInfo" => {
            let item = format!(
                "<DIDL-Lite xmlns:dc=\"d\" xmlns:upnp=\"u\" xmlns=\"l\"><item><dc:title>{}</dc:title><dc:creator>{}\
                 </dc:creator><upnp:albumArtURI>{PICTURE}?of={}</upnp:albumArtURI></item></DIDL-Lite>",
                escaped(&is.title),
                escaped(&is.by),
                escaped(&is.title)
            );
            says.extend([("TrackDuration", "0:03:20".into()), ("TrackMetaData", item), ("TrackURI", is.address)]);
        }
        "GetCurrentTransportActions" => says.push(("Actions", "Set, Stop, Pause, Play, Next, Previous".into())),
        "GetMediaInfo" => {}
        "SetAVTransportURI" => now.send_modify(|now| {
            now.address = value("CurrentURI");
            now.title = said(&value("CurrentURIMetaData"), "title");
            now.by = String::new();
        }),
        "Play" => plays("PLAYING"),
        "Pause" => plays("PAUSED_PLAYBACK"),
        "Stop" => plays("STOPPED"),
        "Next" | "Previous" => now.send_modify(|now| now.pressed.push(action.clone())),
        "GetZoneGroupState" => {
            let state = "<ZoneGroupState><ZoneGroups><ZoneGroup Coordinator=\"RINCON_1\" ID=\"1\">\
                         <ZoneGroupMember UUID=\"RINCON_1\" ZoneName=\"Kitchen\"/></ZoneGroup></ZoneGroups></ZoneGroupState>";
            says.push(("ZoneGroupState", state.into()));
        }
        "Browse" => {
            let list = "<DIDL-Lite xmlns:dc=\"d\" xmlns:r=\"r\" xmlns=\"l\">\
                        <item><dc:title>Radio Example</dc:title><res>x-sonosapi-stream:s1</res>\
                        <r:resMD>&lt;DIDL-Lite xmlns:dc=\"d\"&gt;&lt;dc:title&gt;Radio Example&lt;/dc:title&gt;\
                        &lt;/DIDL-Lite&gt;</r:resMD></item>\
                        <item><dc:title>Quiet evening</dc:title><res>x-rincon-cpcontainer:1</res></item></DIDL-Lite>";
            says.push(("Result", list.into()));
        }
        "AddURIToQueue" | "RemoveAllTracksFromQueue" => {}
        _ => return (StatusCode::INTERNAL_SERVER_ERROR, "<e><errorCode>401</errorCode></e>".into()),
    }
    let says = says.iter().map(|(name, value)| format!("<{name}>{}</{name}>", escaped(value))).collect::<String>();
    let body = format!("<s:Envelope xmlns:s=\"s\"><s:Body><u:{action}Response xmlns:u=\"u\">{says}</u:{action}Response></s:Body></s:Envelope>");
    (StatusCode::OK, body)
}

/// A speaker of Sonos.
pub async fn sonos(name: &str) -> io::Result<Pretended> {
    let listener = TcpListener::bind((LOCAL, 0)).await?;
    let address = listener.local_addr()?;
    let (now, callbacks) = (watch::Sender::new(Now::default()), Arc::<Mutex<Vec<String>>>::default());
    let services = [VOLUME, TRANSPORT, "ZoneGroupTopology", "ContentDirectory"];
    let about = described("ZonePlayer", "Sonos, Inc.", "Sonos Era 300", name, "RINCON_1", &services);
    let (is, to) = (now.clone(), callbacks.clone());
    let answer = move |asked: Asked| match asked.path.as_str() {
        "/xml/device_description.xml" => (StatusCode::OK, about.clone()),
        _ => upnp(&asked, &is, &to),
    };
    Ok(Pretended {
        found: Found {
            id: "sonos/RINCON_1".into(),
            way: Way::Sonos,
            name: name.into(),
            maker: "Sonos".into(),
            model: "Era 300".into(),
            is_tv: false,
            address,
            description: Some(format!("http://{address}/xml/device_description.xml")),
            adapters: Vec::new(),
            also: Vec::new(),
            cast: None,
        },
        _serves: vec![lasting(serve(listener, answer)), lasting(tell(callbacks, now.subscribe()))],
        now,
    })
}

/// The apps that the TV has, by their ids there.
const APPS: [(&str, &str); 3] = [("3201907018807", "Netflix"), ("111299001912", "YouTube"), ("3201606009684", "Spotify")];

/// A TV of Samsung.
pub async fn samsung(name: &str) -> io::Result<Pretended> {
    let (listener, line) = two_ports().await?;
    let address = listener.local_addr()?;
    let (now, callbacks) = (watch::Sender::new(Now::default()), Arc::<Mutex<Vec<String>>>::default());
    let about = described("MediaRenderer", "Samsung Electronics", "QX65", name, "0b2a", &[VOLUME, TRANSPORT]);
    let (is, to, called) = (now.clone(), callbacks.clone(), name.to_owned());
    let answer = move |asked: Asked| {
        let (is_on, app) = (is.borrow().is_on, is.borrow().app.clone());
        if asked.path == "/api/v2/" {
            let state = if is_on { "on" } else { "standby" };
            let device = json!({
                "id": "uuid:0b2a", "udn": "uuid:0b2a", "type": "Samsung SmartTV", "name": format!("[TV] {called}"),
                "modelName": "QX65", "PowerState": state, "TokenAuthSupport": "true", "wifiMac": "64:1c:ae:00:00:01",
            });
            return (StatusCode::OK, json!({ "device": device }).to_string());
        }
        if let Some(id) = asked.path.strip_prefix("/api/v2/applications/") {
            let Some((id, name)) = APPS.iter().find(|(known, _)| *known == id) else {
                return (StatusCode::NOT_FOUND, "{}".into());
            };
            if asked.method == Method::POST {
                is.send_modify(|now| now.app = Some((*name).into()));
            }
            let says = json!({ "id": id, "name": name, "visible": app.as_deref() == Some(name) });
            return (StatusCode::OK, says.to_string());
        }
        match asked.path.as_str() {
            "/dmr" if !is.borrow().is_ready => (StatusCode::SERVICE_UNAVAILABLE, String::new()),
            "/dmr" => (StatusCode::OK, about.clone()),
            _ => upnp(&asked, &is, &to),
        }
    };
    Ok(Pretended {
        found: Found {
            id: "samsung/0b2a".into(),
            way: Way::Samsung,
            name: name.into(),
            maker: "Samsung".into(),
            model: "QX65".into(),
            is_tv: true,
            address,
            description: Some(format!("http://{address}/dmr")),
            adapters: vec!["64:1c:ae:00:00:01".into()],
            also: Vec::new(),
            cast: None,
        },
        _serves: vec![
            lasting(serve(listener, answer)),
            lasting(tell(callbacks, now.subscribe())),
            lasting(hear_buttons(line, now.clone())),
        ],
        now,
    })
}

async fn hear_buttons(listener: TcpListener, now: watch::Sender<Now>) {
    let tls = sealed();
    // They end together with the device.
    let mut lines = JoinSet::new();
    while let Ok((stream, _)) = listener.accept().await {
        let (tls, now) = (tls.clone(), now.clone());
        lines.spawn(async move {
            let _ = hear_one(tls, stream, now).await;
        });
    }
}

async fn hear_one(tls: TlsAcceptor, stream: TcpStream, now: watch::Sender<Now>) -> Option<()> {
    let sealed = tls.accept(stream).await.ok()?;
    let mut with = String::new();
    #[expect(clippy::result_large_err, reason = "the library wants it like that")]
    let see = |request: &tokio_tungstenite::tungstenite::handshake::server::Request, answer| {
        with = request.uri().query().unwrap_or_default().to_owned();
        Ok(answer)
    };
    let mut line = accept_hdr_async(sealed, see).await.ok()?;
    let knows = with.split('&').any(|one| one == format!("token={TOKEN}"));
    if !knows && !now.borrow().allows {
        let no = json!({ "event": "ms.channel.unauthorized" });
        return line.send(Message::text(no.to_string())).await.ok();
    }
    let data = if knows { json!({ "clients": [] }) } else { json!({ "token": TOKEN }) };
    line.send(Message::text(json!({ "event": "ms.channel.connect", "data": data }).to_string())).await.ok()?;
    let (mut changes, mut wanted) = (now.subscribe(), false);
    loop {
        let heard = tokio::select! {
            heard = line.next() => heard?.ok()?,
            Ok(()) = changes.changed() => {
                let (is_on, wants) = {
                    let now = changes.borrow_and_update();
                    (now.is_on, now.wants_text)
                };
                // A TV that turns off hangs up.
                if !is_on {
                    return line.close(None).await.ok();
                }
                if std::mem::replace(&mut wanted, wants) != wants {
                    let event = if wants { "ms.remote.imeStart" } else { "ms.remote.imeEnd" };
                    line.send(Message::text(json!({ "event": event }).to_string())).await.ok()?;
                }
                continue;
            }
        };
        let Message::Text(text) = heard else { continue };
        let says: Value = serde_json::from_str(&text).ok()?;
        let params = &says["params"];
        let key = params["DataOfCmd"].as_str().unwrap_or_default();
        match params["TypeOfRemote"].as_str() {
            Some("SendRemoteKey") if params["Cmd"] != json!("Release") => now.send_modify(|now| {
                now.pressed.push(key.into());
                match key {
                    "KEY_POWER" => now.is_on = !now.is_on,
                    "KEY_HOME" => (now.app, now.wants_text) = (None, false),
                    "KEY_RETURN" => now.wants_text = false,
                    "KEY_ENTER" if now.app.is_some() => now.wants_text = !now.wants_text,
                    "KEY_VOLUP" => now.volume = (now.volume + 1).min(100),
                    "KEY_VOLDOWN" => now.volume = now.volume.saturating_sub(1),
                    "KEY_MUTE" => now.is_muted = !now.is_muted,
                    _ => {}
                }
            }),
            Some("SendInputString") => {
                let typed = params["Cmd"].as_str().and_then(|text| BASE64.decode(text.as_bytes()).ok());
                let typed = typed.map(|typed| String::from_utf8_lossy(&typed).into_owned());
                now.send_modify(|now| now.typed = typed);
            }
            _ => {}
        }
    }
}

/// A Chromecast.
pub async fn cast(name: &str) -> io::Result<Pretended> {
    let listener = TcpListener::bind((LOCAL, 0)).await?;
    let address: SocketAddr = listener.local_addr()?;
    let (now, tls) = (watch::Sender::new(Now::default()), sealed());
    let is = now.clone();
    let serves = async move {
        let mut lines = JoinSet::new();
        while let Ok((stream, _)) = listener.accept().await {
            let (tls, now) = (tls.clone(), is.clone());
            lines.spawn(async move {
                let _ = cast_to_one(tls, stream, now).await;
            });
        }
    };
    Ok(Pretended {
        found: Found {
            id: "cast/6f1ee6ab".into(),
            way: Way::Cast,
            name: name.into(),
            maker: "Google".into(),
            model: "Chromecast".into(),
            is_tv: true,
            address,
            description: None,
            adapters: Vec::new(),
            also: Vec::new(),
            cast: None,
        },
        _serves: vec![lasting(serves)],
        now,
    })
}

async fn cast_to_one(tls: TlsAcceptor, stream: TcpStream, now: watch::Sender<Now>) -> Option<()> {
    let (mut from, mut to) = tokio::io::split(tls.accept(stream).await.ok()?);
    let mut changes = now.subscribe();
    let (heard, mut hears) = tokio::sync::mpsc::channel(16);
    let _reads = lasting(async move {
        while let Ok(message) = cast::next(&mut from).await {
            if heard.send(message).await.is_err() {
                return;
            }
        }
    });
    loop {
        let mut says: Vec<(&str, &str, Value)> = Vec::new();
        tokio::select! {
            message = hears.recv() => {
                let message = message?;
                let asked: Value = serde_json::from_str(&message.says).ok()?;
                let number = &asked["requestId"];
                let plays = |to: &str| now.send_modify(|now| now.plays = to.into());
                match (&*message.about, asked["type"].as_str()?) {
                    (about::PULSE, "PING") => says.push(("receiver-0", about::PULSE, json!({ "type": "PONG" }))),
                    (about::DEVICE, kind) => {
                        now.send_modify(|now| match kind {
                            "LAUNCH" => now.app = Some("Default Media Receiver".into()),
                            "STOP" => (now.app, now.plays) = (None, "STOPPED".into()),
                            "SET_VOLUME" => {
                                let volume = &asked["volume"];
                                if let Some(level) = volume["level"].as_f64() {
                                    now.volume = (level * 100.).round() as u32;
                                }
                                now.is_muted = volume["muted"].as_bool().unwrap_or(now.is_muted);
                            }
                            _ => {}
                        });
                        says.push(("receiver-0", about::DEVICE, device_says(&now.borrow(), number)));
                    }
                    (about::MEDIA, kind) => {
                        match kind {
                            "PLAY" => plays("PLAYING"),
                            "PAUSE" => plays("PAUSED_PLAYBACK"),
                            "STOP" => plays("STOPPED"),
                            "LOAD" => now.send_modify(|now| {
                                let media = &asked["media"];
                                now.address = media["contentId"].as_str().unwrap_or_default().into();
                                now.title = media["metadata"]["title"].as_str().unwrap_or_default().into();
                                now.plays = "PLAYING".into();
                            }),
                            _ => {}
                        }
                        says.push(("app-1", about::MEDIA, media_says(&now.borrow(), number)));
                    }
                    _ => {}
                }
            }
            Ok(()) = changes.changed() => {
                let now = changes.borrow_and_update().clone();
                says.push(("receiver-0", about::DEVICE, device_says(&now, &json!(0))));
                if now.app.is_some() {
                    says.push(("app-1", about::MEDIA, media_says(&now, &json!(0))));
                }
            }
        }
        for (from, about, says) in says {
            let message =
                cast::Message { from: from.into(), to: "*".into(), about: about.into(), says: says.to_string() };
            to.write_all(&message.write()).await.ok()?;
            to.flush().await.ok()?;
        }
    }
}

fn device_says(now: &Now, number: &Value) -> Value {
    let apps = now.app.iter().map(|name| {
        json!({
            "appId": "CC1AD845", "displayName": name, "sessionId": "1", "transportId": "app-1", "isIdleScreen": false,
            "namespaces": [{ "name": about::MEDIA }],
        })
    });
    let volume = json!({ "level": f64::from(now.volume) / 100., "muted": now.is_muted, "controlType": "attenuation" });
    let status = json!({ "applications": apps.collect::<Vec<_>>(), "volume": volume });
    json!({ "type": "RECEIVER_STATUS", "requestId": number, "status": status })
}

fn media_says(now: &Now, number: &Value) -> Value {
    let state = match &*now.plays {
        "PLAYING" => "PLAYING",
        "PAUSED_PLAYBACK" => "PAUSED",
        _ => "IDLE",
    };
    let media = json!({ "contentId": now.address, "metadata": { "title": now.title, "artist": now.by } });
    let status = json!([{
        "mediaSessionId": 1, "playerState": state, "supportedMediaCommands": 15, "media": media,
    }]);
    json!({ "type": "MEDIA_STATUS", "requestId": number, "status": status })
}
