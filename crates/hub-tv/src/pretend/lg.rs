//! A TV of LG.

use super::*;

/// The app that the TV has, and where a cable leads.
const APPS: [(&str, &str); 4] = [
    ("com.webos.app.livetv", "Live TV"),
    ("netflix", "Netflix"),
    ("youtube.leanback.v4", "YouTube"),
    ("com.webos.app.hdmi1", "HDMI 1"),
];
const KEY: &str = "5d3c8a";

/// It has a quick start, so it goes on listening while it's off.
pub async fn lg(name: &str) -> io::Result<Pretended> {
    let (listener, parts) = (TcpListener::bind((LOCAL, 0)).await?, TcpListener::bind((LOCAL, 0)).await?);
    let (address, place) = (listener.local_addr()?, parts.local_addr()?);
    let (now, callbacks) = (watch::Sender::new(Now::default()), Arc::<Mutex<Vec<String>>>::default());
    let about = described("MediaRenderer", "LG Electronics", "LG TV", name, "2c64", &[VOLUME, TRANSPORT]);
    let (is, to) = (now.clone(), callbacks.clone());
    let answer = move |asked: Asked| match asked.path.as_str() {
        "/dmr" => (StatusCode::OK, about.clone()),
        _ => upnp(&asked, &is, &to),
    };
    Ok(Pretended {
        found: Found {
            id: "lg/2c64".into(),
            way: Way::Lg,
            name: name.into(),
            maker: "LG".into(),
            model: "OLED55X".into(),
            is_tv: true,
            address,
            description: Some(format!("http://{place}/dmr")),
            adapters: vec!["64:1c:ae:00:00:02".into()],
            also: Vec::new(),
            cast: None,
        },
        _serves: vec![
            lasting(serve(parts, answer)),
            lasting(tell(callbacks, now.subscribe())),
            lasting(listen(listener, now.clone())),
        ],
        now,
    })
}

async fn listen(listener: TcpListener, now: watch::Sender<Now>) {
    let tls = sealed();
    let mut lines = JoinSet::new();
    while let Ok((stream, _)) = listener.accept().await {
        let (tls, now) = (tls.clone(), now.clone());
        lines.spawn(async move {
            let _ = hear_one(tls, stream, now).await;
        });
    }
}

async fn hear_one(tls: TlsAcceptor, stream: TcpStream, now: watch::Sender<Now>) -> Option<()> {
    let at = stream.local_addr().ok()?;
    let sealed = tls.accept(stream).await.ok()?;
    let mut path = String::new();
    #[expect(clippy::result_large_err, reason = "the library wants it like that")]
    let see = |request: &tokio_tungstenite::tungstenite::handshake::server::Request, answer| {
        path = request.uri().path().to_owned();
        Ok(answer)
    };
    let mut line = accept_hdr_async(sealed, see).await.ok()?;
    if path == "/buttons" {
        while let Some(Ok(Message::Text(text))) = line.next().await {
            press(text.lines().find_map(|line| line.strip_prefix("name:"))?, &now);
        }
        return None;
    }
    let (mut changes, mut follows) = (now.subscribe(), Vec::<(Value, String)>::new());
    let mut is_known = false;
    loop {
        let heard = tokio::select! {
            heard = line.next() => heard?.ok()?,
            Ok(()) = changes.changed() => {
                let is = changes.borrow_and_update().clone();
                for (id, place) in &follows {
                    let says = json!({ "id": id, "type": "response", "payload": said_about(place, &is)? });
                    line.send(Message::text(says.to_string())).await.ok()?;
                }
                continue;
            }
        };
        let Message::Text(text) = heard else { continue };
        let asked: Value = serde_json::from_str(&text).ok()?;
        let (id, with) = (&asked["id"], &asked["payload"]);
        let place = asked["uri"].as_str().unwrap_or_default().trim_start_matches("ssap://");
        let says = match asked["type"].as_str()? {
            "hello" => json!({ "id": id, "type": "hello", "payload": { "deviceUUID": "2c64", "deviceOS": "webOS" } }),
            "register" => {
                // Newer ones don't accept what others sign.
                assert!(with["manifest"].get("signatures").is_none());
                if with["client-key"] != json!(KEY) {
                    let asks = json!({ "id": id, "type": "response", "payload": { "pairingType": "PROMPT" } });
                    line.send(Message::text(asks.to_string())).await.ok()?;
                    if !now.borrow().allows {
                        let no = json!({ "id": id, "type": "error", "error": "403 User denied access" });
                        line.send(Message::text(no.to_string())).await.ok()?;
                        continue;
                    }
                }
                is_known = true;
                json!({ "id": id, "type": "registered", "payload": { "client-key": KEY } })
            }
            _ if place == "system/getSystemInfo" => {
                json!({ "id": id, "type": "response", "payload": { "modelName": "OLED55X", "returnValue": true } })
            }
            _ if !is_known => json!({ "id": id, "type": "error", "error": "401 insufficient permissions" }),
            kind => {
                if kind == "subscribe" {
                    follows.push((id.clone(), place.to_owned()));
                }
                let is = now.borrow().clone();
                let payload = match said_about(place, &is) {
                    Some(payload) => payload,
                    None if place.ends_with("getPointerInputSocket") => {
                        json!({ "returnValue": true, "socketPath": format!("wss://{at}/buttons") })
                    }
                    None => json!({ "returnValue": does(place, with, &now) }),
                };
                json!({ "id": id, "type": "response", "payload": payload })
            }
        };
        line.send(Message::text(says.to_string())).await.ok()?;
    }
}

fn said_about(place: &str, now: &Now) -> Option<Value> {
    Some(match place {
        "com.webos.service.tvpower/power/getPowerState" => {
            json!({ "state": if now.is_on { "Active" } else { "Active Standby" }, "returnValue": true })
        }
        "com.webos.applicationManager/getForegroundAppInfo" => {
            let id = APPS.iter().find(|(_, name)| now.app.as_deref() == Some(name)).map_or("", |(id, _)| id);
            json!({ "appId": id, "returnValue": true })
        }
        "audio/getVolume" => {
            let status = json!({ "volume": now.volume, "muteStatus": now.is_muted, "maxVolume": 100 });
            json!({ "volumeStatus": status, "returnValue": true })
        }
        "audio/getStatus" => json!({ "volume": now.volume, "mute": now.is_muted, "returnValue": true }),
        "com.webos.applicationManager/listLaunchPoints" => {
            let all: Vec<_> = APPS.iter().map(|(id, name)| json!({ "id": id, "title": name })).collect();
            json!({ "launchPoints": all, "returnValue": true })
        }
        "tv/getExternalInputList" => {
            let one = json!({ "id": "HDMI_1", "label": "HDMI 1", "appId": "com.webos.app.hdmi1", "connected": true });
            json!({ "devices": [one], "returnValue": true })
        }
        "com.webos.service.ime/registerRemoteKeyboard" => {
            json!({ "currentWidget": { "focus": now.wants_text }, "focusChanged": true })
        }
        "com.webos.service.connectionmanager/getinfo" => {
            json!({ "wiredInfo": { "macAddress": "64:1c:ae:00:00:03" }, "returnValue": true })
        }
        _ => return None,
    })
}

/// Says whether it can do that.
fn does(place: &str, with: &Value, now: &watch::Sender<Now>) -> bool {
    let open = |id: &Value| {
        let app = APPS.iter().find(|(known, _)| json!(known) == *id).map(|(_, name)| (*name).to_owned());
        let is_there = app.is_some();
        now.send_modify(|now| now.app = app);
        is_there
    };
    match place {
        "system/turnOff" => now.send_modify(|now| now.is_on = false),
        "system/turnOn" => now.send_modify(|now| now.is_on = true),
        "audio/setVolume" => now.send_modify(|now| now.volume = with["volume"].as_u64().unwrap_or_default() as u32),
        "audio/setMute" => now.send_modify(|now| now.is_muted = with["mute"] == json!(true)),
        "system.launcher/launch" => return open(&with["id"]),
        "tv/switchInput" => return with["inputId"] == json!("HDMI_1") && open(&json!("com.webos.app.hdmi1")),
        "com.webos.service.ime/insertText" => {
            now.send_modify(|now| now.typed = with["text"].as_str().map(str::to_owned));
        }
        _ => return false,
    }
    true
}

fn press(key: &str, now: &watch::Sender<Now>) {
    now.send_modify(|now| {
        now.pressed.push(key.into());
        match key {
            "HOME" => (now.app, now.wants_text) = (None, false),
            "BACK" => now.wants_text = false,
            "ENTER" if now.app.is_some() => now.wants_text = !now.wants_text,
            "VOLUMEUP" => now.volume = (now.volume + 1).min(100),
            "VOLUMEDOWN" => now.volume = now.volume.saturating_sub(1),
            "MUTE" => now.is_muted = !now.is_muted,
            _ => {}
        }
    });
}
