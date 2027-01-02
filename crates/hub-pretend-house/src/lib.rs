//! A smart home with devices that only exist in memory, and with a past, to try and test the hub without a real one. The
//! devices speak real Matter, and the rest is the program that a home has, so automations run here as they do there.
//!
//! `cargo run -p hub-pretend-house -- <data folder of a hub>` starts it next to a hub, or before it. With `--still` after
//! that, nothing changes by itself, so that a home can be compared with what comes out of its backup.
//!
//! With `--backup <file>` instead of a folder, it writes a backup of a made-up home in Home Assistant, which the pretend
//! house can import.
//!
//! It is also a register with new software for them. A hub that has `HOMEHUB_DEVICE_REGISTER=http://127.0.0.1:8499` offers it.

mod moving;
mod thread;

use std::{collections::BTreeMap, f64::consts::TAU, path::Path as Folder, sync::Arc, time::Duration};

use anyhow::Context;
use axum::{Json, Router, extract::Path, routing::get};
use hub_history::{History, Kind, Reading, Series};
use hub_house::{Around, Matter, Messages, Moves, SmartHome, Waiting, serve, take_restored};
use hub_house_line::{Door, Row};
use hub_matter::{
    Controller, Keys, Value,
    pretend::{Model, Network, Pretend, Unboxed, Updates, firmware},
};
use hub_tv::pretend::{self, Pretended};
use jiff::{SignedDuration, Timestamp};
use serde_json::json;
use tokio::{
    net::TcpListener,
    sync::{mpsc::unbounded_channel, oneshot, watch},
    task::JoinHandle,
    time::interval,
};

pub use moving::backup;

/// What each of them is called, by its number in the network.
pub const NAMES: [(u64, &str); 9] = [
    (1, "Heater in the hallway"),
    (2, "Sofa lamp"),
    (3, "Bedroom blind"),
    (4, "Outside"),
    (5, "Front door"),
    (6, "Button at the bed"),
    (7, "Bathroom heating"),
    (8, "Smoke alarm"),
    // Nobody ever hears from this one.
    (9, "Garage plug"),
];
/// Where the register with new software is, for whoever wants one.
pub const REGISTER: &str = "127.0.0.1:8499";
/// How long the devices have been there.
const DAYS: i64 = 40;
/// What the heater has used since it was made, in milliwatt-hours.
const METER: i64 = 412_300_000;

/// It runs until it is stopped.
pub struct PretendHouse {
    pub home: SmartHome,
    there: BTreeMap<&'static str, Pretend>,
    /// Nobody has added them yet.
    pub tv: Pretended,
    pub speaker: Pretended,
    messages: Arc<Messages>,
    end: oneshot::Sender<()>,
    runs: JoinHandle<()>,
}

impl PretendHouse {
    /// Starts it for the hub that has its data in this folder.
    pub async fn start(data: &Folder) -> anyhow::Result<Self> {
        let data = std::path::absolute(data)?;
        take_restored(&data)?;
        let folder = data.join("smart-home");
        std::fs::create_dir_all(&folder)?;
        let door = Door::open(&folder).await?.context("A smart home is running there already")?;
        if !folder.join("history.redb").exists() {
            begin(&folder)?;
        }
        let home = SmartHome::open(&folder)?;
        home.start_rules()?;
        let (network, wire) = Network::new();
        let keys = Keys::new()?;
        let (say, heard) = unbounded_channel();
        let matter = Controller::start(&keys, wire, say)?;
        let devices = models().map(|(node, model)| (node, Pretend::start(&network, &keys, node, model)));
        for (node, _) in NAMES {
            matter.follow(node);
        }
        let mut there = BTreeMap::new();
        for (node, device) in devices {
            let device = device?;
            matter.place(node, Some(device.place));
            there.extend(NAMES.iter().find(|(known, _)| *known == node).map(|(_, name)| (*name, device)));
        }
        let around = one_more(&network, &matter)?;
        let own = matter.clone();
        let messages = Arc::<Messages>::default();
        let matter = Matter { devices: matter, around, thread: thread::begin(keys.home()?, messages.clone()) };
        let (tv, speaker) = (pretend::samsung("Living room TV").await?, pretend::sonos("Kitchen speaker").await?);
        speaker.change(|now| (now.title, now.by) = ("Gymnopédie No. 1".into(), "Erik Satie".into()));
        let stick = pretend::cast("Bedroom TV").await?;
        stick.change(|now| now.app = Some("YouTube".into()));
        let mut cinema = pretend::android("Cinema").await?;
        let cinema_plays = pretend::cast("Cinema").await?;
        cinema.found.cast = Some(cinema_plays.found.address);
        let mut shown = cinema.now.subscribe();
        let nearby = [&tv, &speaker, &stick, &cinema].map(|one| (one.found.id.clone(), one.found.clone()));
        let (end, ends) = oneshot::channel::<()>();
        let lives = home.clone();
        let runs = tokio::spawn(async move {
            let (_stays, nearby) = ((stick, cinema, cinema_plays), watch::channel(nearby.into()).1);
            let ends = async {
                let _ = ends.await;
            };
            // Nobody sees its screen.
            let shows = async {
                let mut last = None;
                while let Ok(now) = shown.wait_for(|now| now.code != last).await {
                    last = now.code.clone();
                    println!("The TV “Cinema” shows this code: {}", last.as_deref().unwrap_or("none"));
                }
                std::future::pending().await
            };
            tokio::select! {
                () = serve(lives.clone(), door) => {}
                () = shows => {}
                () = lives.live(matter, heard, ends) => {}
                () = lives.live_with_players(nearby) => {}
                () = lives.clone().live_with_other_apps() => {}
                () = moving::moves_in(&lives, &network, &keys, &own) => {}
            }
            lives.stop_rules();
            lives.keep();
        });
        Ok(Self { home, there, tv, speaker, messages, end, runs })
    }

    pub async fn stop(self) {
        let _ = self.end.send(());
        let _ = self.runs.await;
    }

    /// The parts of a device as the hub hears of them.
    pub fn rows(&self, name: &str) -> Vec<Row> {
        self.home.follow().0.into_iter().filter(|row| row.name == name).collect()
    }

    pub fn is_on(&self, name: &str) -> Option<bool> {
        self.rows(name).iter().find_map(|row| row.is_on)
    }

    /// Somebody at home does something with a device itself.
    pub fn device(&self, name: &str) -> &Pretend {
        &self.there[name]
    }

    /// The same, and it says so in the Thread network.
    fn says(&self, name: &str) {
        if let Some((number, _)) = NAMES.iter().find(|(_, known)| *known == name) {
            self.messages.heard(thread::address(*number));
            self.messages.sent(thread::address(*number));
        }
    }

    pub fn open(&self, door: &str, is_open: bool) {
        self.device(door).set(1, 0x45, 0, (!is_open).into());
    }

    /// How warm it is outside, in degrees Celsius.
    pub fn outside(&self, degrees: f64) {
        self.device("Outside").set(1, 0x402, 0, Value::Int((degrees * 100.).round() as i64));
    }

    pub fn press(&self, button: &str) {
        self.device(button).happen(1, 0x3B, 1, Value::Struct(vec![(0, Value::Uint(1))]));
    }

    /// For as long as this is asked, the devices say something new now and then.
    pub async fn go_on(&self) {
        let mut every = interval(Duration::from_secs(4));
        let mut step = Timestamp::now().as_second();
        let mut counted = METER;
        loop {
            every.tick().await;
            step += 1;
            let power = 1_180_000 + (25_000. * chance(step)) as i64;
            self.device("Heater in the hallway").set(1, 0x90, 8, Value::Int(power));
            counted += power / 900;
            self.device("Heater in the hallway").set(1, 0x91, 1, Value::Struct(vec![(0, Value::Int(counted))]));
            self.outside(-3.1 + 0.2 * chance(step));
            self.says("Heater in the hallway");
            self.says("Outside");
            let (_, other) = NAMES[step.rem_euclid(8) as usize];
            self.says(other);
            if step % 15 == 0 {
                self.press("Button at the bed");
            }
        }
    }
}

/// They have been there for a while.
fn begin(folder: &Folder) -> anyhow::Result<()> {
    let home = SmartHome::open(folder)?;
    home.take_over(&NAMES.map(|(node, name)| (node, Moves { name: name.to_owned(), room: None })).into())?;
    let (rows, _) = home.follow();
    let ids = NAMES.map(|(_, name)| {
        let row = rows.iter().find(|row| row.name == name).expect("it was added");
        row.key.split('/').next().unwrap_or_default().to_owned()
    });
    drop(home);
    past(&History::open(&folder.join("history.redb"))?, &ids);
    Ok(())
}

/// One more waits to be added, with a cable, because nobody can pretend to have Bluetooth.
fn one_more(network: &Network, matter: &Controller) -> anyhow::Result<watch::Receiver<Around>> {
    let mut plug = Model::switched("Smart plug", 0x010A);
    plug.values.set(0, 0x28, 1, "Pretend".into());
    let new = Unboxed::new(network, 100, plug, None)?;
    let place = new.device.place;
    let waiting = Waiting { mark: 3840, made: None, place };
    let (says, around) = watch::channel(Around { waiting: vec![waiting], has_thread: false });
    let own = matter.clone();
    tokio::spawn(async move {
        // They are there for as long as this goes on.
        let (mut new, _says) = (new, says);
        while new.node.changed().await.is_ok() {
            if let Some(node) = *new.node.borrow_and_update() {
                own.place(node, Some(place));
            }
        }
    });
    Ok(around)
}

/// Lets people see how new software gets to the devices.
pub async fn register() -> anyhow::Result<()> {
    let register = TcpListener::bind(REGISTER).await?;
    Ok(axum::serve(register, makers()).await?)
}

/// One new version for all of them, which is large enough to see how it goes on.
fn makers() -> Router {
    const NUMBER: u32 = 3;
    let place = "/dcl/model/versions/{maker}/{product}";
    let file = firmware(NUMBER, "3.2.1", 600_000).expect("it can be written");
    let one = json!({ "modelVersion": {
        "softwareVersion": NUMBER,
        "softwareVersionString": "3.2.1",
        "softwareVersionValid": true,
        "otaUrl": format!("http://{REGISTER}/file"),
        "otaFileSize": file.len().to_string(),
        "maxApplicableSoftwareVersion": NUMBER - 1,
        "releaseNotesUrl": "https://example.com/notes",
    }});
    Router::new()
        .route(place, get(async || Json(json!({ "modelVersions": { "softwareVersions": [1, NUMBER] } }))))
        .route(&format!("{place}/{{number}}"), get(async move |_: Path<(u16, u16, u32)>| Json(one)))
        .route("/file", get(async move || file))
}

fn models() -> [(u64, Model); 8] {
    let heater = Model::switched("Eve Energy", 0x010A);
    let mut heater = heater.takes_updates(Updates::Installs);
    heater.values.set(1, 6, 0, true.into());
    heater.values.set(1, 0x90, 4, Value::Int(231_000));
    heater.values.set(1, 0x90, 5, Value::Int(5_200));
    heater.values.set(1, 0x90, 8, Value::Int(1_200_000));
    heater.values.set(1, 0x91, 1, Value::Struct(vec![(0, Value::Int(METER))]));

    let lamp = Model::lamp("Hue white ambiance").takes_updates(Updates::PutsBack);

    let mut blind = Model::new("Eve MotionBlinds", &[(1, 0x0202)]);
    for (attribute, value) in [(0, 0), (7, 0), (10, 0), (13, 0), (14, 2500), (11, 2500)] {
        blind.values.set(1, 0x102, attribute, Value::Uint(value));
    }
    blind.values.set(1, 0x102, 0xFFFC, Value::Uint(5));
    blind.commands = vec![(1, 0x102, 0), (1, 0x102, 1), (1, 0x102, 2), (1, 0x102, 5)];
    blind.does = Some(Box::new(|order, values| {
        let closed = match (order.command, &order.fields) {
            (0, _) => Value::Uint(0),
            (1, _) => Value::Uint(10_000),
            (5, Value::Struct(fields)) => fields.first().map_or(Value::Uint(0), |(_, value)| value.clone()),
            _ => return Some(None),
        };
        values.set(1, 0x102, 14, closed.clone());
        values.set(1, 0x102, 11, closed);
        Some(None)
    }));
    battery(&mut blind, 142);

    let mut outside = Model::new("Eve Weather", &[(1, 0x0302), (2, 0x0307)]);
    outside.values.set(1, 0x402, 0, Value::Int(-310));
    outside.values.set(2, 0x405, 0, Value::Uint(8_100));
    battery(&mut outside, 24);

    let mut door = Model::new("Eve Door", &[(1, 0x0015)]);
    door.values.set(1, 0x45, 0, true.into());
    battery(&mut door, 180);

    let mut button = Model::new("Hue dimmer", &[(1, 0x000F)]);
    button.values.set(1, 0x3B, 0, Value::Uint(2));
    button.values.set(1, 0x3B, 1, Value::Uint(0));
    battery(&mut button, 90);

    let mut heating = Model::new("Eve Thermo", &[(1, 0x0301)]);
    for (attribute, value) in [(0, 2_140), (3, 500), (4, 3_000), (0x12, 2_200)] {
        heating.values.set(1, 0x201, attribute, Value::Int(value));
    }
    for (attribute, value) in [(0x1B, 2), (0x1C, 4), (8, 40), (0xFFFC, 1)] {
        heating.values.set(1, 0x201, attribute, Value::Uint(value));
    }

    let mut smoke = Model::new("Smoke alarm", &[(1, 0x0076)]);
    for attribute in 0..=7 {
        smoke.values.set(
            1,
            0x5C,
            attribute,
            if attribute == 5 || attribute == 6 { false.into() } else { Value::Uint(0) },
        );
    }
    battery(&mut smoke, 200);
    [(1, heater), (2, lamp), (3, blind), (4, outside), (5, door), (6, button), (7, heating), (8, smoke)]
}

/// `left` is in half percent.
fn battery(model: &mut Model, left: u64) {
    model.values.set(0, 0x2F, 12, Value::Uint(left));
    model.values.set(0, 0x2F, 14, Value::Uint(u64::from(left < 30)));
    model.values.set(0, 0x2F, 0xFFFC, Value::Uint(2));
}

/// A number that always looks the same for the same `seed`, from -1 to 1.
fn chance(seed: i64) -> f64 {
    let mixed = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ((mixed ^ (mixed >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 40) as f64 / f64::from(1 << 23) - 1.
}

fn past(history: &History, ids: &[String; 9]) {
    let series = |device: usize, name: &str, unit: Option<&str>| Series {
        device: ids[device].clone(),
        name: name.into(),
        unit: unit.map(str::to_owned),
        kind: Kind::Holds,
    };
    let end = Timestamp::now() - SignedDuration::from_mins(2);
    let begin = end - SignedDuration::from_hours(24 * DAYS);
    let every = |minutes: i64| {
        (0..DAYS * 24 * 60 / minutes).map(move |step| (step, begin + SignedDuration::from_mins(step * minutes)))
    };
    let hour = |at: Timestamp| (at.as_second() % 86_400) as f64 / 3600.;

    let (is_on, power) = (series(0, "1/6/0", None), series(0, "1/144/8", Some("watt")));
    // What its meter counts ends at what it says now.
    let counts = series(0, "1/145/1.0", Some("kilowatt_hour"));
    let is_heater_on = |at: Timestamp| (5.5..8.).contains(&hour(at)) || (16.0..21.5).contains(&hour(at));
    let heats = |step: i64, at| is_heater_on(at) && step % 7 < 4;
    let watts = |step: i64, at| if heats(step, at) { 1180. + 25. * chance(step) } else { 0.4 };
    let in_all: f64 = every(5).map(|(step, at)| watts(step, at) / 12_000.).sum();
    let mut counted = METER as f64 / 1_000_000. - in_all;
    let mut was_on = None;
    for (step, at) in every(5) {
        let on = is_heater_on(at);
        if was_on != Some(on) {
            history.record(&is_on, at, Reading::YesOrNo(on));
            was_on = Some(on);
        }
        history.record(&power, at, Reading::Number(watts(step, at)));
        counted += watts(step, at) / 12_000.;
        history.record(&counts, at, Reading::Number((counted * 1000.).round() / 1000.));
    }
    let (warm, wet) = (series(3, "1/1026/0", Some("celsius")), series(3, "2/1029/0", Some("percent")));
    for (step, at) in every(10) {
        // The battery was empty for two days.
        if (DAYS * 144 / 2..DAYS * 144 / 2 + 288).contains(&step) {
            if step == DAYS * 144 / 2 {
                history.silent(&ids[3], at);
            }
            continue;
        }
        let day = -4. * ((hour(at) - 2.) / 24. * TAU).cos();
        let weather = 5. * (step as f64 / 1100.).sin() + 0.4 * chance(step);
        let degrees = -2. + day + weather;
        history.record(&warm, at, Reading::Number((degrees * 100.).round() / 100.));
        history.record(&wet, at, Reading::Number((78. - 2. * day + 3. * chance(step + 7)).clamp(20., 100.).round()));
    }
    let position = series(2, "1/258/14", Some("percent"));
    let closed = series(4, "1/69/0", None);
    let heating = series(6, "1/513/0", Some("celsius"));
    for (step, at) in every(60 * 12) {
        history.record(&position, at, Reading::Number(if step % 2 == 0 { 0. } else { 75. }));
    }
    for (step, at) in every(37) {
        if chance(step) > 0.55 && hour(at) > 5. {
            history.record(&closed, at, Reading::YesOrNo(false));
            history.record(&closed, at + SignedDuration::from_secs(20 + (step % 90)), Reading::YesOrNo(true));
        }
    }
    for (step, at) in every(15) {
        let degrees = 20.8 + 0.9 * ((hour(at) - 8.) / 24. * TAU).sin() + 0.15 * chance(step);
        history.record(&heating, at, Reading::Number((degrees * 100.).round() / 100.));
    }
    let press = Series { kind: Kind::Happens, ..series(5, "1/59/event 1", None) };
    for (step, at) in every(45) {
        if chance(step + 3) > 0.7 {
            history.record(&press, at, Reading::Nothing);
        }
    }
    history.flush();
}
