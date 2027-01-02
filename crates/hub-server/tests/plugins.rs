//! Plugins, with a made-up service for lamps. And with a real Home Assistant, for whoever has one to try things with.

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};

use aws_lc_rs::digest::{SHA256, digest};
use axum::{
    Form, Json, Router,
    extract::{Path, Query, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use common::{TestHub, family, form, hears, refusal};
use futures::StreamExt;
use hub_client::{
    Error, Hub as FoundHub, Session,
    protocol::{
        HubLink, ProblemCode,
        house::{
            ChangeDevice, ChangeFloor, ChangeRoom, Command, Device, DeviceKind, HOUSE, Layout, NewFloor, NewRoom, ROOMS,
        },
        plugins::{BuildPlugin, ChangePlugin, Given, NewPlugin, Plugin, PluginState, Step},
    },
};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde_json::{Value, json};
use sqlx::Connection;
use uuid::Uuid;

const KEY: &str = "very secret key";

#[derive(Default)]
struct There {
    lamps: BTreeMap<String, (bool, f64)>,
    warmth: f64,
    is_away: bool,
}

type Shared = Arc<Mutex<There>>;

fn check(there: &Shared, headers: &HeaderMap) -> Result<(), StatusCode> {
    if there.lock().is_away {
        return Err(StatusCode::BAD_GATEWAY);
    }
    let is_right = headers.get("x-key").is_some_and(|key| key == KEY);
    if is_right { Ok(()) } else { Err(StatusCode::UNAUTHORIZED) }
}

async fn everything(State(there): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    check(&there, &headers)?;
    let there = there.lock();
    let lamps = there.lamps.iter();
    let lamps: Vec<_> = lamps.map(|(id, (on, level))| json!({ "id": id, "on": on, "level": level })).collect();
    Ok(Json(json!({ "owner": "Emil", "lamps": lamps, "warmth": there.warmth })))
}

async fn set(
    State(there): State<Shared>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(new): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    check(&there, &headers)?;
    let mut there = there.lock();
    let lamp = there.lamps.get_mut(&id).ok_or(StatusCode::NOT_FOUND)?;
    lamp.0 = new["on"].as_bool().unwrap_or(lamp.0);
    lamp.1 = new["level"].as_f64().unwrap_or(lamp.1);
    Ok(Json(json!({})))
}

async fn service() -> (Shared, SocketAddr) {
    let there = Shared::default();
    {
        let mut there = there.lock();
        there.lamps = [("kitchen", (true, 60.)), ("door", (false, 0.))].map(|(id, lamp)| (id.into(), lamp)).into();
        there.warmth = 20.;
    }
    let router = Router::new().route("/all", get(everything)).route("/lamps/{id}", post(set)).with_state(there.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (there, address)
}

const LAMPS: &str = r#"
const plugin = {
    name: 'Lamps', icon: 'idea', about: 'Lamps for tests.',
    settings: [field('address', 'Address', { kind: 'address' }), field('key', 'Key', { kind: 'secret' })],
    tables: { visits: { about: 'How often the hub looked.', columns: { times: 'integer', on_day: 'date' } } },
    actions: { count: { about: 'Counts the lamps.' }, leak: { about: 'Says too much.' } },
};
const headers = { 'x-key': settings.key };
function sign_in() { return get('/all', { headers }).owner; }
function keep_up() {
    const { lamps, warmth } = get('/all', { headers });
    replace('devices', [
        lamps.map(({ id, on, level }) => ({
            key: id, name: `Lamp ${id}`, kind: 'light', room: id === 'kitchen' ? 'Kitchen' : null, is_on: on, level,
            state: on ? 'on' : 'off', can: ['on', 'off', 'level'], careful: id === 'door' ? ['off'] : [],
        })),
        { key: 'warmth', name: 'Warmth', kind: 'sensor', what: 'temperature', value: warmth, unit: '°C' },
    ]);
    const [last] = rows('visits');
    save('visits', { key: 'all', times: (last?.times ?? 0) + 1, on_day: today() });
    return 1;
}
function control({ key }, command, to) {
    if (key === 'door' && command === 'on') throw new Error('The bulb is broken');
    post(`/lamps/${key}`, command === 'level' ? { level: to } : { on: command === 'on' }, { headers });
}
const actions = { count: () => rows('devices').length, leak() { throw new Error(`It is ${settings.key}`); } };
"#;

fn built(code: impl Into<String>) -> BuildPlugin {
    BuildPlugin { id: None, code: code.into(), why: "For a test".into() }
}

fn done(step: Step) -> Plugin {
    match step {
        Step::Done { plugin } => *plugin,
        other => panic!("{other:?}"),
    }
}

async fn eventually<T, F: Future<Output = Option<T>>>(what: &str, look: impl Fn() -> F) -> T {
    for _ in 0..150 {
        if let Some(found) = look().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} did not happen");
}

async fn named(session: &Session, name: &str) -> Option<Device> {
    session.house().await.unwrap().into_iter().find(|device| device.name == name)
}

async fn state(session: &Session) -> PluginState {
    session.plugins().await.unwrap().added.remove(0).state
}

fn words(error: Error) -> String {
    match error {
        Error::Refused(problem) => problem.title,
        other => panic!("expected words, got {other:?}"),
    }
}

#[tokio::test]
async fn a_plugin_brings_devices_that_everybody_can_use() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (there, address) = service().await;

    // Only administrators decide what the hub is connected with.
    assert_eq!(refusal(anna.build_plugin(&built(LAMPS)).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.plugins().await.unwrap_err()), ProblemCode::NotAllowed);

    let plugin = done(emil.build_plugin(&built(LAMPS)).await.unwrap());
    assert_eq!((plugin.state, plugin.made_here), (PluginState::Unfinished, true));
    let set = async |key: &str| {
        let given = Given::from([("address".into(), address.to_string()), ("key".into(), key.into())]);
        emil.change_plugin(plugin.id, &ChangePlugin { given: Some(given), paused: None }).await
    };
    assert_eq!(words(set("wrong").await.unwrap_err()), "The sign-in was rejected");
    let plugin = done(set(KEY).await.unwrap());
    assert_eq!((plugin.account.as_deref(), &*plugin.secrets), (Some("Emil"), &["key".to_owned()][..]));
    assert!(!json!(plugin).to_string().contains(KEY), "nobody sees the key again");

    let lamp = eventually("the lamp", || named(&anna, "Lamp kitchen")).await;
    assert_eq!((lamp.kind, lamp.is_on, lamp.level), (DeviceKind::Light, Some(true), Some(60.)));
    assert_eq!((lamp.room.as_deref(), lamp.reachable), (Some("Kitchen"), true));
    assert_eq!(state(&emil).await, PluginState::Working);

    // Anna switches it, and it is off there and here.
    let mut news = Box::pin(emil.changes());
    anna.use_device(lamp.id, &Command::new("off"), false).await.unwrap();
    assert!(!there.lock().lamps["kitchen"].0);
    assert!(hears(&mut news, HOUSE).await);
    let is_off = async || named(&emil, "Lamp kitchen").await.filter(|lamp| lamp.is_on == Some(false));
    eventually("the lamp going off", is_off).await;
    let too_much = anna.use_device(lamp.id, &Command::to("level", 130), false).await.unwrap_err();
    assert_eq!(words(too_much), "Lamp kitchen takes a level from 0 to 100");

    let door = named(&anna, "Lamp door").await.unwrap();
    assert_eq!(words(anna.use_device(door.id, &Command::new("on"), false).await.unwrap_err()), "The bulb is broken");
    let unsure = anna.use_device(door.id, &Command::new("off"), false).await.unwrap_err();
    assert!(words(unsure).contains("has to confirm"));
    anna.use_device(door.id, &Command::new("off"), true).await.unwrap();

    // What people decide stays when the service says something new.
    let change = ChangeDevice {
        name: Some("Ceiling".into()),
        room: Some("Hall".into()),
        hidden: Some(true),
        ..ChangeDevice::default()
    };
    anna.change_device(lamp.id, &change).await.unwrap();
    there.lock().lamps.get_mut("kitchen").unwrap().0 = true;
    let is_on = async || named(&emil, "Ceiling").await.filter(|lamp| lamp.is_on == Some(true));
    let lamp = eventually("the lamp going on", is_on).await;
    assert_eq!((lamp.room.as_deref(), lamp.hidden), (Some("Hall"), true));

    // Somebody who reads the house for long does not hold it up, and nobody has to look at anything else again.
    let mut reader = hub.home().await;
    let mut reading = reader.begin().await.unwrap();
    sqlx::query("select from house_devices").execute(&mut *reading).await.unwrap();
    // His own pages, lists and calendars are made when something needs them for the first time.
    emil.screens().await.unwrap();
    emil.calendars().await.unwrap();
    let mut news = Box::pin(emil.changes());
    // The first thing it says is that anything can be different.
    assert!(news.next().await.unwrap().topics.is_none());
    let visits = async || hub.finds::<i64>(None, "select times from visits").await;
    let before = visits().await;
    there.lock().lamps.get_mut("kitchen").unwrap().0 = false;
    let is_off = async || named(&emil, "Ceiling").await.filter(|lamp| lamp.is_on == Some(false));
    eventually("the lamp going off", is_off).await;
    eventually("two more visits", async || (visits().await > before + 2).then_some(())).await;
    reading.rollback().await.unwrap();
    let mut heard = BTreeSet::new();
    while let Ok(Some(changed)) = tokio::time::timeout(Duration::from_millis(300), news.next()).await {
        heard.extend(changed.topics.expect("nothing was missed"));
    }
    // Calendars look for photos some time after the hub has started, which has nothing to do with the house.
    heard.remove("calendars");
    assert_eq!(heard, BTreeSet::from([HOUSE.to_owned(), "visits".to_owned()]));

    // While the plugin rests, nobody knows how the lamps are.
    let rests = async |paused| {
        let change = ChangePlugin { given: None, paused: Some(paused) };
        done(emil.change_plugin(plugin.id, &change).await.unwrap()).paused
    };
    assert!(rests(true).await);
    let is_lost = async || named(&anna, "Ceiling").await.filter(|lamp| !lamp.reachable);
    eventually("losing touch", is_lost).await;
    assert!(!rests(false).await);
    let is_back = async || named(&anna, "Ceiling").await.filter(|lamp| lamp.reachable);
    eventually("the lamp coming back", is_back).await;

    // One that is gone there is gone here.
    there.lock().lamps.remove("door");
    eventually("the lamp going away", async || named(&emil, "Lamp door").await.is_none().then_some(())).await;

    // Its own table is one like any other.
    let times: i64 = hub.finds(None, "select times from visits").await;
    assert!(times > 1);

    // It goes on after the hub was started again, and nothing gets lost when the service is away.
    let hub = hub.restart().await;
    eventually("working again", async || (state(&emil).await == PluginState::Working).then_some(())).await;
    there.lock().is_away = true;
    let trouble = async || match state(&emil).await {
        PluginState::Trouble { why, broken } => Some((why, broken)),
        _ => None,
    };
    assert_eq!(eventually("trouble", trouble).await, ("The service returned an error (502)".into(), false));
    assert!(!named(&emil, "Ceiling").await.unwrap().reachable);
    there.lock().is_away = false;
    eventually("reaching it again", async || named(&emil, "Ceiling").await.filter(|lamp| lamp.reachable)).await;

    emil.remove_plugin(plugin.id).await.unwrap();
    assert!(emil.house().await.unwrap().is_empty() && emil.plugins().await.unwrap().added.is_empty());
    let left: i64 = sqlx::query_scalar("select count(*) from entities where kind = 'device'")
        .fetch_one(&mut hub.home().await)
        .await
        .unwrap();
    assert_eq!(left, 0);
    let safe = std::fs::read_dir(hub.folder.path().join("secrets")).unwrap();
    assert!(safe.count() > 0);
}

/// A plugin with whatever devices the test says.
async fn devices_of_a_test() -> (Arc<Mutex<Value>>, String) {
    let there = Arc::new(Mutex::new(json!([])));
    let all = there.clone();
    let router = Router::new().route("/", get(async move || Json(all.lock().clone())));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let code = format!(
        "const plugin = {{ name: 'Rooms', icon: 'idea', about: 'For a test.', reaches: ['{address}'] }};
         function keep_up() {{ replace('devices', get('http://{address}/')); return 1; }}"
    );
    (there, code)
}

/// Such as “Upstairs: Bedroom, Bathroom; Kitchen”, with the rooms that are on no floor at the end.
fn plan_of(layout: &Layout) -> String {
    let rooms = |floor| layout.on(floor).map(|room| room.name.as_str()).collect::<Vec<_>>().join(", ");
    let floors = layout.floors.iter().map(|floor| format!("{}: {}", floor.name, rooms(Some(floor.id))));
    floors.chain([rooms(None)]).collect::<Vec<_>>().join("; ")
}

#[tokio::test]
async fn devices_are_in_the_rooms_of_the_home() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    assert_eq!(emil.layout().await.unwrap(), Layout::default());

    // A system that knows rooms and floors brings them along.
    let (there, code) = devices_of_a_test().await;
    let switch = Uuid::now_v7();
    let device = |key: &str, room: Value, floor: Value| {
        let details = if key.starts_with("Button") { json!({ "inside": switch }) } else { json!({}) };
        json!({ "key": key, "name": key, "kind": "light", "can": ["on", "off"], "details": details, "room": room,
            "floor": floor })
    };
    let ground = json!({ "name": "Ground floor", "level": 0 });
    let all = |kitchen: &str, bedroom: &str| {
        json!([
            device("Bed", json!(bedroom), json!({ "name": "Upstairs", "level": 1 })),
            device("Oven", json!(kitchen), ground.clone()),
            device("Kettle", json!(kitchen), ground.clone()),
            device("Shelf", json!("Storage"), json!({ "name": "Basement", "level": -1 })),
            device("Button 1", Value::Null, Value::Null),
            device("Button 2", Value::Null, Value::Null),
        ])
    };
    *there.lock() = all("Kitchen", "Bedroom");
    done(emil.build_plugin(&built(code)).await.unwrap());
    eventually("the devices", || named(&anna, "Bed")).await;
    let plan = async || plan_of(&anna.layout().await.unwrap());
    assert_eq!(plan().await, "Basement: Storage; Ground floor: Kitchen; Upstairs: Bedroom; ");
    let room =
        async |name: &str| anna.layout().await.unwrap().rooms.into_iter().find(|room| room.name == name).unwrap();
    let device_named = async |name: &str| named(&anna, name).await.unwrap();
    let kitchen = room("Kitchen").await;
    assert_eq!(device_named("Oven").await.room_id, Some(kitchen.id));

    // Somebody calls a room something else, also for what comes into it later.
    let mut news = Box::pin(emil.changes());
    // The first thing that it says is that it is connected.
    news.next().await;
    let name = |name: &str| ChangeRoom { name: Some(name.into()), ..ChangeRoom::default() };
    anna.change_room(kitchen.id, &name(" Dining  kitchen ")).await.unwrap();
    assert!(hears(&mut news, HOUSE).await);
    assert_eq!(device_named("Oven").await.room.as_deref(), Some("Dining kitchen"));
    // And there, somebody calls the bedroom something else.
    let mut more = all("Kitchen", "Loft");
    more.as_array_mut().unwrap().push(device("Fridge", json!("kitchen"), ground.clone()));
    let bedroom = room("Bedroom").await;
    *there.lock() = more;
    let fridge = eventually("the fridge", || named(&anna, "Fridge")).await;
    assert_eq!((fridge.room.as_deref(), fridge.room_id), (Some("Dining kitchen"), Some(kitchen.id)));
    assert_eq!(room("Loft").await.id, bedroom.id);
    assert_eq!(plan().await, "Basement: Storage; Ground floor: Dining kitchen; Upstairs: Loft; ");
    let written: String =
        hub.finds(None, "select string_agg(distinct room, ', ' order by room) from house_devices").await;
    assert_eq!(written, "Dining kitchen, Loft, Storage", "whoever reads the table sees the same");

    // Two rooms can have the same name, but not on one floor.
    let floors = anna.layout().await.unwrap().floors;
    let new = |name: &str, floor: Option<Uuid>| NewRoom { name: name.into(), floor };
    let below = anna.add_room(&new("Bathroom", Some(floors[0].id))).await.unwrap();
    assert!(hears(&mut news, ROOMS).await);
    let again = anna.add_room(&new("bathroom", Some(floors[0].id))).await.unwrap_err();
    assert_eq!(words(again), "There is already a room called “bathroom” on “Basement”");
    let above = anna.add_room(&new("Bathroom", Some(floors[2].id))).await.unwrap();
    let layout = anna.layout().await.unwrap();
    assert_eq!(layout.full_name(&above), "Bathroom, Upstairs");
    assert_eq!(layout.full_name(layout.room(kitchen.id).unwrap()), "Dining kitchen");
    let to = |floor: usize, at: usize| ChangeRoom { floor: Some(Some(floors[floor].id)), at: Some(at), name: None };
    assert!(words(anna.change_room(above.id, &to(0, 0)).await.unwrap_err()).contains("already a room"));
    assert!(words(anna.add_room(&new(" ", None)).await.unwrap_err()).contains("Enter a name"));

    // Everything can be sorted.
    anna.change_room(above.id, &to(2, 0)).await.unwrap();
    anna.change_room(below.id, &to(1, 0)).await.unwrap();
    let attic = anna.add_floor(&NewFloor { name: "Attic".into(), at: None }).await.unwrap();
    assert!(anna.add_floor(&NewFloor { name: "ATTIC".into(), at: None }).await.is_err());
    let cellar = ChangeFloor { name: Some("Cellar".into()), at: None };
    anna.change_floor(floors[0].id, &cellar).await.unwrap();
    assert_eq!(
        plan().await,
        "Cellar: Storage; Ground floor: Bathroom, Dining kitchen; Upstairs: Bathroom, Loft; Attic: ; "
    );
    anna.change_floor(attic.id, &ChangeFloor { name: None, at: Some(1) }).await.unwrap();
    anna.change_room(below.id, &to(1, 1)).await.unwrap();
    assert_eq!(
        plan().await,
        "Cellar: Storage; Attic: ; Ground floor: Dining kitchen, Bathroom; Upstairs: Bathroom, Loft; "
    );
    anna.remove_floor(floors[1].id).await.unwrap();
    assert_eq!(plan().await, "Cellar: Storage; Attic: ; Upstairs: Bathroom, Loft; Dining kitchen, Bathroom");

    // The whole switch goes into a room, and then a single button into another one.
    let put = |room: Uuid| ChangeDevice { room_id: Some(room), ..ChangeDevice::default() };
    let first = device_named("Button 1").await.id;
    assert_eq!(anna.change_device(first, &put(above.id)).await.unwrap().room.as_deref(), Some("Bathroom"));
    assert_eq!(device_named("Button 2").await.room_id, Some(above.id));
    let only = ChangeDevice { only_this_part: true, ..put(kitchen.id) };
    anna.change_device(first, &only).await.unwrap();
    assert_eq!(device_named("Button 2").await.room_id, Some(above.id));
    let refused = anna.change_device(first, &put(Uuid::now_v7())).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::NotFound);
    // An app that only knows names gets along, and a new name is a new room.
    let called = |room: &str| ChangeDevice { room: Some(room.into()), ..ChangeDevice::default() };
    assert_eq!(anna.change_device(first, &called("BATHROOM")).await.unwrap().room.as_deref(), Some("Bathroom"));
    assert_eq!(anna.change_device(first, &called("Garage")).await.unwrap().room.as_deref(), Some("Garage"));
    assert_eq!(anna.change_device(first, &called("")).await.unwrap().room, None);
    assert!(plan().await.ends_with("Bathroom, Garage"));

    // Without a room, its devices are in none, whatever the other system goes on saying.
    let before = emil.create_restore_point("Before").await.unwrap();
    anna.remove_room(kitchen.id).await.unwrap();
    assert_eq!(device_named("Oven").await.room_id, None);
    let mut other = all("Kitchen", "Loft");
    other[1]["is_on"] = json!(true);
    *there.lock() = other;
    let oven =
        eventually("the oven", async || named(&anna, "Oven").await.filter(|oven| oven.is_on == Some(true))).await;
    assert_eq!((oven.room, oven.room_id), (None, None));
    assert_eq!(refusal(anna.remove_room(kitchen.id).await.unwrap_err()), ProblemCode::NotFound);

    // It comes back with everything in it.
    emil.go_back_to(before.id).await.unwrap();
    assert_eq!(room("Dining kitchen").await.id, kitchen.id);
    assert_eq!(device_named("Oven").await.room_id, Some(kitchen.id));
    let is_written = async || {
        let count: i64 = hub.finds(None, "select count(*) from house_devices where room = 'Dining kitchen'").await;
        (count == 3).then_some(())
    };
    eventually("the names in the table", is_written).await;

    // Whoever removed it can bring it back right away, too, with everything in it.
    let removed = anna.remove_room(kitchen.id).await.unwrap();
    assert_eq!(device_named("Oven").await.room_id, None);
    anna.undo_change(removed.change).await.unwrap();
    eventually("the kitchen", async || device_named("Oven").await.room_id.filter(|room| *room == kitchen.id)).await;

    // Children see all of it, and don't change which rooms there are.
    let leo = emil.add_person("Leo").await.unwrap().id;
    let link: HubLink = emil.invite(leo, true).await.unwrap().link.parse().unwrap();
    let leo =
        FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "blue tractor!")).await.unwrap();
    assert_eq!(leo.layout().await.unwrap(), emil.layout().await.unwrap());
    assert_eq!(refusal(leo.add_room(&new("Fort", None)).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(leo.remove_room(kitchen.id).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(words(leo.change_device(first, &called("Fort")).await.unwrap_err()), "There is no room called “Fort”");
    leo.change_device(first, &put(kitchen.id)).await.unwrap();
}

#[tokio::test]
async fn a_program_with_mistakes_says_what_they_are() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let empty = emil.create_restore_point("Before the plugin").await.unwrap();
    let no = async |code: &str| words(emil.build_plugin(&built(code)).await.unwrap_err());
    assert!(no("const plugin = {").await.contains("plugin:1"));
    assert!(no("const plugin = { name: 'A', icon: 'plug', about: 'B' }").await.contains("does nothing"));

    let begins = "const plugin = { name: 'A', icon: 'plug', about: 'B' }; function keep_up()";
    let broken = done(emil.build_plugin(&built(format!("{begins} {{ nothing.at.all }}"))).await.unwrap());
    let is_broken = async || matches!(state(&emil).await, PluginState::Trouble { broken: true, .. }).then_some(());
    eventually("the mistake", is_broken).await;
    let program = emil.plugin_program(broken.id).await.unwrap();
    assert!(program.log[0].contains("nothing is not defined"), "{:?}", program.log);

    // A new version takes its place.
    let code = format!(
        "{begins} {{ save('devices', {{ key: 'a', name: 'Bell', kind: 'sensor', state: 'quiet' }}); wait(99) }}"
    );
    let mended = BuildPlugin { id: Some(broken.id), ..built(code) };
    done(emil.build_plugin(&mended).await.unwrap());
    let bell = eventually("the bell", || named(&emil, "Bell")).await;
    assert_eq!((bell.plugin, state(&emil).await), (broken.id, PluginState::Working));

    // Somebody goes back to a time before the bell was there. The bell still is.
    emil.go_back_to(empty.id).await.unwrap();
    eventually("the bell once more", || named(&emil, "Bell")).await;
}

/// The program of a plugin that comes with the hub, which talks to `address` instead of the services it was made for.
fn moved(code: &str, services: &[&str], address: SocketAddr) -> String {
    let code = services.iter().fold(code.to_owned(), |code, service| {
        code.replace(&format!("https://{service}"), &format!("http://{address}"))
            .replace(&format!("wss://{service}"), &format!("ws://{address}"))
    });
    let (before, rest) = code.split_once("reaches: [").unwrap();
    let (_, after) = rest.split_once(']').unwrap();
    format!("{before}reaches: ['{address}']{after}")
}

async fn serve(router: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address
}

/// One heat pump on the wall, the way MELCloud says it, and how often somebody asked.
struct OldMelcloud {
    unit: Value,
    asked: usize,
    is_locked: bool,
    /// What the hub has sent about them last.
    frost: Value,
    holiday: Value,
}

/// What the service has under another name in the list.
fn in_list(unit: &Value) -> Value {
    let mut unit = unit.clone();
    for (theirs, there) in [
        ("SetFanSpeed", "FanSpeed"),
        ("VaneVertical", "VaneVerticalDirection"),
        ("VaneHorizontal", "VaneHorizontalDirection"),
    ] {
        unit[there] = unit.as_object_mut().unwrap().remove(theirs).unwrap();
    }
    unit
}

async fn old_melcloud() -> (Arc<Mutex<OldMelcloud>>, SocketAddr) {
    type There = State<Arc<Mutex<OldMelcloud>>>;
    fn ask(there: &Mutex<OldMelcloud>, headers: &HeaderMap) -> Result<(), StatusCode> {
        let mut there = there.lock();
        there.asked += 1;
        if there.is_locked {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let is_right = headers.get("x-mitscontextkey").is_some_and(|key| key == KEY);
        if is_right { Ok(()) } else { Err(StatusCode::UNAUTHORIZED) }
    }
    let login = async |Json(given): Json<Value>| {
        let is_right = given["Email"] == "bob@example.com" && given["Password"] == "right" && given["Persist"] == true;
        let data = is_right.then(|| json!({ "ContextKey": KEY }));
        Json(json!({ "ErrorId": if is_right { Value::Null } else { 1.into() }, "LoginMinutes": 0, "LoginData": data }))
    };
    let list = async |State(there): There, headers: HeaderMap| {
        ask(&there, &headers)?;
        let device = json!({
            "DeviceID": 7, "BuildingID": 3, "DeviceName": "Living room", "Device": in_list(&there.lock().unit),
            "Presets": [{
                "ID": 5, "NumberDescription": "Evening", "Power": true, "OperationMode": 1, "SetTemperature": 23.0,
                "FanSpeed": 3, "VaneVerticalDirection": 4, "VaneHorizontalDirection": 0,
            }],
        });
        // It is in an area, and in the floor of that area as well.
        let floors = json!([{ "Devices": [device], "Areas": [{ "Devices": [device] }] }]);
        Ok::<_, StatusCode>(Json(json!([{ "Structure": { "Devices": [], "Areas": [], "Floors": floors } }])))
    };
    let frost = async |State(there): There, headers: HeaderMap, Query(query): Query<BTreeMap<String, String>>| {
        ask(&there, &headers)?;
        assert_eq!((&*query["id"], &*query["tableName"]), ("7", "DeviceLocation"));
        let now = json!({ "FPDefined": true, "FPEnabled": false, "FPMinTemperature": 5, "FPMaxTemperature": 8 });
        Ok::<_, StatusCode>(Json(now))
    };
    let set_frost = async |State(there): There, headers: HeaderMap, Json(new): Json<Value>| {
        ask(&there, &headers)?;
        there.lock().frost = new;
        Ok::<_, StatusCode>(Json(json!({ "Success": true })))
    };
    let holiday = async |State(there): There, headers: HeaderMap| {
        ask(&there, &headers)?;
        Ok::<_, StatusCode>(Json(json!({ "HMEnabled": false, "HMStartDate": null, "HMEndDate": null })))
    };
    let set_holiday = async |State(there): There, headers: HeaderMap, Json(new): Json<Value>| {
        ask(&there, &headers)?;
        there.lock().holiday = new;
        Ok::<_, StatusCode>(Json(json!({ "Success": true })))
    };
    let set = async |State(there): There, headers: HeaderMap, Json(new): Json<Value>| {
        ask(&there, &headers)?;
        assert_eq!((&new["HasPendingCommand"], &new["DeviceID"]), (&true.into(), &7.into()));
        let flags = new["EffectiveFlags"].as_u64().unwrap();
        let mut there = there.lock();
        for (flag, name) in [
            (1, "Power"),
            (2, "OperationMode"),
            (4, "SetTemperature"),
            (8, "SetFanSpeed"),
            (0x10, "VaneVertical"),
            (0x100, "VaneHorizontal"),
        ] {
            if flags & flag != 0 {
                there.unit[name] = new[name].clone();
            }
        }
        Ok::<_, StatusCode>(Json(there.unit.clone()))
    };
    let unit = json!({
        "DeviceID": 7, "DeviceType": 0, "Power": true, "OperationMode": 1, "SetTemperature": 21.0, "SetFanSpeed": 2,
        "NumberOfFanSpeeds": 5, "VaneVertical": 0, "VaneHorizontal": 0, "HasError": false, "Offline": true,
        "LastTimeStamp": Timestamp::now().strftime("%FT%T").to_string(), "RoomTemperature": 20.5, "HasOutdoorTemperature": true, "OutdoorTemperature": -7.0, "CanHeat": true,
        "CanCool": true, "CanDry": false, "ModelSupportsAuto": true, "HasAutomaticFanSpeed": true, "MinTempHeat": 10.0,
        "MaxTempHeat": 31.0, "MinTempCoolDry": 16.0, "MaxTempCoolDry": 31.0, "TemperatureIncrement": 0.5,
        "ModelSupportsVaneHorizontal": true, "ModelSupportsVaneVertical": false, "SwingFunction": true,
        "HasEnergyConsumedMeter": true, "CurrentEnergyConsumed": 1_234_500,
    });
    let there = Arc::new(Mutex::new(OldMelcloud {
        unit,
        asked: 0,
        is_locked: false,
        frost: Value::Null,
        holiday: Value::Null,
    }));
    let inside = Router::new()
        .route("/Login/ClientLogin", post(login))
        .route("/User/ListDevices", get(list))
        .route("/FrostProtection/GetSettings", get(frost))
        .route("/FrostProtection/Update", post(set_frost))
        .route("/HolidayMode/GetSettings", get(holiday))
        .route("/HolidayMode/Update", post(set_holiday))
        .route("/Device/SetAta", post(set))
        .with_state(there.clone());
    (there, serve(Router::new().nest("/Mitsubishi.Wifi.Client", inside)).await)
}

fn sign_in(password: &str) -> Given {
    [("email", "bob@example.com"), ("password", password)].map(|(name, value)| (name.into(), value.into())).into()
}

#[tokio::test]
async fn it_works_with_melcloud() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (there, address) = old_melcloud().await;
    let code = moved(include_str!("../../hub-plugins/src/melcloud.js"), &["app.melcloud.com"], address);
    let plugin = done(emil.build_plugin(&built(code)).await.unwrap());
    let give = async |password| {
        let change = ChangePlugin { given: Some(sign_in(password)), paused: None };
        emil.change_plugin(plugin.id, &change).await
    };
    assert_eq!(words(give("wrong").await.unwrap_err()), "Wrong email address or password");
    let plugin = done(give("right").await.unwrap());
    assert_eq!((plugin.account.as_deref(), &*plugin.secrets), (Some("bob@example.com"), &["token".to_owned()][..]));

    let pump = eventually("the heat pump", || named(&anna, "Living room")).await;
    assert_eq!(
        (pump.kind, pump.state.as_deref(), pump.mode.as_deref()),
        (DeviceKind::Climate, Some("heating"), Some("heat"))
    );
    assert_eq!((pump.value, pump.target, pump.details.least), (Some(20.5), Some(21.), Some(10.)));
    assert_eq!(pump.details.modes, ["off", "heat", "cool", "auto", "fan_only"]);
    // How it's protected comes a moment after the rest.
    eventually("the frost protection", || named(&anna, "Living room frost protection")).await;
    let devices = anna.house().await.unwrap();
    let names: BTreeSet<_> = devices.iter().map(|device| &*device.name).collect();
    let all = [
        "",
        " Evening",
        " energy use",
        " fan speed",
        " fault",
        " frost protection",
        " frost protection starts below",
        " frost protection stops at",
        " holiday mode",
        " outdoor temperature",
        " vertical airflow",
    ];
    assert_eq!(names, all.map(|more| format!("Living room{more}")).iter().map(|name| &**name).collect());
    assert!(devices.iter().all(|device| device.is_one_with(&pump)), "all of them are on its page");
    let find = |name: &str| devices.iter().find(|device| device.name.ends_with(name)).unwrap();
    assert_eq!((find("outdoor temperature").value, find("energy use").value), (Some(-7.), Some(1234.5)));
    assert!(!find("outdoor temperature").measures_warmth(), "it says nothing about a room");
    assert_eq!(there.lock().asked, 3);

    // Everybody sees at once what somebody has set, and only that changes there.
    anna.use_device(pump.id, &Command::to("mode", "cool"), false).await.unwrap();
    let cools = async || named(&emil, "Living room").await.filter(|it| it.state.as_deref() == Some("cooling"));
    eventually("cooling", cools).await;
    anna.use_device(find("fan speed").id, &Command::to("mode", "auto"), false).await.unwrap();
    anna.use_device(find("vertical airflow").id, &Command::to("mode", "swing"), false).await.unwrap();
    {
        let unit = &there.lock().unit;
        assert_eq!(
            (&unit["OperationMode"], &unit["SetFanSpeed"], &unit["VaneVertical"]),
            (&3.into(), &0.into(), &7.into())
        );
        assert_eq!(unit["SetTemperature"], 21.);
    }
    assert_eq!(there.lock().asked, 6, "one request for each command");

    // A preset sets everything at once.
    let evening = find("Evening");
    assert_eq!((evening.kind, evening.is_on), (DeviceKind::Scene, Some(false)));
    anna.use_device(evening.id, &Command::new("run"), false).await.unwrap();
    let is_evening = async || named(&emil, "Living room Evening").await.filter(|it| it.is_on == Some(true));
    eventually("the preset", is_evening).await;
    let pump = named(&emil, "Living room").await.unwrap();
    assert_eq!((pump.mode.as_deref(), pump.target), (Some("heat"), Some(23.)));
    assert_eq!(named(&emil, "Living room fan speed").await.unwrap().mode.as_deref(), Some("3"));

    // What the service does by itself: the warmer limit makes room for the colder one.
    let frost = find("frost protection").id;
    anna.use_device(find("starts below").id, &Command::to("target", 9), false).await.unwrap();
    anna.use_device(frost, &Command::new("on"), false).await.unwrap();
    let sent = json!({ "Enabled": true, "MinimumTemperature": 9, "MaximumTemperature": 11, "DeviceIds": [7] });
    assert_eq!(there.lock().frost, sent);
    let is_wider =
        async || named(&emil, "Living room frost protection stops at").await.filter(|it| it.target == Some(11.));
    eventually("the other limit", is_wider).await;
    let (from, until) = ("2098-07-01T10:00:00Z", "2098-07-15T18:30:00Z");
    let away = Command::to("period", json!({ "from": from, "until": until }));
    anna.use_device(find("holiday mode").id, &away, false).await.unwrap();
    {
        let sent = there.lock().holiday.clone();
        assert_eq!((&sent["Enabled"], &sent["HMTimeZones"]), (&true.into(), &json!([{ "Devices": [7] }])));
        assert_eq!((&sent["EndDate"]["Year"], &sent["EndDate"]["Minute"]), (&2098.into(), &30.into()));
    }
    let is_planned = async || named(&emil, "Living room holiday mode").await.filter(|it| it.details.period.is_some());
    let holiday = eventually("the holiday", is_planned).await;
    let period = holiday.details.period.unwrap();
    assert_eq!((period.from, period.until), (from.parse().ok(), until.parse().ok()), "by the clock at home and back");
    assert_eq!((holiday.is_on, holiday.details.thing.is_some()), (Some(false), true));
    anna.use_device(holiday.id, &Command::new("off"), false).await.unwrap();
    let is_over = async || named(&emil, "Living room holiday mode").await.filter(|it| it.details.period.is_none());
    eventually("the end of the holiday", is_over).await;

    // Whoever presses + ten times does not lock everybody out. How many of them are skipped depends on how fast they arrive.
    let before = there.lock().asked;
    let presses = (1..=10).map(|press| Command::to("target", 21. + f64::from(press) / 2.));
    let presses: Vec<_> = presses.collect();
    futures::future::join_all(presses.iter().map(|press| anna.use_device(pump.id, press, false))).await;
    assert!(there.lock().asked <= before + 10, "{} requests", there.lock().asked - before);
    anna.use_device(pump.id, &Command::to("target", 19), false).await.unwrap();
    assert_eq!(there.lock().unit["SetTemperature"], 19);
    anna.use_device(pump.id, &Command::new("off"), false).await.unwrap();
    let is_off = async || named(&emil, "Living room").await.filter(|it| it.mode.as_deref() == Some("off"));
    assert_eq!(eventually("off", is_off).await.is_on, Some(false));

    // The service calls some offline that do report. One that doesn't report can't be reached.
    assert!(pump.reachable);
    let again = async || {
        for paused in [true, false] {
            emil.change_plugin(plugin.id, &ChangePlugin { given: None, paused: Some(paused) }).await.unwrap();
        }
    };
    let yesterday = Timestamp::now() - SignedDuration::from_hours(24);
    there.lock().unit["LastTimeStamp"] = json!(yesterday.strftime("%FT%T").to_string());
    again().await;
    let is_gone = async || named(&anna, "Living room").await.filter(|it| !it.reachable && it.value.is_some());
    eventually("the heat pump being gone", is_gone).await;
    {
        let unit = &mut there.lock().unit;
        unit["Offline"] = json!(false);
        unit["HasError"] = json!(true);
        unit["ErrorCode"] = json!(6840);
        unit["ErrorMessages"] = json!("Communication error");
    }
    again().await;
    eventually("the heat pump being back", async || named(&anna, "Living room").await.filter(|it| it.reachable)).await;
    let fault = named(&anna, "Living room fault").await.unwrap();
    assert_eq!((fault.is_on, fault.details.says.as_deref()), (Some(true), Some("Communication error. Code 6840")));

    // It says why it doesn't work, and does not ask again soon.
    there.lock().is_locked = true;
    again().await;
    let trouble = async || match state(&emil).await {
        PluginState::Trouble { why, broken: false } => Some(why),
        _ => None,
    };
    assert!(eventually("trouble", trouble).await.contains("too many requests"));
    let asked = there.lock().asked;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(there.lock().asked, asked);
}

/// One heat pump in the newer service, and those who listen.
struct NewMelcloud {
    settings: BTreeMap<String, String>,
    news: tokio::sync::broadcast::Sender<String>,
    challenge: String,
    renewals: usize,
    /// What the hub has sent about each of them last.
    protections: BTreeMap<String, Value>,
}

async fn new_melcloud() -> (Arc<Mutex<NewMelcloud>>, SocketAddr) {
    type There = State<Arc<Mutex<NewMelcloud>>>;
    type Fields = BTreeMap<String, String>;
    let has_cookie = |headers: &HeaderMap, cookie: &str| {
        headers.get("cookie").is_some_and(|all| all.to_str().unwrap().split("; ").any(|one| one == cookie))
    };
    let may = |headers: &HeaderMap| {
        let is_right = headers.get("authorization").is_some_and(|key| key == &format!("Bearer {KEY}"));
        if is_right { Ok(()) } else { Err(StatusCode::UNAUTHORIZED) }
    };
    let begin = async |State(there): There, Form(form): Form<Fields>| {
        assert_eq!((&*form["client_id"], &*form["code_challenge_method"]), ("homemobile", "S256"));
        there.lock().challenge = form["code_challenge"].clone();
        (StatusCode::CREATED, Json(json!({ "request_uri": "urn:one", "expires_in": 600 })))
    };
    let authorize = async |Query(query): Query<Fields>| {
        assert_eq!(query["request_uri"], "urn:one");
        (StatusCode::FOUND, [("set-cookie", "one=1; Path=/; HttpOnly"), ("location", "/login?client_id=2")])
    };
    let page = async || {
        ([("set-cookie", "two=2; Path=/; Secure")], r#"<form><input type="hidden" name="_csrf" value="abc-1"/></form>"#)
    };
    let enter = async move |headers: HeaderMap, Query(query): Query<Fields>, Form(form): Form<Fields>| {
        assert!(has_cookie(&headers, "two=2") && query["client_id"] == "2" && form["_csrf"] == "abc-1");
        let to = if form["password"] == "right" { "/signin-oidc-meu?code=1" } else { "/login?client_id=2&error=1" };
        (StatusCode::FOUND, [("location", to)])
    };
    let callback = async || (StatusCode::FOUND, [("location", "/Redirect?RedirectUri=%2Fconnect%2Fcallback%3Fa%3D1")]);
    let forward = async move |headers: HeaderMap, Query(query): Query<Fields>| {
        assert!(has_cookie(&headers, "one=1") && query["a"] == "1");
        (StatusCode::FOUND, [("location", "melcloudhome://?code=four%2D2&state=1")])
    };
    let token = async |State(there): There, Form(form): Form<Fields>| {
        let mut there = there.lock();
        match &*form["grant_type"] {
            "authorization_code" => {
                assert_eq!(form["code"], "four-2");
                let proof =
                    data_encoding::BASE64URL_NOPAD.encode(digest(&SHA256, form["code_verifier"].as_bytes()).as_ref());
                assert_eq!(proof, there.challenge);
            }
            _ => {
                there.renewals += 1;
                assert_eq!(form["refresh_token"], "again and again");
            }
        }
        Json(json!({ "access_token": KEY, "refresh_token": "again and again", "expires_in": 3600 }))
    };
    let context = async move |State(there): There, headers: HeaderMap| {
        may(&headers)?;
        let settings: Vec<_> =
            there.lock().settings.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
        let unit = json!({
            "id": "a-b-c", "givenDisplayName": "Loft", "isConnected": true, "settings": settings, "capabilities": {
                "minTempHeat": 10, "maxTempHeat": 31, "minTempCoolDry": 16, "maxTempCoolDry": 31, "numberOfFanSpeeds": 5,
                "hasHalfDegreeIncrements": true, "hasDryOperationMode": false,
            },
        });
        Ok::<_, StatusCode>(Json(json!({ "buildings": [{ "airToAirUnits": [unit], "airToWaterUnits": [] }] })))
    };
    let ticket = async move |headers: HeaderMap| may(&headers).map(|()| Json(json!({ "hash": "a+b" })));
    let warmth = async move |headers: HeaderMap| {
        let line = json!({ "label": "REPORT.TREND_SUMMARY_REPORT.DATASET.LABELS.OUTDOOR_TEMPERATURE", "data": [
            { "x": "1", "y": -3 }, { "x": "2", "y": -4.5 },
        ] });
        may(&headers).map(|()| Json(json!([{ "datasets": [line] }])))
    };
    let news = async |State(there): There, Query(query): Query<Fields>, open: WebSocketUpgrade| {
        assert_eq!(query["hash"], "a+b");
        let mut news = there.lock().news.subscribe();
        open.on_upgrade(async move |mut line| {
            while let Ok(text) = news.recv().await {
                line.send(axum::extract::ws::Message::Text(text.into())).await.unwrap();
            }
        })
    };
    let set = async move |State(there): There, headers: HeaderMap, Json(new): Json<Value>| {
        may(&headers)?;
        let mut there = there.lock();
        let changes = new.as_object().unwrap().iter().filter(|(_, value)| !value.is_null());
        // It says codes there where it says names in the list.
        let said: Vec<_> = changes
            .map(|(name, value)| {
                let name = format!("{}{}", name[..1].to_uppercase(), &name[1..]);
                let value = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                there.settings.insert(name.clone(), value.clone());
                json!({ "name": name, "value": if value == "Cool" { json!(3) } else { json!(value) } })
            })
            .collect();
        let news = json!([{ "messageType": "unitStateChanged", "Data": { "id": "a-b-c", "settings": said } }]);
        let _ = there.news.send(news.to_string());
        Ok::<_, StatusCode>(StatusCode::OK)
    };
    let protect =
        async move |Path(what): Path<String>, State(there): There, headers: HeaderMap, Json(new): Json<Value>| {
            may(&headers)?;
            there.lock().protections.insert(what, new);
            Ok::<_, StatusCode>(StatusCode::OK)
        };
    let settings = [
        ("Power", "True"),
        ("OperationMode", "Heat"),
        ("SetTemperature", "21"),
        ("RoomTemperature", "19.5"),
        ("SetFanSpeed", "Auto"),
        ("IsInError", "False"),
    ];
    let there = Arc::new(Mutex::new(NewMelcloud {
        settings: settings.map(|(name, value)| (name.into(), value.into())).into(),
        news: tokio::sync::broadcast::channel(16).0,
        challenge: String::new(),
        renewals: 0,
        protections: BTreeMap::new(),
    }));
    let router = Router::new()
        .route("/connect/par", post(begin))
        .route("/connect/authorize", get(authorize))
        .route("/login", get(page).post(enter))
        .route("/signin-oidc-meu", get(callback))
        .route("/Redirect", get(async || "One moment"))
        .route("/connect/callback", get(forward))
        .route("/connect/token", post(token))
        .route("/context", get(context))
        .route("/report/v1/trendsummary", get(warmth))
        .route("/monitor/ataunit/a-b-c", put(set))
        .route("/monitor/{*what}", post(protect))
        .route("/ticket", get(ticket))
        .route("/", get(news))
        .with_state(there.clone());
    (there, serve(router).await)
}

#[tokio::test]
async fn it_works_with_melcloud_home() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (there, address) = new_melcloud().await;
    let code = include_str!("../../hub-plugins/src/melcloud_home.js");
    let tickets = "https://6x2dgdulg7omjsxalnhmo4ynba0dcgwk.lambda-url.eu-west-1.on.aws/'";
    let code = code.replace(tickets, &format!("http://{address}/ticket'"));
    let services = ["auth.melcloudhome.com", "mobile.bff.melcloudhome.com", "ws.melcloudhome.com"];
    let plugin = done(emil.build_plugin(&built(moved(&code, &services, address))).await.unwrap());
    let give = async |password| {
        let change = ChangePlugin { given: Some(sign_in(password)), paused: None };
        emil.change_plugin(plugin.id, &change).await
    };
    assert_eq!(words(give("wrong").await.unwrap_err()), "Wrong email address or password");
    assert_eq!(done(give("right").await.unwrap()).account.as_deref(), Some("bob@example.com"));

    let pump = eventually("the heat pump", || named(&anna, "Loft")).await;
    assert_eq!((pump.state.as_deref(), pump.mode.as_deref()), (Some("heating"), Some("heat")));
    assert_eq!((pump.value, pump.target, pump.details.step), (Some(19.5), Some(21.), Some(0.5)));
    assert_eq!(named(&anna, "Loft outdoor temperature").await.unwrap().value, Some(-4.5));
    assert_eq!(there.lock().renewals, 1);

    // The service says what has changed. Nobody has to look.
    eventually("listening", async || (there.lock().news.receiver_count() > 0).then_some(())).await;
    anna.use_device(pump.id, &Command::to("mode", "cool"), false).await.unwrap();
    let cools = async || named(&emil, "Loft").await.filter(|it| it.state.as_deref() == Some("cooling"));
    let pump = eventually("cooling", cools).await;
    assert_eq!((pump.target, pump.details.least), (Some(21.), Some(16.)));
    anna.use_device(pump.id, &Command::to("target", 22.5), false).await.unwrap();
    eventually("22.5°", async || named(&emil, "Loft").await.filter(|it| it.target == Some(22.5))).await;
    let speed = named(&anna, "Loft fan speed").await.unwrap();
    anna.use_device(speed.id, &Command::to("mode", "3"), false).await.unwrap();
    eventually("its speed", async || named(&emil, "Loft fan speed").await.filter(|it| it.mode.as_deref() == Some("3")))
        .await;
    assert_eq!(there.lock().settings["SetFanSpeed"], "Three");

    // What the service does by itself.
    let does = async |name: &str, command: Command| {
        let device = named(&anna, &format!("Loft {name}")).await.unwrap();
        anna.use_device(device.id, &command, false).await.unwrap();
    };
    does("frost protection", Command::new("on")).await;
    does("overheat protection starts above", Command::to("target", 34)).await;
    does("holiday mode", Command::to("period", json!({ "until": "2098-07-15T18:30:00Z" }))).await;
    let sent = there.lock().protections.clone();
    let units = json!({ "ATA": ["a-b-c"] });
    assert_eq!(sent["protection/frost"], json!({ "enabled": true, "min": 4, "max": 10, "units": units }));
    assert_eq!(sent["protection/overheat"], json!({ "enabled": false, "min": 31, "max": 34, "units": units }));
    assert!(sent["holidaymode"]["enabled"] == true && sent["holidaymode"]["units"] == units);
    let is_away = async || {
        let holiday = named(&emil, "Loft holiday mode").await.unwrap();
        (holiday.is_on, holiday.details.period.and_then(|period| period.until))
    };
    let away = (Some(true), "2098-07-15T18:30:00Z".parse().ok());
    assert_eq!(is_away().await, away);
    // News about something else leaves it as it is.
    anna.use_device(pump.id, &Command::to("target", 23), false).await.unwrap();
    eventually("23°", async || named(&emil, "Loft").await.filter(|it| it.target == Some(23.))).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(is_away().await, away);
    assert_eq!(named(&emil, "Loft frost protection").await.unwrap().is_on, Some(true));
}

/// Set `HUB_TEST_HOME_ASSISTANT` to the address of one that has the integration `demo`, and a user bob with the
/// password home-123.
#[tokio::test]
#[ignore = "needs a Home Assistant"]
async fn it_works_with_a_real_home_assistant() {
    let address = std::env::var("HUB_TEST_HOME_ASSISTANT").unwrap();
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let add = async |more: &[(&str, &str)]| {
        let given = more.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
        let given = given.chain([("address".to_owned(), address.clone())]).collect();
        emil.add_plugin(&NewPlugin { key: "home-assistant".into(), given }).await
    };
    assert!(matches!(add(&[]).await.unwrap(), Step::Asks { setting, .. } if setting == "username"));
    let wrong = add(&[("username", "bob"), ("password", "wrong")]).await.unwrap_err();
    assert_eq!(words(wrong), "Wrong username or password");
    let plugin = done(add(&[("username", "bob"), ("password", "home-123")]).await.unwrap());
    assert_eq!(plugin.secrets, ["token"], "the password is forgotten");
    println!("Signed in to {:?}", plugin.account);

    let lamp = eventually("the lamp", || named(&anna, "Bed Light")).await;
    let devices = anna.house().await.unwrap();
    for device in &devices {
        println!(
            "{:?} {} [{}] {:?} on {:?} level {:?} value {:?}{} target {:?} mode {:?} can {:?} careful {:?} minor {} {}",
            device.kind,
            device.name,
            device.room.as_deref().unwrap_or("-"),
            device.state,
            device.is_on,
            device.level,
            device.value,
            device.unit.as_deref().unwrap_or_default(),
            device.target,
            device.mode,
            device.can,
            device.careful,
            device.minor,
            json!(device.details),
        );
    }
    let turn = async |command: Command, until: &dyn Fn(&Device) -> bool| {
        anna.use_device(lamp.id, &command, false).await.unwrap();
        eventually(&command.name, async || named(&emil, "Bed Light").await.filter(|lamp| until(lamp))).await
    };
    turn(Command::new("on"), &|lamp| lamp.is_on == Some(true)).await;
    turn(Command::to("level", 40), &|lamp| lamp.level == Some(40.)).await;
    turn(Command::to("color", "#ff0000"), &|lamp| lamp.details.color.as_deref() == Some("#ff0000")).await;
    turn(Command::new("off"), &|lamp| lamp.is_on == Some(false)).await;

    let does = async |name: &str, command: Command, confirmed: bool, until: &dyn Fn(&Device) -> bool| {
        let device = devices.iter().find(|device| device.name == name).unwrap();
        anna.use_device(device.id, &command, confirmed).await.unwrap_or_else(|error| panic!("{name}: {error}"));
        eventually(name, async || named(&emil, name).await.filter(|device| until(device))).await;
    };
    does("HeatPump", Command::to("target", 23), false, &|it| it.target == Some(23.)).await;
    does("Front Door", Command::new("unlock"), true, &|it| it.is_on == Some(true)).await;
    does("Living Room Fan", Command::to("level", 66), false, &|it| it.level == Some(66.)).await;
    does("Speed", Command::to("mode", "light_speed"), false, &|it| it.mode.as_deref() == Some("light_speed")).await;
    assert_eq!(state(&emil).await, PluginState::Working);
    hub.running.stop().await.unwrap();
}
