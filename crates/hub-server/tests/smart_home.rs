//! The hub and its own smart home, which is a program next to it. Here, a made-up one is on the other end of the line.

mod common;

use std::{collections::HashMap, io::Cursor, path::Path, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::get,
};
use common::{TestHub, family, hears, refusal};
use data_encoding::{BASE64, BASE64URL_NOPAD};
use futures::{SinkExt, StreamExt};
use hub_automations::{Layout, TestHome};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, ProblemCode,
        homes::AUTOMATIONS,
        house::{
            AUTOMATIC, AddNearby, AddedNearby, AskGraph, AskPreview, AutomationState, ByHand, ChangeAppliance, ChangeDevice,
            ChangeNearby, ChangeOtherApps,
            ChangePlaying, Command, Contact,
            ContactState, Day, Device, DeviceDetails, DeviceKind, FinishImport, Graph, GraphColumn, HOUSE, InBackup,
            InScene, Inside, LATER, Later, Link, Meaning, NEARBY, Nearby, NewAppliance, OldAppliance, OldAutomation, OldKind,
            OTHER_APPS, OtherApp, OtherSystem, PHONE_REMOTES, PLAYING, PRESS, Play, PreviewStep, SaveAutomation, SetRoomHeating, SetScene, SetSchedule, UseDevice, WeeklyChange,
            inside_topic,
        },
        plugins::{BuildPlugin, Step},
    },
};
use hub_house_line::{
    Appliance, Ask, Cover, Door, FileNow, Floor, Guest, GuestNow, Imported, InCode, InOtherApps, Medium, News, PreviewRow, Rooms, Row, RuleFile,
    RuleLine, RulesNow, RulesPreview, RulesTried,
};
use hub_remote::seal::{Seal, Side, hello};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};
use uuid::Uuid;

fn heater(device: Uuid, is_on: bool) -> Row {
    Row {
        key: format!("{device}/1"),
        name: "Heater".into(),
        kind: DeviceKind::Switch,
        room: Some("Hall".into()),
        floor: Some(Floor { name: "Upstairs".into(), level: Some(1.) }),
        is_on: Some(is_on),
        details: DeviceDetails { power: is_on.then_some(1200.), inside: Some(device), ..DeviceDetails::default() },
        can: vec!["on".into(), "off".into()],
        reachable: true,
        ..Row::default()
    }
}

const TV: Uuid = Uuid::from_u128(7);

fn tv(inside: Uuid) -> Row {
    Row {
        key: Guest::key(inside),
        name: "Living room TV".into(),
        kind: DeviceKind::Media,
        what: Some("tv".into()),
        is_on: Some(true),
        state: Some("on".into()),
        details: DeviceDetails {
            inside: Some(inside),
            is_media: true,
            buttons: vec!["up".into(), "ok".into()],
            apps: vec!["Netflix".into()],
            plays: vec!["image".into(), "video".into()],
            ..DeviceDetails::default()
        },
        can: ["on", "off", "app", PRESS].map(Into::into).to_vec(),
        reachable: true,
        ..Row::default()
    }
}

fn nearby() -> Nearby {
    let (id, name) = ("samsung/0b2a".into(), "Living room TV".into());
    Nearby { id, name, maker: "Samsung".into(), model: "QX65".into(), is_tv: true, asks: true, dismissed: false }
}

fn guest_now(id: Uuid, by_hand: Option<ByHand>) -> GuestNow {
    GuestNow { id, graph: Some("is_on".into()), by_hand, later: Some(Vec::new()) }
}

fn set_by_hand() -> ByHand {
    ByHand { until: None, automation: Some("evening".into()), wants: Command::new("on"), by: None }
}

/// The way that the real one does it, in a home without devices.
fn try_out(files: Vec<RuleFile>, about: Vec<String>) -> RulesTried {
    let home = TestHome { devices: vec![], place: None, layout: Layout::default(), offset: Arc::new(|_| 60) };
    let work = move || hub_automations::try_out(&home, &files, &about, Duration::from_secs(20));
    std::thread::Builder::new().stack_size(4 * 1024 * 1024).spawn(work).unwrap().join().unwrap()
}

/// A smart home with one heater, which says what the hub asks for and does it. It remembers what it's called.
async fn smart_home(door: Door, device: Uuid, asked: Arc<Mutex<Vec<Ask>>>, mut says: mpsc::UnboundedReceiver<News>) {
    let mut caller = door.wait().await.unwrap();
    let news = caller.news();
    let named = |ask: &Ask| if let Ask::Rename { name, .. } = ask { Some(name.clone()) } else { None };
    let name = asked.lock().iter().rev().find_map(named);
    let answer = async {
        let (mut files, mut by_hand, mut rooms) = (Vec::new(), HashMap::new(), Rooms::default());
        while let Some((ask, reply)) = caller.next().await {
            asked.lock().push(ask.clone());
            let answer = match ask {
                Ask::Follow => {
                    let known = heater(device, true);
                    news(News::All { rows: vec![Row { name: name.clone().unwrap_or(known.name), ..known }] });
                    Value::Null
                }
                Ask::Do { command, .. } if command.name == "off" => {
                    news(News::Changed { rows: vec![heater(device, false)] });
                    Value::Null
                }
                Ask::Do { command, .. } if [AUTOMATIC, PRESS].contains(&&*command.name) => Value::Null,
                Ask::Nearby { .. } => json!([nearby()]),
                // As one that has the home of somebody in Apple Home.
                Ask::OtherApps { .. } => {
                    let code = json!({ "qr": "MT:Y.K90", "digits": "34970112332", "until": Timestamp::now() });
                    let app = OtherApp { number: 1, vendor: 0x1349, home: None };
                    json!({ "is_on": true, "apps": [app], "invitation": code, "rows": [] })
                }
                Ask::DismissNearby { .. } => Value::Null,
                Ask::AddNearby { .. } => {
                    news(News::Changed { rows: vec![tv(TV)] });
                    json!(AddedNearby { inside: TV })
                }
                Ask::Cover { .. } => {
                    let mut file = Vec::new();
                    let picture = image::RgbImage::from_pixel(900, 600, image::Rgb([200, 80, 40]));
                    picture.write_to(&mut Cursor::new(&mut file), image::ImageFormat::Png).unwrap();
                    json!(Cover::File(BASE64.encode(&file)))
                }
                Ask::Play { medium, .. } => {
                    let state = if medium.is_some() { "playing" } else { "on" };
                    news(News::Changed { rows: vec![Row { state: Some(state.into()), ..tv(TV) }] });
                    Value::Null
                }
                Ask::Do { row, command } if command.name == LATER => {
                    let mut later = Vec::new();
                    Later::change(&mut later, &command);
                    if let Some(id) = row.rsplit('/').nth(1).and_then(|id| id.parse().ok()) {
                        let guest = GuestNow { later: Some(later), ..guest_now(id, None) };
                        news(News::Guests { guests: vec![guest] });
                    }
                    Value::Null
                }
                Ask::Do { .. } => {
                    reply.send(Err("Heater: The device doesn't answer".into()));
                    continue;
                }
                Ask::Rename { name, .. } => {
                    news(News::Changed { rows: vec![Row { name, ..heater(device, false) }] });
                    Value::Null
                }
                Ask::Look { .. } => {
                    let contact = Contact {
                        state: ContactState::Connected,
                        since: Timestamp::now(),
                        heard: None,
                        failed: 0,
                        problem: None,
                        way: vec![],
                    };
                    json!(Inside {
                        name: "Heater".into(),
                        about: vec![],
                        contact,
                        values: vec![],
                        happened: vec![],
                        firmware: None
                    })
                }
                Ask::Graph { graph, .. } => {
                    let columns = vec![GraphColumn::default(); graph.columns as usize];
                    json!(Graph { columns, ..Graph::default() })
                }
                Ask::Rules { files: new } => {
                    news(News::Rules { files: new.iter().map(|file| file.name.clone()).collect() });
                    files = new;
                    Value::Null
                }
                Ask::RulesNow => json!(does(&files)),
                Ask::Preview { .. } => {
                    let step = PreviewStep { is_on: Some(true), ..PreviewStep::default() };
                    let row = PreviewRow {
                        key: format!("{device}/1"),
                        name: "Heater".into(),
                        after: vec![step],
                        ..PreviewRow::default()
                    };
                    json!(RulesPreview { rows: vec![row], ..RulesPreview::default() })
                }
                Ask::TryOut { files, about } => json!(try_out(files, about)),
                Ask::Rooms { rooms: new } => {
                    rooms = new;
                    Value::Null
                }
                // Everything here is called after its name.
                Ask::InCode if rooms.layout.rooms.iter().any(|room| room.name == "Bedroom") => json!(InCode {
                    parts: [(format!("{device}/1"), "heater".into()), (format!("{device}/2"), "sensor".into())].into(),
                    types: "/** Heater */\nexport declare const heater: Plug;\n".into(),
                    rooms: rooms.layout.rooms.iter().map(|room| (room.id, room.name.to_lowercase())).collect(),
                    ..InCode::default()
                }),
                // The check of the types needs a compiler from the internet.
                Ask::InCode => {
                    reply.send(Err("No types here".into()));
                    continue;
                }
                Ask::LookInto { backup } => {
                    let content = tokio::fs::read(&backup).await.unwrap();
                    json!(in_backup(&content))
                }
                // Now it knows which of its devices the old ones meant.
                Ask::Import { all, .. } => {
                    assert!(all, "the lamps as well");
                    let InBackup { automations: mut old, mut appliances, .. } = in_backup(&backup());
                    for part in appliances.iter_mut().flat_map(|one| &mut one.parts) {
                        part.part = Some(format!("{device}/{}", &part.name[part.name.len() - 1..]));
                    }
                    let means = |name: &str, part| Meaning {
                        name: name.into(),
                        part: Some(format!("{device}/{part}")),
                        ..Meaning::default()
                    };
                    old[1].means = vec![means("switch.heater", 1)];
                    old[1].code = "- alias: Night\n  triggers: [{trigger: time, at: '22:00:00'}]\n  actions: \
                                   [{action: switch.turn_off, target: {entity_id: switch.heater}}]"
                        .into();
                    old[2].means = vec![means("switch.heater", 1), means("sensor.bed", 2), means("fan.ceiling", 9)];
                    old[3].means = vec![means("switch.heater", 1)];
                    json!(Imported::All { automations: old, appliances })
                }
                Ask::Saved { service, .. } => {
                    assert_eq!(service, "melcloud", "nothing else has a plugin");
                    json!([{ "username": "bob@example.com", "token": KEY }])
                }
                Ask::Called { .. } => json!([{ "name": "Heat pump", "called": "Attic pump", "room": "Attic" }]),
                Ask::Guests { guests, .. } => {
                    let known = |guest: Guest| guest_now(guest.id, by_hand.get(&guest.id).cloned());
                    news(News::Guests { guests: guests.into_iter().map(known).collect() });
                    Value::Null
                }
                // All of them are on, whatever they are made of.
                Ask::Appliances { appliances } => {
                    let row = |one: Appliance| Row {
                        key: Appliance::key(one.id),
                        name: one.name,
                        kind: one.kind,
                        what: one.what,
                        details: DeviceDetails { inside: Some(one.id), ..DeviceDetails::default() },
                        ..heater(one.id, true)
                    };
                    news(News::Changed { rows: appliances.into_iter().map(row).collect() });
                    Value::Null
                }
                // An automation wanted something else.
                Ask::ByHand { device, .. } => {
                    by_hand.insert(device, set_by_hand());
                    news(News::Guests { guests: vec![guest_now(device, Some(set_by_hand()))] });
                    Value::Null
                }
                _ => Value::Null,
            };
            reply.send(Ok(answer));
        }
    };
    let more = caller_news(&news, &mut says);
    tokio::select! {
        () = answer => {}
        () = more => {}
    }
}

/// A backup is large, so that it comes in several pieces.
fn backup() -> Vec<u8> {
    (0..20_000_000_u32).map(|at| (at % 251) as u8).collect()
}

fn in_backup(content: &[u8]) -> InBackup {
    assert!(content == backup(), "something was lost on the way");
    let old = |key: &str, name: &str, kind| OldAutomation {
        key: key.into(),
        name: name.into(),
        kind,
        is_on: true,
        code: json!({
            "platform": "generic_thermostat",
            "options": { "heater": "switch.heater", "target_sensor": "sensor.bed" },
            "target": 18,
        })
        .to_string(),
        means: vec![],
    };
    let appliance = |name: &str, what: Option<&str>, parts: &[&str], is_sure| OldAppliance {
        key: format!("group {name}"),
        name: name.into(),
        kind: DeviceKind::Light,
        what: what.map(Into::into),
        parts: parts.iter().map(|&name| Meaning { name: name.into(), ..Meaning::default() }).collect(),
        is_sure,
        ..OldAppliance::default()
    };
    InBackup {
        devices: vec!["Lamp".into()],
        appliances: vec![
            appliance("Floor lamp", Some("floor_lamp"), &["switch.heater_1"], true),
            appliance("Ceiling lamp", None, &["light.bulb_3", "light.bulb_4"], false),
            appliance("Everything", None, &["light.bulb_3", "switch.heater_1"], false),
        ],
        automations: vec![
            old("automation.1", "Hall light", OldKind::Automation),
            old("automation.2", "Night", OldKind::Automation),
            old("climate.bed", "Bedroom", OldKind::Thermostat),
            OldAutomation {
                code: "- name: Movie\n  entities:\n    switch.heater: 'off'".into(),
                ..old("scene.movie", "Movie", OldKind::Scene)
            },
        ],
        others: vec![
            OtherSystem { key: "melcloud".into(), name: "MELCloud".into(), devices: 1, link: Link::Unknown },
            OtherSystem { key: "sonos".into(), name: "Sonos".into(), devices: 2, link: Link::Unknown },
        ],
        ..InBackup::default()
    }
}

/// What Home Assistant signs in with at MELCloud.
const KEY: &str = "made-up-key";

/// A made-up MELCloud that lets in whoever has one of the `keys`.
async fn melcloud(keys: Arc<Mutex<Vec<&'static str>>>) -> String {
    let list = async move |headers: HeaderMap| {
        let is_right = headers.get("x-mitscontextkey").is_some_and(|key| keys.lock().iter().any(|right| key == right));
        let about =
            json!({ "DeviceType": 0, "Power": true, "OperationMode": 1, "SetTemperature": 21, "RoomTemperature": 20 });
        let pump = json!({ "DeviceID": 7, "BuildingID": 3, "DeviceName": "Heat pump", "Device": about });
        let all = json!([{ "Structure": { "Devices": [pump], "Areas": [], "Floors": [] } }]);
        if is_right { Ok(Json(all)) } else { Err(StatusCode::UNAUTHORIZED) }
    };
    let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = door.local_addr().unwrap();
    let service = Router::new().route("/Mitsubishi.Wifi.Client/User/ListDevices", get(list));
    tokio::spawn(async move { axum::serve(door, service).await.unwrap() });
    format!("app.melcloud.com=http://{address}")
}

/// What the hub hears of nowhere else if the file is private.
fn setting(file: &str) -> Row {
    Row {
        key: format!("{file}/guests"),
        name: "Guests".into(),
        kind: DeviceKind::Setting,
        is_on: Some(false),
        can: vec!["on".into(), "off".into()],
        reachable: true,
        ..Row::default()
    }
}

/// Each file has one rule, which has just turned the heater off. What runs has no empty lines, so it's the second one there.
fn does(files: &[RuleFile]) -> RulesNow {
    let now = |file: &RuleFile| FileNow {
        file: file.name.clone(),
        problem: None,
        rules: vec![json!({ "kind": "whenever", "at": format!("rules/{}:2:1", file.name), "times": 1 })],
        own: file.is_private.then(|| setting(&file.name)).into_iter().collect(),
    };
    let line = |file: &RuleFile| RuleLine {
        at: Timestamp::now(),
        file: Some(file.name.clone()),
        place: Some(format!("rules/{}:2:1", file.name)),
        command: Some(Command::new("off")),
        ..RuleLine::default()
    };
    RulesNow { files: files.iter().map(now).collect(), lines: files.iter().map(line).collect() }
}

async fn caller_news(news: &impl Fn(News) -> bool, says: &mut mpsc::UnboundedReceiver<News>) {
    while let Some(one) = says.recv().await {
        news(one);
    }
}

async fn when(session: &Session, what: &str, is_so: impl Fn(&Device) -> bool) -> Device {
    for _ in 0..200 {
        if let Some(device) = session.house().await.unwrap().into_iter().find(&is_so) {
            return device;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} did not happen: {:?}", session.house().await.unwrap());
}

fn words(error: Error) -> String {
    match error {
        Error::Refused(problem) => problem.title,
        other => panic!("expected words, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hubs_own_devices_are_like_all_others() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    assert!(emil.house().await.unwrap().is_empty());

    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let door = || async { Door::open(&folder).await.unwrap().unwrap() };
    let (say, says) = mpsc::unbounded_channel();
    let runs = tokio::spawn(smart_home(door().await, device, asked.clone(), says));

    let heater = when(&anna, "The heater being there", |device| device.name == "Heater").await;
    assert_eq!((heater.is_on, heater.details.power, heater.reachable), (Some(true), Some(1200.), true));
    let layout = anna.layout().await.unwrap();
    assert_eq!((heater.room.as_deref(), heater.room_id), (Some("Hall"), Some(layout.rooms[0].id)));
    assert_eq!(layout.floors[0].name, "Upstairs", "where it was before counts until somebody says something else");
    anna.use_device(heater.id, &Command::new("off"), false).await.unwrap();
    let off = when(&emil, "The heater going off", |device| device.is_on == Some(false)).await;
    assert_eq!(off.details.power, None, "what it doesn't say any more isn't known");
    let refused = anna.use_device(heater.id, &Command::new("on"), false).await.unwrap_err();
    assert_eq!(words(refused), "Heater: The device doesn't answer");

    // The smart home knows it by its new name as well, so that rules do.
    let change = ChangeDevice { name: Some("Bathroom".into()), ..ChangeDevice::default() };
    assert_eq!(anna.change_device(heater.id, &change).await.unwrap().name, "Bathroom");
    let renamed = Ask::Rename { row: format!("{device}/1"), name: "Bathroom".into() };
    assert!(asked.lock().contains(&renamed));

    // Whoever has looked at everything it says hears when that is different, and only once.
    let mut news = Box::pin(emil.changes());
    news.next().await;
    assert_eq!(emil.inside_device(heater.id).await.unwrap().contact.state, ContactState::Connected);
    say.send(News::Said { device }).unwrap();
    say.send(News::Said { device }).unwrap();
    assert!(hears(&mut news, &inside_topic(heater.id)).await);
    assert!(!hears(&mut news, &inside_topic(heater.id)).await);
    let to = Timestamp::now();
    let ask = AskGraph { key: "1/144/8".into(), from: to - SignedDuration::from_hours(1), to, columns: 60 };
    assert_eq!(emil.graph_device(heater.id, &ask).await.unwrap().columns.len(), 60);
    let gone = emil.inside_device(Uuid::now_v7()).await.unwrap_err();
    assert_eq!(refusal(gone), ProblemCode::NotFound);

    // Without the smart home, nothing works and nothing pretends to. When it's back, so are its devices.
    runs.abort();
    let _ = runs.await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let refused = anna.use_device(heater.id, &Command::new("off"), false).await.unwrap_err();
    assert_eq!(words(refused), "The smart home isn't running");
    when(&anna, "The heater being gone", |device| !device.reachable).await;
    let (_say, says) = mpsc::unbounded_channel();
    let _runs = tokio::spawn(smart_home(door().await, device, asked, says));
    let mut news = Box::pin(emil.changes());
    let back = when(&anna, "The heater being back", |device| device.reachable).await;
    assert_eq!((back.id, &*back.name), (heater.id, "Bathroom"));
    drop(hears(&mut news, HOUSE));
}

/// What measures the air of a bedroom.
fn sensor(device: Uuid) -> Row {
    Row {
        key: format!("{device}/2"),
        name: "Sensor".into(),
        kind: DeviceKind::Sensor,
        what: Some("temperature".into()),
        room: Some("Bedroom".into()),
        value: Some(19.),
        unit: Some("°C".into()),
        reachable: true,
        ..Row::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tv_in_the_network_is_added_and_used() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    when(&anna, "The smart home being there", |device| device.name == "Heater").await;

    let mut news = Box::pin(emil.changes());
    news.next().await;
    assert_eq!(anna.nearby(true).await.unwrap(), [nearby()]);
    assert!(asked.lock().contains(&Ask::Nearby { looks: true }));
    say.send(News::Nearby).unwrap();
    assert!(hears(&mut news, NEARBY).await);

    let change = ChangeNearby { id: nearby().id, dismissed: true };
    anna.change_nearby(&change).await.unwrap();
    assert!(asked.lock().contains(&Ask::DismissNearby { which: nearby().id, dismissed: true }));

    let added = anna.add_nearby(&AddNearby { id: nearby().id }).await.unwrap();
    let tv = when(&emil, "The TV being there", |one| one.details.inside == Some(added.inside)).await;
    assert!(tv.is_direct() && !tv.is_matter());
    emil.use_device(tv.id, &Command::to(PRESS, "Up"), false).await.unwrap();
    let pressed = Ask::Do { row: Guest::key(TV), command: Command::to(PRESS, "up") };
    assert!(asked.lock().contains(&pressed));
    let refused = emil.use_device(tv.id, &Command::to(PRESS, "jump"), false).await.unwrap_err();
    assert_eq!(words(refused), "Living room TV has up, ok, not “jump”");

    // Every app gets a small picture, and the hub gets it from the smart home once.
    let cover = Uuid::now_v7();
    let mut row = self::tv(TV);
    row.details.cover = Some(cover);
    say.send(News::Changed { rows: vec![row] }).unwrap();
    when(&emil, "A cover", |one| one.details.cover == Some(cover)).await;
    for session in [&emil, &anna] {
        let picture = image::load_from_memory(&session.device_cover(tv.id, cover).await.unwrap()).unwrap();
        assert_eq!((picture.width(), picture.height()), (560, 373));
    }
    assert_eq!(asked.lock().iter().filter(|ask| matches!(ask, Ask::Cover { .. })).count(), 1);
    assert!(emil.device_cover(tv.id, Uuid::now_v7()).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn other_apps_see_what_adults_choose() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (_say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    let heater = when(&anna, "The smart home being there", |device| device.name == "Heater").await.id;
    let told = || asked.lock().iter().rev().find_map(|ask| match ask {
        Ask::InOtherApps { rows } => Some(rows.clone()),
        _ => None,
    });
    let becomes = async |rows: Vec<InOtherApps>| {
        for _ in 0..200 {
            if told().as_ref() == Some(&rows) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("The smart home knows {:?} instead of {rows:?}", told());
    };
    let shown = InOtherApps { row: format!("{device}/1"), name: "Heater".into() };
    becomes(vec![shown.clone()]).await;

    let now = anna.other_apps().await.unwrap();
    assert_eq!((now.devices, now.apps[0].name()), (vec![heater], Some("Apple Home")));
    assert_eq!(now.invitation, None, "only whoever asks for the code gets it");
    let mut news = Box::pin(emil.changes());
    news.next().await;
    let hide = ChangeOtherApps { hide: vec![heater], ..ChangeOtherApps::default() };
    assert!(anna.change_other_apps(&hide).await.unwrap().devices.is_empty());
    assert!(hears(&mut news, OTHER_APPS).await);
    becomes(vec![]).await;
    let show = ChangeOtherApps { show: vec![heater], ..ChangeOtherApps::default() };
    assert_eq!(emil.change_other_apps(&show).await.unwrap().devices, [heater]);
    becomes(vec![shown]).await;
    let invite = ChangeOtherApps { invite: Some(true), ..ChangeOtherApps::default() };
    assert!(emil.change_other_apps(&invite).await.unwrap().invitation.is_some());
    assert!(asked.lock().contains(&Ask::OtherApps { change: invite }));
}

/// A phone that has scanned the code, without the page.
struct Phone {
    socket: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    seal: Seal,
}

impl Phone {
    async fn with(way: &str, key: &[u8; 32]) -> Self {
        let (mut socket, _) = connect_async(way).await.unwrap();
        let hub = socket.next().await.unwrap().unwrap().into_data();
        let phone = hello();
        let mut seal = Seal::new(key, hub[..].try_into().unwrap(), &phone, Side::Phone);
        let first = [&phone[..], &seal.seal(b"{}")].concat();
        socket.send(Message::binary(first)).await.unwrap();
        Self { socket, seal }
    }

    async fn hears(&mut self) -> Result<Value, u16> {
        loop {
            let next = tokio::time::timeout(Duration::from_secs(10), self.socket.next()).await.expect("The hub is quiet");
            match next.unwrap().unwrap() {
                Message::Binary(sealed) => {
                    return Ok(serde_json::from_slice(&self.seal.open(&sealed).unwrap()).unwrap());
                }
                Message::Close(end) => return Err(end.unwrap().code.into()),
                _ => {}
            }
        }
    }

    /// What went wrong, if something did.
    async fn asks(&mut self, number: u64, command: Value) -> Option<String> {
        let mut asked = command;
        asked["number"] = number.into();
        self.socket.send(Message::binary(self.seal.seal(asked.to_string().as_bytes()))).await.unwrap();
        loop {
            let said = self.hears().await.unwrap();
            if said["done"] == number {
                return said["problem"].as_str().map(Into::into);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_becomes_the_remote_control_of_a_tv() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    let heater = when(&anna, "The smart home being there", |device| device.name == "Heater").await.id;
    anna.add_nearby(&AddNearby { id: nearby().id }).await.unwrap();
    let tv_here = when(&emil, "The TV being there", |one| one.details.inside == Some(TV)).await.id;

    let refused = words(anna.turn_on_phone_remote(heater).await.unwrap_err());
    assert_eq!(refused, "Only a TV or a speaker has a remote control for phones");
    assert_eq!(anna.phone_remote(tv_here).await.unwrap(), None);
    let mut news = Box::pin(emil.changes());
    news.next().await;
    let code = anna.turn_on_phone_remote(tv_here).await.unwrap();
    assert!(hears(&mut news, PHONE_REMOTES).await);
    // Everybody has the same one.
    assert_eq!(emil.turn_on_phone_remote(tv_here).await.unwrap(), code);
    assert_eq!((emil.phone_remote(tv_here).await.unwrap(), code.used_at), (Some(code.clone()), None));

    let (page, secret) = code.address.split_once('#').unwrap();
    let secret = BASE64URL_NOPAD.decode(secret.as_bytes()).unwrap();
    let (version, key) = secret.split_first().unwrap();
    let key: [u8; 32] = key.try_into().unwrap();
    assert_eq!(*version, 1);
    let answer = reqwest::get(page).await.unwrap();
    assert!(answer.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
    assert!(answer.text().await.unwrap().contains("<title>Remote control</title>"));
    let (place, _) = page.rsplit_once('/').unwrap();
    for (file, is_there) in [("app.js", true), ("touch.png", true), ("seal.rs", false)] {
        assert_eq!(reqwest::get(format!("{place}/{file}")).await.unwrap().status().is_success(), is_there, "{file}");
    }

    let way = format!("{}/way", page.replace("http://", "ws://"));
    let unknown = way.replace(page.rsplit_once('/').unwrap().1, &Uuid::new_v4().simple().to_string());
    for (way, key) in [(&way, [7; 32]), (&unknown, key)] {
        assert_eq!(Phone::with(way, &key).await.hears().await, Err(4001));
    }
    assert_eq!(emil.phone_remote(tv_here).await.unwrap().unwrap().used_at, None);

    let mut phone = Phone::with(&way, &key).await;
    let now = phone.hears().await.unwrap()["now"].clone();
    assert_eq!((&now["name"], &now["is_on"], &now["apps"]), (&json!("Living room TV"), &json!(true), &json!(["Netflix"])));
    assert_eq!(now["buttons"][0], json!({ "name": "up", "label": "Up", "icon": "chevron-up", "held": "repeats" }));
    assert!(emil.phone_remote(tv_here).await.unwrap().unwrap().used_at.is_some());

    assert_eq!(phone.asks(0, json!({ "do": "press", "to": "up" })).await, None);
    let pressed = Ask::Do { row: Guest::key(TV), command: Command::to(PRESS, "up") };
    assert!(asked.lock().contains(&pressed));
    let refused = phone.asks(1, json!({ "do": "press", "to": "jump" })).await;
    assert_eq!(refused.as_deref(), Some("Living room TV has up, ok, not “jump”"));
    for command in ["pair", "automatic", "later"] {
        let refused = phone.asks(2, json!({ "do": command })).await;
        assert_eq!(refused.as_deref(), Some("This needs the app of your hub"), "{command}");
    }

    // The phone hears at once what changes, and sees what is playing.
    let cover = Uuid::now_v7();
    let mut row = self::tv(TV);
    (row.details.cover, row.details.title) = (Some(cover), Some("Aurora".into()));
    say.send(News::Changed { rows: vec![row] }).unwrap();
    let now = phone.hears().await.unwrap()["now"].clone();
    assert_eq!((&now["title"], &now["cover"]), (&json!("Aurora"), &json!(cover)));
    let picture = phone.hears().await.unwrap()["now"].clone();
    assert!(picture["of"] == json!(cover) && picture["picture"].as_str().unwrap().starts_with("/9j/"));

    // Nobody can use it any more once it's off, and then nothing listens there. The next code is another one.
    anna.turn_off_phone_remote(tv_here).await.unwrap();
    assert_eq!(phone.hears().await, Err(4001));
    assert_eq!(emil.phone_remote(tv_here).await.unwrap(), None);
    let is_closed = async || reqwest::get(page).await.is_err();
    for _ in 0..100 {
        if is_closed().await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(is_closed().await);
    assert_ne!(anna.turn_on_phone_remote(tv_here).await.unwrap().address, code.address);
}

async fn photo(session: &Session, folder: &Path, seed: u8) -> Uuid {
    let picture = image::RgbImage::from_fn(160, 120, |x, y| image::Rgb([x as u8, y as u8, seed]));
    let path = folder.join(format!("{seed}.jpg"));
    picture.save(&path).unwrap();
    let file = session.upload(&path, Audience::Private, None, |_| ()).await.unwrap();
    for _ in 0..200 {
        if session.file(file.id).await.unwrap().has_preview {
            return file.id;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("There is no preview");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tv_shows_photos_of_the_hub() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    when(&anna, "The smart home being there", |device| device.name == "Heater").await;
    anna.add_nearby(&AddNearby { id: nearby().id }).await.unwrap();
    let tv_here = when(&emil, "The TV being there", |one| one.details.inside == Some(TV)).await.id;

    let mine = tempfile::tempdir().unwrap();
    let photos = [photo(&anna, mine.path(), 1).await, photo(&anna, mine.path(), 2).await];
    let notes = mine.path().join("notes.txt");
    std::fs::write(&notes, "Hello").unwrap();
    let notes = anna.upload(&notes, Audience::Private, None, |_| ()).await.unwrap().id;
    let play = |files: &[Uuid]| Play { files: files.to_vec(), seconds: Some(600), ..Play::default() };
    let refused = anna.play_on(tv_here, &play(&[photos[0], notes])).await.unwrap_err();
    assert_eq!(words(refused), "Living room TV can't play “notes.txt”");
    // The photos are Anna's alone.
    assert!(emil.play_on(tv_here, &play(&photos)).await.is_err());
    assert!(anna.play_on(device, &play(&photos)).await.is_err());

    let shown = || -> Vec<Option<Medium>> {
        let asked = asked.lock();
        asked.iter().filter_map(|ask| if let Ask::Play { medium, .. } = ask { Some(medium.clone()) } else { None }).collect()
    };
    let get = async |medium: &Medium, path: &str| reqwest::get(format!("http://127.0.0.1:{}{path}", medium.port)).await;
    assert!(shown().is_empty());
    let mut news = Box::pin(emil.changes());
    news.next().await;
    let playing = anna.play_on(tv_here, &play(&photos)).await.unwrap();
    assert_eq!((playing.at, playing.count, playing.seconds, playing.file), (0, 2, Some(600), Some(photos[0])));
    assert!(hears(&mut news, PLAYING).await);
    let first = shown()[0].clone().unwrap();
    let answer = get(&first, &first.path).await.unwrap();
    assert_eq!(answer.headers()["content-type"], "image/jpeg");
    let length = answer.content_length();
    let content = answer.bytes().await.unwrap();
    assert!(content.starts_with(&[0xff, 0xd8]) && length == Some(content.len() as u64));
    let guessed = format!("/{}/photo.jpg", Uuid::new_v4().simple());
    assert_eq!(get(&first, &guessed).await.unwrap().status(), StatusCode::NOT_FOUND);

    // Everybody at home sees it on the TV and can go on, but only Anna hears which one it is.
    let all = emil.playing().await.unwrap();
    assert_eq!((all[0].device, all[0].by, all[0].file), (tv_here, anna.me().await.unwrap().person.id, None));
    emil.change_playing(tv_here, ChangePlaying { at: Some(1), ..ChangePlaying::default() }).await.unwrap();
    when(&anna, "The next photo", |_| shown().len() == 2).await;
    assert_eq!(anna.playing().await.unwrap()[0].file, Some(photos[1]));
    let second = shown()[1].clone().unwrap();
    assert!(second.path != first.path && get(&second, &second.path).await.unwrap().status().is_success());

    emil.stop_playing(tv_here).await.unwrap();
    assert!(emil.playing().await.unwrap().is_empty() && shown()[2].is_none());
    when(&anna, "The door being closed", |_| std::net::TcpStream::connect(("127.0.0.1", first.port)).is_err()).await;
    assert_eq!(words(emil.stop_playing(tv_here).await.unwrap_err()), "Nothing from the hub is playing there");

    // It doesn't come back if somebody does something else with the TV.
    anna.play_on(tv_here, &play(&photos)).await.unwrap();
    when(&anna, "The TV playing it", |one| one.id == tv_here && one.state.as_deref() == Some("playing")).await;
    say.send(News::Changed { rows: vec![tv(TV)] }).unwrap();
    for _ in 0..100 {
        if emil.playing().await.unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("It still wants to go on");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lamp_is_shown_instead_of_its_plug() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (_say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    let plug = when(&anna, "The plug being there", |device| device.name == "Heater").await;

    // It is where its plug is, and is as the smart home says.
    let new = |name: &str, kind, parts: &[Uuid]| NewAppliance {
        name: name.into(),
        kind,
        what: Some("Christmas tree".into()),
        parts: parts.to_vec(),
        room: None,
    };
    let tree = anna.add_appliance(&new("Tree", DeviceKind::Light, &[plug.id])).await.unwrap();
    assert_eq!((&*tree.name, tree.what.as_deref(), tree.room_id), ("Tree", Some("christmas_tree"), plug.room_id));
    assert_eq!(tree.parts, Some(vec![plug.id]));
    let lit = when(&emil, "The tree being on", |one| one.id == tree.id && one.is_on == Some(true)).await;
    assert!(lit.reachable && lit.can("off") && !lit.is_direct());
    let told = |parts: Vec<String>| {
        let (id, name, kind, what) = (tree.id, "Tree".into(), DeviceKind::Light, Some("christmas_tree".into()));
        Ask::Appliances { appliances: vec![Appliance { id, name, kind, what, parts }] }
    };
    assert!(asked.lock().contains(&told(vec![format!("{device}/1")])));
    when(&emil, "The plug being a part", |one| one.id == plug.id && one.part_of == Some(tree.id)).await;
    emil.use_device(tree.id, &Command::new("off"), false).await.unwrap();
    assert!(asked.lock().contains(&Ask::Do { row: Appliance::key(tree.id), command: Command::new("off") }));

    // Only what can be turned on and off can control something, and a lamp is no door.
    let refused = anna.add_appliance(&new("Two trees", DeviceKind::Light, &[tree.id])).await.unwrap_err();
    assert_eq!(words(refused), "“Tree” can't control an appliance, because it is an appliance itself");
    assert!(anna.add_appliance(&new("Door", DeviceKind::Lock, &[])).await.is_err());
    assert!(anna.add_appliance(&new(" ", DeviceKind::Light, &[])).await.is_err());

    // Without a plug it stays as it is, for another one.
    let without = ChangeAppliance { parts: Some(vec![]), ..ChangeAppliance::default() };
    assert_eq!(anna.change_appliance(tree.id, &without).await.unwrap().parts, Some(vec![]));
    when(&anna, "The smart home knowing it", |_| asked.lock().contains(&told(vec![]))).await;
    when(&anna, "The plug being on its own", |one| one.id == plug.id && one.part_of.is_none()).await;
    let with = ChangeAppliance { parts: Some(vec![plug.id]), ..ChangeAppliance::default() };
    anna.change_appliance(tree.id, &with).await.unwrap();

    // Whoever removes it keeps the plug, and can bring all of it back.
    let removed = anna.remove_appliance(tree.id).await.unwrap();
    let left: Vec<_> = emil.house().await.unwrap().into_iter().map(|one| (one.id, one.part_of)).collect();
    assert_eq!(left, [(plug.id, None)]);
    anna.undo_change(removed.change).await.unwrap();
    let back = when(&anna, "The tree being back", |one| one.id == tree.id && one.reachable).await;
    assert_eq!((back.parts, back.room_id), (Some(vec![plug.id]), plug.room_id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_keeps_its_temperature() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    let heater = when(&emil, "The heater being there", |device| device.name == "Heater").await;
    say.send(News::Changed { rows: vec![sensor(device)] }).unwrap();
    let sensor = when(&emil, "The sensor being there", |device| device.name == "Sensor").await;
    let (hall, bedroom) = (heater.room_id.unwrap(), sensor.room_id.unwrap());

    // The automations know the rooms and what is in them.
    let is_said =
        |ask: &Ask| matches!(ask, Ask::Rooms { rooms } if rooms.places.get(&format!("{device}/2")) == Some(&bedroom));
    for _ in 0..100 {
        if asked.lock().iter().any(is_said) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(asked.lock().iter().any(is_said));

    assert!(emil.heating().await.unwrap().is_empty());
    let setup = SetRoomHeating {
        sensors: vec![sensor.id],
        heaters: vec![heater.id],
        target: Some(21.),
        ..SetRoomHeating::default()
    };
    let wrong = SetRoomHeating { sensors: vec![heater.id], ..setup.clone() };
    assert_eq!(words(emil.heat_room(bedroom, &wrong).await.unwrap_err()), "“Heater” doesn't measure the temperature");
    let made = emil.heat_room(bedroom, &setup).await.unwrap();
    assert_eq!((made.room, made.setup.as_ref()), (bedroom, Some(&setup)));
    let [file] = &runs(&asked)[..] else { panic!("one file runs: {:?}", runs(&asked)) };
    assert_eq!((&*file.name, &file.rooms[..]), ("temperature-in-bedroom", &["bedroom".to_owned()][..]));
    assert_eq!(anna.heating().await.unwrap(), [made.clone()]);
    let words_of = anna.heat_room(hall, &setup).await.unwrap_err();
    assert_eq!(words(words_of), "“Heater” is already used in “Bedroom”. Remove it there first");

    let wrong = SetRoomHeating { save_when_expensive: Some(4.), ..setup.clone() };
    let most = "Choose at most 3° for when electricity is expensive";
    assert_eq!(words(emil.heat_room(bedroom, &wrong).await.unwrap_err()), most);

    // A change is a new version of the same automation.
    let changed = SetRoomHeating { target: Some(20.), save_when_expensive: Some(1.), ..setup };
    assert_eq!(anna.heat_room(bedroom, &changed).await.unwrap().automation, made.automation);
    assert_eq!(emil.automation(made.automation).await.unwrap().versions.len(), 2);

    // What it makes is in that room, until somebody puts it into another one.
    let thermostat = || Row {
        key: "temperature-in-bedroom/roomTemperature".into(),
        name: "Bedroom".into(),
        kind: DeviceKind::Climate,
        room_id: Some(bedroom),
        target: Some(20.),
        can: vec!["target".into()],
        reachable: true,
        ..Row::default()
    };
    say.send(News::Changed { rows: vec![thermostat()] }).unwrap();
    let is_one = |device: &Device| device.kind == DeviceKind::Climate;
    let here = when(&anna, "The thermostat being there", is_one).await;
    assert_eq!(here.room_id, Some(bedroom));
    let change = ChangeDevice { room_id: Some(hall), ..ChangeDevice::default() };
    assert_eq!(anna.change_device(here.id, &change).await.unwrap().room_id, Some(hall));
    say.send(News::Changed { rows: vec![Row { target: Some(22.), ..thermostat() }] }).unwrap();
    let here = when(&anna, "The thermostat changing", |device| device.target == Some(22.)).await;
    assert_eq!(here.room_id, Some(hall));

    // A scene sets it together with the devices that really exist.
    let to = |device: &Device, command| InScene { device: device.id, to: vec![command] };
    let scene = SetScene {
        name: "Good night".into(),
        room: None,
        devices: vec![to(&heater, Command::new("off")), to(&here, Command::to("target", 18.))],
    };
    let night = emil.set_scene(None, &scene).await.unwrap();
    assert_eq!(night.setup.as_ref(), Some(&scene));
    let code = emil.automation(night.automation).await.unwrap().code;
    let does = "import { roomTemperature } from \"./temperature-in-bedroom\";\n\nexport const goodNight = new \
                VirtualScene(\"Good night\", () => {\n  heater.turnOff();\n  \
                roomTemperature.targetTemperature.set(celsius(18));\n});\n";
    assert!(code.ends_with(does), "{code}");
    // With another name it's still the same one for whatever starts it.
    let scene = SetScene { name: "Sleep well".into(), room: Some(bedroom), ..scene };
    let changed = anna.set_scene(Some(night.automation), &scene).await.unwrap();
    assert_eq!((changed.automation, changed.setup.as_ref()), (night.automation, Some(&scene)));
    let inside = emil.automation(night.automation).await.unwrap();
    assert_eq!((&*inside.automation.name, inside.versions.len()), ("Sleep well", 2));
    assert!(inside.code.ends_with("}, bedroom);\n") && inside.code.contains("const goodNight ="), "{}", inside.code);
    assert_eq!(anna.scenes().await.unwrap(), [changed]);
    let nothing = SetScene { devices: vec![], ..scene.clone() };
    assert_eq!(words(emil.set_scene(None, &nothing).await.unwrap_err()), "Select the devices that the scene sets");
    let wrong = SetScene { devices: vec![to(&heater, Command::to("level", 20.))], ..scene };
    assert!(words(emil.set_scene(None, &wrong).await.unwrap_err()).contains("cannot do “level”"));

    // So does a weekly schedule, and it's gone when nothing is left in it.
    let change = |at: &str, days: &[Day], command| WeeklyChange {
        at: at.parse().unwrap(),
        days: days.to_vec(),
        to: vec![to(&heater, command)],
    };
    let (evening, morning) =
        (change("22:00", &[], Command::new("off")), change("06:30", &[Day::Monday, Day::Friday], Command::new("on")));
    let week = SetSchedule { device: heater.id, changes: vec![evening.clone(), morning.clone()] };
    let made_week = emil.set_schedule(None, &week).await.unwrap().unwrap();
    let in_order = SetSchedule { changes: vec![morning, evening.clone()], ..week };
    assert_eq!(made_week.setup.as_ref(), Some(&in_order));
    let inside = anna.automation(made_week.automation).await.unwrap();
    assert!(inside.code.contains("at(\"06:30\", { on: [\"Monday\", \"Friday\"] })"), "{}", inside.code);
    assert_eq!(anna.schedules().await.unwrap(), [made_week.clone()]);
    let less = SetSchedule { changes: vec![evening], ..in_order };
    let changed = anna.set_schedule(Some(made_week.automation), &less).await.unwrap();
    assert_eq!(changed.unwrap().setup, Some(less.clone()));
    let nothing = SetSchedule { changes: vec![], ..less };
    assert_eq!(words(emil.set_schedule(None, &nothing).await.unwrap_err()), "Add a change to the schedule");
    assert_eq!(emil.set_schedule(Some(made_week.automation), &nothing).await.unwrap(), None);
    assert_eq!(emil.schedules().await.unwrap(), []);

    emil.delete_automation(made.automation).await.unwrap();
    assert!(emil.heating().await.unwrap().is_empty());
}

const PRETEND: &str = r#"
const plugin = { name: 'Pretend', icon: 'plug', about: 'A lamp and a gate.' };
function keep_up() {
    if (!rows('devices').length) save('devices', [
        { key: 'lamp', name: 'Porch lamp', kind: 'light', state: 'off', is_on: false, can: ['on', 'off'] },
        { key: 'gate', name: 'Gate', kind: 'cover', state: 'closed', is_on: false, can: ['open'], careful: ['open'] },
    ]);
    return 600;
}
function control({ key }, command) {
    if (key === 'gate') throw new Error('Nobody may open this');
    save('devices', { key, is_on: command === 'on', state: command });
}
"#;

#[tokio::test(flavor = "multi_thread")]
async fn automations_get_the_devices_of_plugins() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let _runs = tokio::spawn(smart_home(Door::open(&folder).await.unwrap().unwrap(), device, asked.clone(), says));
    let until_asked = async |what: &str, is_it: &dyn Fn(&Ask) -> bool| {
        for _ in 0..200 {
            if asked.lock().iter().any(is_it) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("Nobody asked for {what}: {:?}", asked.lock());
    };
    when(&anna, "The heater being there", |device| device.name == "Heater").await;
    let build = BuildPlugin { id: None, code: PRETEND.into(), why: "For a test".into() };
    let Step::Done { plugin } = emil.build_plugin(&build).await.unwrap() else { panic!("not built") };

    // The smart home knows them as well, and says what their graph shows.
    let lamp = when(&anna, "The lamp being known", |one| one.name == "Porch lamp" && one.details.graph.is_some()).await;
    assert_eq!((lamp.details.inside, lamp.details.graph.as_deref()), (Some(lamp.id), Some("is_on")));
    let is_it = |ask: &Ask| {
        matches!(ask, Ask::Guests { guests, .. } if guests.iter().any(|guest| {
            guest.id == lamp.id && guest.through == "Pretend" && guest.row.is_on == Some(false) && guest.row.reachable
                && guest.row.key == Guest::key(lamp.id) && guest.row.details.inside.is_none()
        }))
    };
    until_asked("the lamp", &is_it).await;
    assert_eq!(anna.inside_device(lamp.id).await.unwrap().contact.state, ContactState::Connected);
    // It isn't one that the hub talks with itself.
    assert_eq!(refusal(emil.remove_device(lamp.id).await.unwrap_err()), ProblemCode::NotFound);

    // An automation wants something. What needs care is left to people.
    let gate = when(&anna, "The gate being there", |one| one.name == "Gate").await;
    say.send(News::Wish { wish: 1, device: lamp.id, command: Command::new("on") }).unwrap();
    say.send(News::Wish { wish: 2, device: gate.id, command: Command::new("open") }).unwrap();
    until_asked("the lamp being on", &|ask| *ask == Ask::Did { wish: 1, problem: None }).await;
    let refused = |ask: &Ask| matches!(ask, Ask::Did { wish: 2, problem: Some(why) } if why.contains("has to confirm"));
    until_asked("the gate staying closed", &refused).await;
    when(&anna, "The lamp going on", |one| one.id == lamp.id && one.is_on == Some(true)).await;
    let is_on = |guest: &Guest| guest.id == lamp.id && guest.row.is_on == Some(true);
    let is_it = |ask: &Ask| matches!(ask, Ask::Guests { guests, all: false } if guests.iter().any(is_on));
    until_asked("the lamp that is on", &is_it).await;
    assert!(!asked.lock().iter().any(|ask| matches!(ask, Ask::ByHand { .. })), "nobody did it by hand");

    // Somebody sets it by hand, and changes their mind.
    asked.lock().retain(|ask| !matches!(ask, Ask::Guests { .. }));
    anna.use_device(lamp.id, &Command::new("off"), false).await.unwrap();
    let is_off = |guest: &Guest| guest.id == lamp.id && guest.row.is_on == Some(false);
    let is_it = |ask: &Ask| matches!(ask, Ask::Guests { guests, all: false } if guests.iter().any(is_off));
    until_asked("the lamp that is off", &is_it).await;
    assert!(asked.lock().contains(&Ask::ByHand { device: lamp.id, command: Command::new("off") }));
    let is_so = |one: &Device| one.details.by_hand == Some(set_by_hand()) && one.is_on == Some(false);
    let by = when(&anna, "The lamp being set by hand", is_so).await;
    assert!(by.can(AUTOMATIC));
    anna.use_device(lamp.id, &Command::new(AUTOMATIC), false).await.unwrap();
    assert!(asked.lock().contains(&Ask::Do { row: Guest::key(lamp.id), command: Command::new(AUTOMATIC) }));

    // Somebody plans something. Nobody gets around a confirmation that way.
    let tomorrow = Timestamp::now() + SignedDuration::from_hours(24);
    let plans = |one: &Device| one.details.later.iter().map(|plan| plan.command.name.clone()).collect::<Vec<_>>();
    anna.use_device(lamp.id, &Command::new("on").later(tomorrow), false).await.unwrap();
    let planned = when(&anna, "The plan", |one| one.id == lamp.id && plans(one) == ["on"]).await;
    assert!(planned.details.later[0].is_planned);
    let cancels = planned.details.later[0].cancels();
    anna.use_device(lamp.id, &cancels, false).await.unwrap();
    when(&anna, "No plan", |one| one.id == lamp.id && one.can(LATER) && plans(one).is_empty()).await;
    let opens = Command::new("open").later(tomorrow);
    assert!(anna.use_device(gate.id, &opens, false).await.is_err());
    anna.use_device(gate.id, &opens, true).await.unwrap();
    when(&anna, "The gate opening tomorrow", |one| one.id == gate.id && plans(one) == ["open"]).await;

    // They are gone together with their plugin.
    emil.remove_plugin(plugin.id).await.unwrap();
    until_asked("nothing", &|ask| *ask == Ask::Guests { guests: vec![], all: true }).await;
}

/// What the smart home runs now.
fn runs(asked: &Mutex<Vec<Ask>>) -> Vec<RuleFile> {
    let asked = asked.lock();
    asked.iter().rev().find_map(|ask| if let Ask::Rules { files } = ask { Some(files.clone()) } else { None }).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_moves_here_from_home_assistant() {
    let keys = Arc::new(Mutex::new(vec![KEY]));
    let service = melcloud(keys.clone()).await;
    let hub = TestHub::start_with(|config| config.plugin_services = vec![service]).await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    let heater = when(&emil, "The heater being there", |device| device.name == "Heater").await;

    let nothing_else = FinishImport { appliances: Some(vec![]) };
    let (elsewhere, uploads) = (tempfile::tempdir().unwrap(), folder.join("import"));
    let file = elsewhere.path().join("backup.tar");
    std::fs::write(&file, backup()).unwrap();
    let refused = anna.upload_backup(&file, |_, _| {}).await.unwrap_err();
    assert!(matches!(refusal(refused), ProblemCode::NotAllowed), "it has every password of the home in it");

    // Whoever changes their mind leaves nothing behind.
    let first = emil.upload_backup(&file, |_, _| {}).await.unwrap();
    assert_eq!(std::fs::read_dir(&uploads).unwrap().count(), 1);
    emil.cancel_import(first).await.unwrap();
    assert!(!uploads.exists());
    assert!(matches!(refusal(emil.finish_import(first, &nothing_else).await.unwrap_err()), ProblemCode::NotFound));

    let mut steps = Vec::new();
    let id = emil.upload_backup(&file, |id, now| steps.push((id, now.sent))).await.unwrap();
    assert!(steps.len() > 2 && steps.iter().all(|(of, _)| *of == id), "{steps:?}");
    assert!(matches!(refusal(anna.look_into_backup(id).await.unwrap_err()), ProblemCode::NotAllowed));
    let found = emil.look_into_backup(id).await.unwrap();
    let links = |found: InBackup| found.others.into_iter().map(|other| other.link).collect::<Vec<_>>();
    assert_eq!((found.devices.len(), links(found)), (1, vec![Link::SignIn, Link::Unknown]));
    assert!(!asked.lock().iter().any(|ask| matches!(ask, Ask::Import { .. })), "nobody has said yes yet");
    assert!(emil.waiting_automations().await.unwrap().is_empty());
    assert!(emil.plugins().await.unwrap().added.is_empty());
    let now = emil.finish_import(id, &nothing_else).await.unwrap();
    assert!(asked.lock().iter().any(|ask| matches!(ask, Ask::Import { .. })));
    assert!(!uploads.exists(), "the passwords in it don't stay");

    // The heat pump came along, and nobody had to sign in.
    assert_eq!(links(now), [Link::Connected, Link::Unknown]);
    let added = emil.plugins().await.unwrap().added.remove(0);
    assert_eq!((added.account.as_deref(), &*added.secrets), (Some("bob@example.com"), &["token".to_owned()][..]));
    let is_it = |device: &Device| device.name == "Attic pump" && device.room.as_deref() == Some("Attic");
    when(&anna, "The heat pump", |device| is_it(device) && device.value == Some(20.)).await;

    // What it did there waits for somebody to set it up, and what nobody wants doesn't come back.
    let waiting = anna.waiting_automations().await.unwrap();
    let names: Vec<&str> = waiting.iter().map(|one| &*one.name).collect();
    assert_eq!(names, ["Hall light", "Night", "Bedroom", "Movie"]);
    anna.dismiss_waiting_automation(waiting[0].id).await.unwrap();
    let again = emil.upload_backup(&file, |_, _| {}).await.unwrap();
    assert_eq!(links(emil.look_into_backup(again).await.unwrap())[0], Link::Connected);
    emil.finish_import(again, &nothing_else).await.unwrap();
    let waiting = emil.waiting_automations().await.unwrap();
    assert_eq!(waiting.iter().map(|one| &*one.name).collect::<Vec<_>>(), ["Night", "Bedroom", "Movie"]);
    assert_eq!(emil.plugins().await.unwrap().added.len(), 1);

    // Its thermostat is set up like there, once what it measured with is here too.
    assert_eq!(waiting[1].heating, None);
    say.send(News::Changed { rows: vec![sensor(device)] }).unwrap();
    let sensor = when(&emil, "The sensor being there", |device| device.name == "Sensor").await;
    let waiting = emil.waiting_automations().await.unwrap();
    let setup = SetRoomHeating {
        sensors: vec![sensor.id],
        heaters: vec![heater.id],
        target: Some(18.),
        ..SetRoomHeating::default()
    };
    assert_eq!(waiting[1].heating.as_ref(), Some(&setup));
    emil.heat_room(sensor.room_id.unwrap(), &setup).await.unwrap();

    // What is simple, the hub writes anew itself. It waits again when somebody deletes that.
    let does = "Turns off “Heater” at 22:00.";
    assert_eq!(waiting[0].does.as_deref(), Some(does));
    let set_up = emil.set_up_waiting_automation(waiting[0].id).await.unwrap();
    assert_eq!((&*set_up.name, &*set_up.about, set_up.audience), ("Night", does, Audience::Home));
    let inside = emil.automation(set_up.id).await.unwrap();
    assert!(inside.code.ends_with("whenever(at(\"22:00\"), () => heater.turnOff());\n"), "{}", inside.code);
    // A scene becomes one that people can change in the app.
    let [movie] = &emil.waiting_automations().await.unwrap()[..] else { panic!("only the scene waits") };
    assert_eq!(movie.does.as_deref(), Some("Sets “Heater” when you start it."));
    let made = emil.set_up_waiting_automation(movie.id).await.unwrap();
    let [scene] = &anna.scenes().await.unwrap()[..] else { panic!("one scene") };
    let sets = vec![InScene { device: heater.id, to: vec![Command::new("off")] }];
    assert_eq!(scene.setup, Some(SetScene { name: "Movie".into(), room: None, devices: sets }));
    assert_eq!(scene.automation, made.id);
    assert!(emil.waiting_automations().await.unwrap().is_empty());
    emil.delete_automation(set_up.id).await.unwrap();
    assert_eq!(emil.waiting_automations().await.unwrap()[0].does.as_deref(), Some(does));
    emil.dismiss_waiting_automation(waiting[0].id).await.unwrap();
    let refused = emil.set_up_waiting_automation(waiting[0].id).await.unwrap_err();
    assert!(matches!(refusal(refused), ProblemCode::NotFound));

    // If the sign-in from there isn't accepted, the plugin stays, and a backup with one that is makes it work.
    let import = async || {
        let id = emil.upload_backup(&file, |_, _| {}).await.unwrap();
        emil.look_into_backup(id).await.unwrap();
        links(emil.finish_import(id, &nothing_else).await.unwrap()).remove(0)
    };
    emil.remove_plugin(added.id).await.unwrap();
    keys.lock().clear();
    let refused = Link::Failed { why: "Your MELCloud sign-in has expired. Sign in again".into() };
    assert_eq!(import().await, refused);
    assert_eq!(emil.plugins().await.unwrap().added.len(), 1);
    keys.lock().push(KEY);
    assert_eq!(import().await, Link::Connected);
    assert_eq!(emil.plugins().await.unwrap().added.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_automation_is_only_saved_if_its_tests_pass() {
    const NIGHT: &str = r#"import { computed, expect, test, time } from "home";

export const isNight: () => boolean = computed(() => time.isBetween("22:00", "06:00"));

test("It's night at 21:30", async (home) => {
  await home.waitUntilAsync("21:30");
  expect(isNight());
});
"#;
    const LAMP: &str = r#"import { expect, test } from "home";
import { isNight } from "./night";

test("The lamp is on at 21:45", async (home) => {
  await home.waitUntilAsync("21:45");
  expect(isNight());
});
"#;

    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (_say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    when(&emil, "The heater being there", |device| device.name == "Heater").await;
    let new = |name: &str, code: &str, audience: Audience| SaveAutomation {
        name: Some(name.into()),
        code: Some(code.into()),
        audience: Some(audience),
        ..SaveAutomation::default()
    };

    let wrong = emil.save_automation(&new("Night", NIGHT, Audience::Home)).await.unwrap();
    let [mistake] = &wrong.checked.mistakes[..] else { panic!("{:?}", wrong.checked) };
    assert_eq!((wrong.automation, mistake.line), (None, 7));
    assert!(mistake.words.starts_with("The test “It's night at 21:30” fails at 21:30: This isn't true"), "{mistake:?}");
    assert!(emil.automations().await.unwrap().is_empty() && runs(&asked).is_empty());

    let right = NIGHT.replace("22:00", "21:00");
    let saved = emil.save_automation(&new("Night", &right, Audience::Home)).await.unwrap();
    let [test] = &saved.checked.tests[..] else { panic!("{:?}", saved.checked) };
    assert_eq!((&*test.words, test.line, &test.problem), ("It's night at 21:30", Some(5), &None));
    let night = saved.automation.unwrap();
    assert_eq!(emil.automation_tests(night.id).await.unwrap(), saved.checked.tests);

    // What uses it goes on working, and nobody learns what somebody else has for themselves.
    let theirs = anna.save_automation(&new("Lamp", LAMP, Audience::Private)).await.unwrap().automation.unwrap();
    let change = |from: &str| SaveAutomation {
        id: Some(night.id),
        code: Some(right.replace("21:00", from)),
        ..SaveAutomation::default()
    };
    assert_eq!(refusal(emil.automation_tests(theirs.id).await.unwrap_err()), ProblemCode::NotFound);
    emil.save_automation(&new("Our lamp", LAMP, Audience::Home)).await.unwrap().automation.unwrap();
    let later = right.replace("21:00", "21:40").replace("21:30", "21:50");
    let code = SaveAutomation { code: Some(later.replace("21:40", "21:48")), ..change("21:00") };
    let breaks = emil.save_automation(&code).await.unwrap();
    let [mistake] = &breaks.checked.mistakes[..] else { panic!("{:?}", breaks.checked) };
    let words = "“our-lamp” uses this, and its test “The lamp is on at 21:45” would fail at 21:45";
    assert!(mistake.words.starts_with(words) && mistake.line == 0, "{mistake:?}");
    let code = SaveAutomation { code: Some(later), ..code };
    assert!(emil.save_automation(&code).await.unwrap().automation.is_some());

    // One that doesn't even start is found as well.
    let breaks = new("Broken", "const all: string[] = [];\nall[0].trim();\n", Audience::Home);
    let breaks = emil.save_automation(&breaks).await.unwrap().checked.mistakes;
    assert!(breaks[0].words.starts_with("It doesn't start: "), "{breaks:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn automations_are_kept_and_run() {
    const LIGHTS: &str = "import { time, whenever } from \"home\";\n\nwhenever(() => time.isBetween(\"22:00\", \"06:00\"), () => {}, { label: \"Night\" });\n";

    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    when(&emil, "The heater being there", |device| device.name == "Heater").await;

    // What can't run isn't saved, and its line says where to look.
    let lights = SaveAutomation {
        name: Some("Night lights".into()),
        code: Some("const lamp = ;\n".into()),
        why: "It's dark at night".into(),
        audience: Some(Audience::Home),
        ..SaveAutomation::default()
    };
    let saved = emil.save_automation(&lights).await.unwrap();
    assert_eq!((saved.automation, saved.checked.mistakes[0].line), (None, 1));
    assert!(emil.automations().await.unwrap().is_empty());

    let lights = SaveAutomation { code: Some(LIGHTS.into()), ..lights };
    let saved = emil.save_automation(&lights).await.unwrap();
    assert_eq!(saved.checked.unchecked.as_deref(), Some("No types here"), "somebody has to know what wasn't checked");
    let lights = saved.automation.unwrap();
    assert_eq!((lights.state, lights.audience), (AutomationState::On, Audience::Home));
    let [file] = &runs(&asked)[..] else { panic!("one file runs: {:?}", runs(&asked)) };
    assert_eq!((&*file.name, file.is_private), ("night-lights", false));

    // Everybody at home sees what it does and can pause it, and the version from before comes back. The times are those
    // at home, wherever the person is who looks.
    let tokyo = json!({ "address": "Tokyo", "latitude": 35.68, "longitude": 139.69, "country": "JP" });
    emil.set_location(&serde_json::from_value(tokyo).unwrap()).await.unwrap();
    let inside = anna.automation(lights.id).await.unwrap();
    assert_eq!((inside.rules[0].line, inside.did[0].line), (Some(3), Some(3)));
    assert_eq!((&*inside.code, &*inside.versions[0].why), (LIGHTS, "It's dark at night"));
    let pause = SaveAutomation { id: Some(lights.id), is_on: Some(false), ..SaveAutomation::default() };
    let paused = anna.save_automation(&pause).await.unwrap().automation.unwrap();
    assert_eq!((paused.state, &*paused.name), (AutomationState::Off, "Night lights"));
    assert_eq!(runs(&asked), []);
    let on = emil.restore_automation(inside.versions[0].id).await.unwrap();
    assert_eq!(on.state, AutomationState::On);
    assert_eq!(emil.automation(lights.id).await.unwrap().versions.len(), 3);

    // A change can be tried before it counts.
    let earlier =
        AskPreview { id: Some(lights.id), code: Some(LIGHTS.replace("22:00", "20:00")), ..AskPreview::default() };
    let preview = anna.preview_automation(&earlier).await.unwrap();
    let heater = when(&anna, "The heater", |device| device.name == "Heater").await;
    assert_eq!((preview.devices[0].id, preview.devices[0].is_different), (Some(heater.id), true));
    let tried = asked.lock().iter().rev().find(|ask| matches!(ask, Ask::Preview { .. })).cloned();
    let Some(Ask::Preview { files, about, .. }) = tried else { panic!("nothing was tried") };
    assert_eq!((files.len(), about), (1, vec!["night-lights".to_owned()]));
    assert_ne!(files[0].code, runs(&asked)[0].code);
    assert_eq!([preview.time_zone, inside.time_zone], [Some("Asia/Tokyo".into()), Some("Asia/Tokyo".into())]);
    let broken = AskPreview { code: Some("const lamp = ;".into()), ..earlier };
    assert!(anna.preview_automation(&broken).await.unwrap_err().to_string().contains("Line 1"));

    // Nobody else learns of a personal one, not even what it's called.
    let surprise = SaveAutomation {
        name: Some("Surprise".into()),
        code: Some(LIGHTS.into()),
        audience: Some(Audience::Private),
        ..SaveAutomation::default()
    };
    let surprise = anna.save_automation(&surprise).await.unwrap().automation.unwrap();
    assert_eq!(emil.automations().await.unwrap().len(), 1);
    assert_eq!(refusal(emil.automation(surprise.id).await.unwrap_err()), ProblemCode::NotFound);
    let theirs = AskPreview { id: Some(surprise.id), ..AskPreview::default() };
    assert_eq!(refusal(emil.preview_automation(&theirs).await.unwrap_err()), ProblemCode::NotFound);
    let personal = runs(&asked).into_iter().find(|file| file.is_private).unwrap();
    assert!(personal.name.starts_with("personal-"), "{}", personal.name);

    // What one says reaches whom it is for.
    let told = News::Message { file: personal.name, whom: "Emil".into(), words: "Look outside".into() };
    say.send(told).unwrap();
    let mut told = Vec::new();
    for _ in 0..100 {
        told = emil.ai().notifications().await.unwrap();
        if !told.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!((&*told[0].title, &*told[0].text), ("Someone's personal automation", "Look outside"));
    assert!(anna.ai().notifications().await.unwrap().is_empty());

    // A deleted one stops at once and can come back.
    emil.delete_automation(lights.id).await.unwrap();
    assert!(runs(&asked).iter().all(|file| file.is_private));
    emil.restore_automation(inside.versions[0].id).await.unwrap();
    assert_eq!(runs(&asked).len(), 2);

    // Whoever made one chooses who sees it, unless somebody needs it. It moves with all of its versions.
    let new = |name: &str, code: &str| SaveAutomation {
        name: Some(name.into()),
        code: Some(code.into()),
        audience: Some(Audience::Home),
        ..SaveAutomation::default()
    };
    let guests = "import { observable } from \"home\";\nexport const guests = observable(false);\n";
    let guests = emil.save_automation(&new("Guests", guests)).await.unwrap().automation.unwrap();
    let uses = "import { whenever } from \"home\";\nimport { guests } from \"./guests\";\nwhenever(guests, () => {}, { label: \"Guests\" });\n";
    let uses = anna.save_automation(&new("Coffee", uses)).await.unwrap().automation.unwrap();
    let hide = async |who: &Session, id: Uuid| who.show_to(AUTOMATIONS, &id.to_string(), Audience::Private).await;
    let why = hide(&emil, guests.id).await.unwrap_err().to_string();
    assert!(why.contains("“Coffee” uses it"), "{why}");
    assert!(hide(&emil, uses.id).await.is_err(), "it's Anna's");
    // Hers may use what everyone has.
    hide(&anna, uses.id).await.unwrap();
    assert_eq!(refusal(emil.automation(uses.id).await.unwrap_err()), ProblemCode::NotFound);
    let why = hide(&emil, guests.id).await.unwrap_err().to_string();
    assert!(why.contains("someone else") && !why.contains("Coffee"), "{why}");
    let now = runs(&asked);
    let file = |name: &str| now.iter().find(|file| file.name == name).unwrap();
    assert!(file("coffee").is_private && file("coffee").seen_by.is_some());
    assert_eq!((file("guests").audience(), &*file("guests").exports), (None, &["guests".to_owned()][..]));
    anna.delete_automation(uses.id).await.unwrap();
    hide(&emil, guests.id).await.unwrap();
    assert!(anna.automations().await.unwrap().iter().all(|one| one.id != guests.id));
    // Its settings are only there for whoever sees it.
    let inside = emil.automation(guests.id).await.unwrap();
    let [own] = &inside.own[..] else { panic!("{:?}", inside.own) };
    assert_eq!(inside.automation.makes, [own.id]);
    assert!(emil.house().await.unwrap().iter().all(|device| device.id != own.id));
    let on = |name: &str| UseDevice { command: Command::new(name), confirmed: false };
    assert_eq!(refusal(anna.use_own_device(guests.id, own.id, &on("on")).await.unwrap_err()), ProblemCode::NotFound);
    assert!(emil.use_own_device(guests.id, own.id, &on("unlock")).await.is_err());
    let answer = words(emil.use_own_device(guests.id, own.id, &on("on")).await.unwrap_err());
    assert!(answer.contains("The device doesn't answer"), "the smart home here always says so: {answer}");
    let last = asked.lock().iter().rev().find_map(|ask| match ask {
        Ask::Do { row, command } => Some((row.clone(), command.name.clone())),
        _ => None,
    });
    assert_eq!(last, Some(("guests/guests".into(), "on".into())));
    // Its name stays taken.
    let again = anna.save_automation(&new("Guests", LIGHTS)).await.unwrap().automation.unwrap();
    assert_eq!(again.file, "guests-2");
    let pause = SaveAutomation { id: Some(guests.id), is_on: Some(false), ..SaveAutomation::default() };
    emil.save_automation(&pause).await.unwrap();
    emil.show_to(AUTOMATIONS, &guests.id.to_string(), Audience::Home).await.unwrap();
    assert_eq!(anna.automation(guests.id).await.unwrap().versions.len(), 2);
}

/// One of the bulbs of a lamp, once it has connected.
fn bulb(device: Uuid, part: u16) -> Row {
    Row {
        key: format!("{device}/{part}"),
        name: format!("Bulb {part}"),
        kind: DeviceKind::Light,
        room: Some("Living room".into()),
        ..heater(device, true)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lamps_move_here_with_their_plugs_and_bulbs() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (device, asked) = (Uuid::now_v7(), Arc::new(Mutex::new(Vec::new())));
    let folder = hub.folder.path().join("smart-home");
    std::fs::create_dir_all(&folder).unwrap();
    let (say, says) = mpsc::unbounded_channel();
    let door = Door::open(&folder).await.unwrap().unwrap();
    let _runs = tokio::spawn(smart_home(door, device, asked.clone(), says));
    let plug = when(&emil, "The plug being there", |device| device.name == "Heater").await;
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("backup.tar");
    std::fs::write(&file, backup()).unwrap();
    // What there is to choose from, and what comes after that.
    let import = async |chosen: Option<&[&str]>| {
        let id = emil.upload_backup(&file, |_, _| {}).await.unwrap();
        let names = |found: InBackup| found.appliances.into_iter().map(|one| one.name).collect::<Vec<_>>();
        let found = names(emil.look_into_backup(id).await.unwrap());
        let chosen = chosen.map(|all| all.iter().map(|name| format!("group {name}")).collect());
        (found, names(emil.finish_import(id, &FinishImport { appliances: chosen }).await.unwrap()))
    };
    let appliances = async || {
        let all = anna.house().await.unwrap().into_iter().filter(Device::is_appliance);
        let mut names: Vec<_> = all.map(|one| (one.name, one.parts.unwrap().len())).collect();
        names.sort();
        names
    };

    // One is there at once, because its plug is, and the other one comes with its first bulb.
    let (found, imported) = import(Some(&["Floor lamp", "Ceiling lamp"])).await;
    assert_eq!(found, ["Floor lamp", "Ceiling lamp", "Everything"]);
    assert_eq!(imported, ["Floor lamp", "Ceiling lamp"]);
    let lamp = when(&anna, "The lamp being on", |one| one.name == "Floor lamp" && one.is_on == Some(true)).await;
    assert_eq!((lamp.kind, lamp.what.as_deref()), (DeviceKind::Light, Some("floor_lamp")));
    assert_eq!((&lamp.parts, lamp.room_id), (&Some(vec![plug.id]), plug.room_id));
    assert_eq!(appliances().await, [("Floor lamp".into(), 1)]);
    say.send(News::Changed { rows: vec![bulb(device, 4)] }).unwrap();
    let first = when(&anna, "The ceiling lamp being there", |one| one.name == "Ceiling lamp").await;
    assert_eq!((first.parts.map(|parts| parts.len()), first.room.as_deref()), (Some(1), Some("Living room")));

    // Meanwhile somebody calls it something else, and the second bulb joins it all the same.
    let change = ChangeDevice { name: Some("Chandelier".into()), ..ChangeDevice::default() };
    anna.change_device(first.id, &change).await.unwrap();
    say.send(News::Changed { rows: vec![bulb(device, 3)] }).unwrap();
    let both = |one: &Device| one.id == first.id && one.parts.as_ref().is_some_and(|parts| parts.len() == 2);
    assert_eq!(when(&anna, "Both bulbs being in it", both).await.name, "Chandelier");

    // What somebody has removed here doesn't come back, and nothing is there twice.
    anna.remove_appliance(lamp.id).await.unwrap();
    let (found, imported) = import(None).await;
    assert_eq!((found, imported), (vec!["Everything".into()], vec![]), "nobody knows whether that is a lamp");
    assert_eq!(appliances().await, [("Chandelier".into(), 2)]);
    // Its bulbs belong to something here that people have decided about.
    let (_, imported) = import(Some(&["Everything"])).await;
    assert_eq!(imported, ["Everything"]);
    assert!(import(None).await.0.is_empty());
    assert_eq!(appliances().await, [("Chandelier".into(), 2)]);
}
