//! Plugins, with a made-up service for lamps. And with a real Home Assistant, for whoever has one to try things with.

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use common::{TestHub, family, hears, refusal};
use futures::StreamExt;
use hub_client::{
    Error, Session,
    protocol::{
        ProblemCode,
        house::{ChangeDevice, Command, Device, DeviceKind, HOUSE},
        plugins::{BuildPlugin, ChangePlugin, Given, NewPlugin, Plugin, PluginState, Step},
    },
};
use serde_json::{Value, json};
use sqlx::Connection;

const KEY: &str = "very secret key";

#[derive(Default)]
struct There {
    lamps: BTreeMap<String, (bool, f64)>,
    warmth: f64,
    is_away: bool,
}

type Shared = Arc<Mutex<There>>;

fn check(there: &Shared, headers: &HeaderMap) -> Result<(), StatusCode> {
    if there.lock().unwrap().is_away {
        return Err(StatusCode::BAD_GATEWAY);
    }
    let is_right = headers.get("x-key").is_some_and(|key| key == KEY);
    if is_right { Ok(()) } else { Err(StatusCode::UNAUTHORIZED) }
}

async fn everything(State(there): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    check(&there, &headers)?;
    let there = there.lock().unwrap();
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
    let mut there = there.lock().unwrap();
    let lamp = there.lamps.get_mut(&id).ok_or(StatusCode::NOT_FOUND)?;
    lamp.0 = new["on"].as_bool().unwrap_or(lamp.0);
    lamp.1 = new["level"].as_f64().unwrap_or(lamp.1);
    Ok(Json(json!({})))
}

async fn service() -> (Shared, SocketAddr) {
    let there = Shared::default();
    {
        let mut there = there.lock().unwrap();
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

    // Only the owner decides what the hub is connected with.
    assert_eq!(refusal(anna.build_plugin(&built(LAMPS)).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.plugins().await.unwrap_err()), ProblemCode::NotAllowed);

    let plugin = done(emil.build_plugin(&built(LAMPS)).await.unwrap());
    assert_eq!((plugin.state, plugin.made_here), (PluginState::Unfinished, true));
    let set = async |key: &str| {
        let given = Given::from([("address".into(), address.to_string()), ("key".into(), key.into())]);
        emil.change_plugin(plugin.id, &ChangePlugin { given: Some(given), paused: None }).await
    };
    assert_eq!(words(set("wrong").await.unwrap_err()), "The sign-in is not accepted");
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
    assert!(!there.lock().unwrap().lamps["kitchen"].0);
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
    let change = ChangeDevice { name: Some("Ceiling".into()), room: Some("Hall".into()), hidden: Some(true) };
    anna.change_device(lamp.id, &change).await.unwrap();
    there.lock().unwrap().lamps.get_mut("kitchen").unwrap().0 = true;
    let is_on = async || named(&emil, "Ceiling").await.filter(|lamp| lamp.is_on == Some(true));
    let lamp = eventually("the lamp going on", is_on).await;
    assert_eq!((lamp.room.as_deref(), lamp.hidden), (Some("Hall"), true));

    // Somebody who reads the house for long does not hold it up, and nobody has to look at anything else again.
    let mut reader = hub.home().await;
    let mut reading = reader.begin().await.unwrap();
    sqlx::query("select from house_devices").execute(&mut *reading).await.unwrap();
    let mut news = Box::pin(emil.changes());
    // The first thing it says is that anything can be different.
    assert!(news.next().await.unwrap().topics.is_none());
    let visits = async || -> i64 {
        sqlx::query_scalar("select times from visits").fetch_one(&mut hub.home().await).await.unwrap()
    };
    let before = visits().await;
    there.lock().unwrap().lamps.get_mut("kitchen").unwrap().0 = false;
    let is_off = async || named(&emil, "Ceiling").await.filter(|lamp| lamp.is_on == Some(false));
    eventually("the lamp going off", is_off).await;
    eventually("two more visits", async || (visits().await > before + 2).then_some(())).await;
    reading.rollback().await.unwrap();
    let mut heard = BTreeSet::new();
    while let Ok(Some(changed)) = tokio::time::timeout(Duration::from_millis(300), news.next()).await {
        heard.extend(changed.topics.expect("nothing was missed"));
    }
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
    there.lock().unwrap().lamps.remove("door");
    eventually("the lamp going away", async || named(&emil, "Lamp door").await.is_none().then_some(())).await;

    // Its own table is one like any other.
    let times: i64 = sqlx::query_scalar("select times from visits").fetch_one(&mut hub.home().await).await.unwrap();
    assert!(times > 1);

    // It goes on after the hub was started again, and nothing gets lost when the service is away.
    let hub = hub.restart().await;
    eventually("working again", async || (state(&emil).await == PluginState::Working).then_some(())).await;
    there.lock().unwrap().is_away = true;
    let trouble = async || match state(&emil).await {
        PluginState::Trouble { why, broken } => Some((why, broken)),
        _ => None,
    };
    assert_eq!(eventually("trouble", trouble).await, ("It answered with an error (502)".into(), false));
    assert!(!named(&emil, "Ceiling").await.unwrap().reachable);
    there.lock().unwrap().is_away = false;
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

    // The AI throws the table out, and it comes back.
    sqlx::query("drop table house_devices").execute(&mut hub.home().await).await.unwrap();
    assert!(emil.house().await.unwrap().is_empty());
    let louder = BuildPlugin { code: mended.code.replace("quiet", "loud"), ..mended };
    done(emil.build_plugin(&louder).await.unwrap());
    eventually("the bell again", || named(&emil, "Bell")).await;

    // The same with a single column.
    sqlx::query("alter table house_devices drop column room").execute(&mut hub.home().await).await.unwrap();
    assert_eq!(emil.house().await.unwrap().len(), 1);

    // Somebody goes back to a time before the bell was there. The bell still is.
    emil.go_back_to(empty.id).await.unwrap();
    eventually("the bell once more", || named(&emil, "Bell")).await;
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
    assert_eq!(words(wrong), "The username or the password is wrong");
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
