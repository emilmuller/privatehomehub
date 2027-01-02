//! The smart home with devices that only exist in memory. They speak real Matter.

use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

use data_encoding::BASE64;
use hub_house::{Around, Matter, Moves, Node, SmartHome};
use hub_house_line::{Appliance, Guest, GuestNow, News, Offer, Row, RuleFile};
use hub_matter::{
    Controller, Keys, Memory, Packets, Value,
    pretend::{CODE, Fault, Model, Network, Pretend, Unboxed, Updates, firmware},
};
use hub_protocol::house::{
    AUTOMATIC, AddDevice, Adding, AirHeard, AirReport, AirTask, AskGraph, Command, ContactState, DeviceKind, NewFirmware,
    PreviewStep, Removed, Stage, UpdateStage,
};
use jiff::{SignedDuration, Timestamp};
use serde_json::json;
use tokio::{
    sync::{mpsc::unbounded_channel, watch},
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

const PLUG: u16 = 0x010A;

struct Home {
    home: SmartHome,
    network: Network,
    keys: Keys,
    matter: Controller,
    says_around: watch::Sender<Around>,
    live: JoinHandle<()>,
}

impl Home {
    fn open(folder: &Path, names: &[(u64, &str)]) -> Self {
        Self::open_with(folder, names, Network::new().0, Keys::new().unwrap(), Memory::default())
    }

    /// With devices that were there before.
    fn open_with(folder: &Path, names: &[(u64, &str)], network: Network, keys: Keys, memory: Memory) -> Self {
        let filter = tracing_subscriber::EnvFilter::from_default_env();
        let _ = tracing_subscriber::fmt().with_env_filter(filter).with_test_writer().try_init();
        // What one before it has begun ends a moment after it.
        let begun = Instant::now();
        let home = loop {
            match SmartHome::open(folder) {
                Ok(home) => break home,
                Err(error) => assert!(begun.elapsed() < Duration::from_secs(10), "{error}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let moves = names.iter().map(|(node, name)| (*node, Moves { name: (*name).into(), room: None }));
        home.take_over(&moves.collect()).unwrap();
        let (say, heard) = unbounded_channel();
        let matter = Controller::start_with(&keys, network.connect(), say, memory).unwrap();
        for Node { number: node, last_event, versions, .. } in home.nodes() {
            matter.follow_on(node, last_event, versions);
        }
        let (own, controller) = (home.clone(), matter.clone());
        let (says_around, around) = watch::channel(Around::default());
        let reach = Matter { devices: controller, around, thread: watch::channel(None).1 };
        let live = tokio::spawn(async move { own.live(reach, heard, std::future::pending()).await });
        Self { home, network, keys, matter, says_around, live }
    }

    fn add(&self, node: u64, model: Model) -> Pretend {
        let device = Pretend::start(&self.network, &self.keys, node, model).unwrap();
        self.matter.follow(node);
        self.matter.place(node, Some(device.place));
        device
    }

    /// Waits until a device is like this.
    async fn until(&self, name: &str, wanted: impl Fn(&Row) -> bool) -> Row {
        let (_, mut news) = self.home.follow();
        let wait = async {
            loop {
                let (rows, _) = self.home.follow();
                if let Some(row) = rows.into_iter().find(|row| row.name == name && wanted(row)) {
                    return row;
                }
                let _ = news.recv().await;
            }
        };
        timeout(Duration::from_secs(90), wait).await.expect("nothing came")
    }

    async fn close(self) {
        self.live.abort();
        let _ = self.live.await;
    }
}

fn id(row: &Row) -> Uuid {
    row.key.split('/').next().unwrap().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plug_is_switched_recorded_and_remembered() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "Heater")]);
    let row = home.until("Heater", |_| true).await;
    assert!(!row.reachable && row.can.is_empty(), "nobody knows yet what it is");
    assert!(row.details.connecting_until.is_some(), "nobody knows yet whether it's offline");

    // It has a button that says when it is pressed.
    let mut model = Model::switched("Plug", PLUG);
    model.values.set(1, 0x3B, 1, Value::Uint(0));
    let plug = home.add(7, model);
    let row = home.until("Heater", |row| row.reachable).await;
    assert_eq!(row.details.connecting_until, None);
    assert_eq!((row.is_on, row.can.join(" ")), (Some(false), "on off later".into()));
    let begun = Timestamp::now();
    // The history counts in milliseconds, and the plug answers sooner than that.
    tokio::time::sleep(Duration::from_millis(5)).await;
    home.home.order(&row.key, &Command::new("on")).await.unwrap();
    home.until("Heater", |row| row.is_on == Some(true)).await;
    // Somebody presses the button on the plug.
    plug.set(1, 6, 0, false.into());
    home.until("Heater", |row| row.is_on == Some(false)).await;
    plug.happen(1, 0x3B, 1, Value::Struct(vec![(0, Value::Uint(1))]));

    let refused = home.home.order(&row.key, &Command::new("open")).await.unwrap_err();
    assert_eq!(refused.to_string(), "Heater can't do this");

    let look = timeout(Duration::from_secs(20), async {
        loop {
            let look = home.home.look(id(&row)).unwrap();
            if let Some(press) = look.happened.iter().find(|one| one.name == "Initial press").cloned() {
                return (look, press);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let (look, press) = look.await.unwrap();
    assert_eq!(look.contact.state, ContactState::Connected);
    assert!(look.about.iter().any(|fact| (fact.name.as_str(), fact.value.as_str()) == ("Manufacturer", "Pretend")));
    let is_on = look.values.iter().find(|value| value.key == "1/6/0").unwrap();
    assert_eq!((is_on.group.as_str(), is_on.value.clone()), ("On and off", json!(false)));
    assert_eq!(press.value, json!({ "New position": 1 }));

    let ask = |key: &str| AskGraph { key: key.into(), from: begun, to: Timestamp::now(), columns: 10 };
    let graph = home.home.graph(id(&row), &ask("1/6/0")).unwrap();
    let values: Vec<_> = graph.moments.iter().map(|moment| moment.value.clone()).collect();
    assert_eq!(values, [json!(false), json!(true), json!(false)]);
    assert_eq!(graph.columns.len(), 10);

    // The next time, everything is there, although nobody has heard from the plug yet.
    home.close().await;
    drop(plug);
    let home = Home::open(folder.path(), &[]);
    let row = home.until("Heater", |_| true).await;
    assert_eq!((row.is_on, row.reachable, row.can.join(" ")), (Some(false), false, "on off later".into()));
    assert_eq!(home.home.look(id(&row)).unwrap().happened, look.happened);
    assert_eq!(home.home.nodes().len(), 1);
    let node = &home.home.nodes()[0];
    assert!(node.last_event.is_some(), "it knows what has happened already");
    assert!(node.versions.has(0, 0x28), "the plug doesn't have to say again who made it");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_nobody_knows_shows_up_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[]);
    let _lamp = home.add(9, Model::switched("Reading lamp", 0x100));
    let row = home.until("Reading lamp", |row| row.reachable).await;
    home.home.rename(&row.key, " Sofa lamp ").unwrap();
    home.until("Sofa lamp", |row| row.key.ends_with("/1")).await;
    // Without a name, it has its own again.
    home.home.rename(&row.key, " ").unwrap();
    home.until("Reading lamp", |_| true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_is_gone_leaves_a_gap() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "Plug")]);
    let mut model = Model::switched("Plug", PLUG);
    // How well it receives Wi-Fi. It doesn't tell when that changes.
    model.values.set(0, 0x36, 4, Value::Int(-50));
    let plug = home.add(7, model);
    let row = home.until("Plug", |row| row.reachable).await;
    let since = Timestamp::now() - SignedDuration::from_secs(60);
    plug.fault(Fault::Silent);
    // It says so as soon as somebody tries to use it, and doesn't wait for the next sign of life.
    let failed = home.home.order(&row.key, &Command::new("on")).await.unwrap_err();
    assert_eq!(failed.to_string(), "Plug: The device doesn't answer");
    home.matter.place(7, None);
    home.until("Plug", |row| !row.reachable).await;
    let ask = AskGraph { key: "1/6/0".into(), from: since, to: Timestamp::now(), columns: 4 };
    let graph = home.home.graph(id(&row), &ask).unwrap();
    assert!(graph.moments.last().unwrap().is_gone, "{graph:?}");
    let look = home.home.look(id(&row)).unwrap();
    assert_ne!(look.contact.state, ContactState::Connected);

    // It doesn't repeat what is still the same, and that is known again all the same.
    plug.set(0, 0x36, 4, Value::Int(-70));
    plug.fault(Fault::None);
    home.matter.place(7, Some(plug.place));
    home.until("Plug", |row| row.reachable).await;
    // The history counts in milliseconds.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let graph = home.home.graph(id(&row), &AskGraph { to: Timestamp::now(), ..ask }).unwrap();
    let last = graph.moments.last().unwrap();
    assert_eq!((last.is_gone, &last.value), (false, &json!(false)), "{graph:?}");
    // Whoever looks at it gets the rest a moment later.
    let again = soon(async || {
        let again = home.home.look(id(&row)).unwrap();
        let signal = again.values.iter().find(|value| value.key == "0/54/4").unwrap();
        (signal.value.as_f64() == Some(-70.)).then_some(again)
    });
    let again = again.await;
    assert_eq!(again.values.len(), look.values.len());
    assert!(again.values.iter().zip(&look.values).all(|(again, before)| again.at > before.at));
}

/// What the app does for a new device that is next to it, with this device as the only one in reach.
async fn lend_bluetooth(home: SmartHome, adding: Uuid, device: Unboxed) {
    let (mut task, mut heard) = (0, 0);
    let mut say = |one: AirHeard| {
        home.air_heard(adding, AirReport { first: heard, heard: vec![one] });
        heard += 1;
    };
    let mut link: Option<Packets> = None;
    loop {
        let packet = async {
            match &mut link {
                Some(link) => link.from_device.recv().await,
                None => std::future::pending().await,
            }
        };
        let tasks = tokio::select! {
            tasks = home.air_tasks(adding, task) => tasks,
            packet = packet => {
                match packet {
                    Some(packet) => say(AirHeard::Packet { packet: BASE64.encode(&packet) }),
                    None => {
                        link = None;
                        say(AirHeard::Lost { problem: String::new() });
                    }
                }
                continue;
            }
        };
        for one in tasks.tasks.into_iter().skip(usize::try_from(task - tasks.first).unwrap()) {
            task += 1;
            match one {
                AirTask::Listen => {
                    let about = BASE64.encode(&[0, 0x00, 0x0F, 0xF1, 0xFF, 0x00, 0x80, 0]);
                    say(AirHeard::Found { address: "lamp".into(), about, strength: Some(-50) });
                }
                AirTask::Connect { address } => {
                    assert_eq!(address, "lamp");
                    let connected = device.connect();
                    say(AirHeard::Connected { most: connected.most });
                    link = Some(connected);
                }
                AirTask::Send { packet } => {
                    let packet = BASE64.decode(packet.as_bytes()).unwrap();
                    link.as_ref().unwrap().to_device.send(packet).await.unwrap();
                    say(AirHeard::Sent);
                }
                AirTask::End | AirTask::Other => return std::future::pending().await,
            }
        }
    }
}

/// Adds a device that comes out of its box, with its code. Returns how that went, and what lends it Bluetooth.
async fn bring_in(home: &Home, device: Unboxed) -> (Adding, JoinHandle<()>) {
    let (mut registered, place, matter) = (device.node.clone(), device.device.place, home.matter.clone());
    tokio::spawn(async move {
        while registered.changed().await.is_ok() {
            if let Some(node) = *registered.borrow_and_update() {
                matter.place(node, Some(place));
            }
        }
    });
    let begun = loop {
        match home.home.add(AddDevice { code: CODE.into(), wifi: None }) {
            Err(error) if error.to_string() == "The smart home is still starting" => {
                tokio::time::sleep(Duration::from_millis(5)).await
            }
            begun => break begun.unwrap(),
        }
    };
    assert_eq!(begun.stage, Stage::Looks);
    let bluetooth = tokio::spawn(lend_bluetooth(home.home.clone(), begun.id, device));
    let (_, mut news) = home.home.follow();
    let over = async {
        loop {
            let now = home.home.adding().unwrap();
            tracing::info!(?now, "adding");
            if now.stage.is_over() {
                return now;
            }
            let _ = news.recv().await;
        }
    };
    (timeout(Duration::from_secs(60), over).await.expect("it takes too long"), bluetooth)
}

/// The dataset of a Thread network, which the home is in from now on.
fn join_thread(home: &Home) -> Vec<u8> {
    let dataset = [&[3, 4][..], b"Home", &[2, 8, 1, 2, 3, 4, 5, 6, 7, 8]].concat();
    home.home.secrets().keep_thread(&dataset).unwrap();
    home.says_around.send_modify(|around| around.has_thread = true);
    dataset
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_lamp_is_added_with_its_code_and_removed() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[]);
    let dataset = join_thread(&home);
    let wrong = home.home.add(AddDevice { code: "3497-011-2333".into(), wifi: None });
    assert_eq!(wrong.unwrap_err().to_string(), "A digit of the code is wrong");
    let lamp = Unboxed::new(&home.network, 1, Model::switched("Lamp", 0x0100), Some(dataset)).unwrap();
    let (done, bluetooth) = bring_in(&home, lamp).await;
    assert_eq!((done.stage, done.problem.as_deref(), done.network.as_deref()), (Stage::Added, None, Some("Home")));
    assert_eq!((done.maker.as_deref(), done.name.as_deref()), (Some("Pretend"), Some("Lamp")));
    let row = home.until("Lamp", |row| row.reachable).await;
    assert_eq!((done.device, done.was_here), (Some(id(&row)), false));
    home.home.order(&row.key, &Command::new("on")).await.unwrap();

    let invitation = home.home.invite(id(&row)).await.unwrap();
    assert!(invitation.qr.starts_with("MT:") && invitation.until > Timestamp::now());
    assert_eq!(home.home.remove(id(&row)).await.unwrap(), Removed { needs_reset: false });
    assert!(home.home.follow().0.is_empty() && home.home.removed().unwrap().len() == 1);
    bluetooth.abort();
    home.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_reset_and_added_again_is_still_the_same() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[]);
    let dataset = join_thread(&home);
    let lamp = |number| {
        Unboxed::new(&home.network, number, Model::switched("Lamp", 0x0100), Some(dataset.clone())).unwrap()
    };
    let (first, bluetooth) = bring_in(&home, lamp(1)).await;
    let row = home.until("Lamp", |row| row.reachable).await;
    home.home.rename(&row.key, "Reading lamp").unwrap();
    let node = home.home.nodes()[0].number;

    // Another one of the same kind is another lamp.
    bluetooth.abort();
    let (second, bluetooth) = bring_in(&home, lamp(2)).await;
    assert!(!second.was_here && second.device != first.device);
    bluetooth.abort();

    home.matter.place(node, None);
    // Nobody waits for the next sign of life once it doesn't answer.
    home.home.order(&row.key, &Command::new("on")).await.unwrap_err();
    home.until("Reading lamp", |row| !row.reachable).await;
    let (third, bluetooth) = bring_in(&home, lamp(1)).await;
    assert_eq!((third.device, third.was_here), (first.device, true));
    let now = home.until("Reading lamp", |row| row.reachable).await;
    assert_eq!((&now.key, home.home.follow().0.len()), (&row.key, 2));
    home.home.order(&now.key, &Command::new("on")).await.unwrap();
    assert!(home.home.removed().unwrap().contains(&node), "nobody looks for its old number any more");
    bluetooth.abort();
    home.close().await;
    let home = SmartHome::open(folder.path()).unwrap();
    assert_eq!(home.nodes().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_is_gone_can_be_removed() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "Heater")]);
    let row = home.until("Heater", |_| true).await;
    assert_eq!(home.home.remove(id(&row)).await.unwrap(), Removed { needs_reset: true });
    assert!(home.home.follow().0.is_empty());
    home.close().await;
    let home = SmartHome::open(folder.path()).unwrap();
    assert!(home.nodes().is_empty() && home.removed().unwrap().contains(&7));
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_get_new_software() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "Good"), (8, "Stubborn")]);
    let lamp = |updates| Model::switched("Lamp", 0x0100).takes_updates(updates);
    let _lamps = [home.add(7, lamp(Updates::Installs)), home.add(8, lamp(Updates::PutsBack))];
    let mut ids = Vec::new();
    for name in ["Good", "Stubborn"] {
        ids.push(id(&home.until(name, |row| row.reachable).await));
    }
    let software = home.home.software();
    assert!(software.iter().all(|one| (one.made, one.version) == ((0xFFF1, 0x8000), 1)));
    assert_eq!(home.home.update(ids[0]).unwrap_err().to_string(), "There is no update for this device");

    let new = NewFirmware { version: "3.0".into(), ..NewFirmware::default() };
    let offers = ids.iter().map(|id| Offer { device: *id, number: 3, new: new.clone() }).collect();
    home.home.offer(offers, Timestamp::now());
    let file = folder.path().join("lamp.ota");
    std::fs::write(&file, firmware(3, "3.0", 5000).unwrap()).unwrap();
    for (name, id) in ["Good", "Stubborn"].into_iter().zip(&ids) {
        home.until(name, |row| row.details.update.as_deref() == Some("3.0")).await;
        home.home.update(*id).unwrap();
        home.until(name, |row| row.details.is_updating).await;
        home.home.install(*id, &file).unwrap();
    }
    std::fs::remove_file(&file).unwrap();

    home.until("Good", |row| row.details.update.is_none() && !row.details.is_updating && row.reachable).await;
    let about = home.home.look(ids[0]).unwrap().firmware.unwrap();
    assert_eq!((about.version.as_str(), about.new, about.updating), ("3.0", None, None));

    // The second one waited for the first one, and is as it was. Somebody can try again.
    home.until("Stubborn", |row| !row.details.is_updating && row.details.update_problem.is_some()).await;
    let about = home.home.look(ids[1]).unwrap().firmware.unwrap();
    let failed = about.updating.unwrap();
    assert_eq!((about.version.as_str(), failed.stage), ("1.0", UpdateStage::Failed));
    assert_eq!(failed.problem.as_deref(), Some("The device kept its old version"));
    home.home.update(ids[1]).unwrap();
    home.home.stop_update(ids[1], None).unwrap();
    assert_eq!(home.home.look(ids[1]).unwrap().firmware.unwrap().updating, None);
    home.close().await;
}

/// A file as the hub sends it, once it has made JavaScript of it.
fn rule(name: &str, devices: &[&str], code: &str) -> RuleFile {
    let devices = devices.iter().map(|name| (*name).to_owned()).collect();
    RuleFile { name: name.into(), version: "1".into(), code: code.into(), devices, ..RuleFile::default() }
}

const RULES: &str = r#"import { keep, observable, tell, whenever } from "home";
import { bedButton, sofaLamp } from "devices";
export const guests = observable(false, { label: "We have guests" });
whenever(bedButton.pressed, () => guests.set(!guests()));
keep(sofaLamp.isOn, guests);
whenever(guests, () => tell("everyone", "Somebody is here"));"#;

#[tokio::test(flavor = "multi_thread")]
async fn rules_run_next_to_the_devices() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "Bed button"), (8, "Sofa lamp")]);
    home.home.start_rules().unwrap();
    let mut model = Model::new("Button", &[(1, 0x000F)]);
    model.values.set(1, 0x3B, 0xFFFC, Value::Uint(0b10));
    model.values.set(1, 0x3B, 1, Value::Uint(0));
    let button = home.add(7, model);
    let lamp = home.add(8, Model::switched("Lamp", 0x0100));
    let row = home.until("Sofa lamp", |row| row.reachable).await;
    home.until("Bed button", |row| row.reachable).await;
    let in_code = home.home.in_code().await.unwrap();
    assert_eq!(in_code.names[&id(&row)], "sofaLamp");
    assert!(in_code.types.contains("export declare const bedButton: Button;"), "{}", in_code.types);

    // The hub listens all the time.
    let hub = home.home.follow();
    home.home.set_rules(vec![rule("evening", &["bedButton", "sofaLamp"], RULES)]).unwrap();
    let guests = home.until("We have guests", |_| true).await;
    assert_eq!((guests.is_on, guests.reachable), (Some(false), true));
    assert_eq!((guests.details.made_by.as_deref(), &row.details.made_by), (Some("evening"), &None));
    // The last press was before the rules, and a new connection counts as old for a while.
    tokio::time::sleep(Duration::from_secs(11)).await;
    button.happen(1, 0x3B, 1, Value::Struct(vec![(0, Value::Uint(1))]));
    home.until("We have guests", |row| row.is_on == Some(true)).await;
    home.until("Sofa lamp", |row| row.is_on == Some(true)).await;
    home.home.order(&guests.key, &Command::new("off")).await.unwrap();
    home.until("Sofa lamp", |row| row.is_on == Some(false)).await;
    let refused = home.home.order(&guests.key, &Command::new("open")).await.unwrap_err();
    assert_eq!(refused.to_string(), "We have guests can't do this");
    assert!(home.home.rename(&guests.key, "Party").unwrap_err().to_string().contains("automation evening"));

    // Both say who wanted something from them.
    let lamp_inside = home.home.look(id(&row)).unwrap();
    let last = &lamp_inside.happened[0];
    assert_eq!((last.name.as_str(), &last.value["Command"]), ("Command", &json!("Off")));
    assert_eq!(last.value["Started by"], "Automation evening");
    let inside = home.home.look(guests.details.inside.unwrap()).unwrap();
    assert_eq!((inside.values[0].key.as_str(), &inside.values[0].value), ("guests", &json!(false)));
    let ask = AskGraph {
        key: "guests".into(),
        from: Timestamp::now() - SignedDuration::from_mins(1),
        to: Timestamp::now(),
        columns: 10,
    };
    let graph = home.home.graph(guests.details.inside.unwrap(), &ask).unwrap();
    assert_eq!(
        graph.moments.iter().map(|moment| &moment.value).collect::<Vec<_>>(),
        [&json!(false), &json!(true), &json!(false)]
    );
    let now = home.home.rules_now().await.unwrap();
    assert_eq!((now.files.len(), now.files[0].problem.as_ref(), now.files[0].rules.len()), (1, None, 3));
    assert!(now.lines.iter().any(|line| line.row.as_ref() == Some(&row.key) && !line.is_problem), "{:?}", now.lines);
    assert_eq!(home.home.messages().len(), 0, "somebody was there to hear it");
    drop(hub);
    home.home.order(&guests.key, &Command::new("on")).await.unwrap();
    home.until("Sofa lamp", |row| row.is_on == Some(true)).await;

    // Somebody sets it by hand, and changes their mind.
    home.home.order(&row.key, &Command::new("off")).await.unwrap();
    let by_hand = home.until("Sofa lamp", |row| row.is_on == Some(false) && row.details.by_hand.is_some()).await;
    assert!(by_hand.can.iter().any(|can| can == AUTOMATIC));
    let details = by_hand.details.by_hand.unwrap();
    assert_eq!(
        (details.until, details.automation.as_deref(), details.wants),
        (None, Some("evening"), Command::new("on"))
    );
    home.home.order(&row.key, &Command::new(AUTOMATIC)).await.unwrap();
    let lamp_now = home.until("Sofa lamp", |row| row.is_on == Some(true) && row.details.by_hand.is_none()).await;
    assert!(lamp_now.can.iter().all(|can| can != AUTOMATIC));

    // What a change would have done, tried with what has just happened.
    let other = rule(
        "evening",
        &["bedButton", "sofaLamp"],
        &RULES.replace("keep(sofaLamp.isOn, guests)", "keep(sofaLamp.isOn, () => !guests())"),
    );
    let preview = home.home.preview(vec![other.clone()], &["evening".into()], 1).await.unwrap();
    assert_eq!(preview.problems, Vec::<String>::new());
    let of = |key: &str| preview.rows.iter().find(|one| one.key == key).unwrap();
    let is_on = |steps: &[PreviewStep]| steps.iter().filter_map(|step| step.is_on).collect::<Vec<_>>();
    // A press, and then somebody set the guests to no and to yes. That they turned off the lamp is no part of it.
    assert_eq!(is_on(&of(&row.key).before), [false, true, false, true]);
    assert_eq!(is_on(&of(&row.key).after), [true, false, true, false]);
    let words: Vec<_> =
        preview.messages.iter().map(|message| (message.words.as_str(), message.before, message.after)).collect();
    assert_eq!(words, [("Somebody is here", true, true); 2]);
    assert_eq!(home.home.rules_now().await.unwrap().files.len(), 1);
    // Nobody hears what somebody else has for themselves.
    let theirs = RuleFile { name: "theirs".into(), is_private: true, ..other };
    let mine = rule("evening", &["bedButton", "sofaLamp"], RULES);
    let preview = home.home.preview(vec![mine, theirs], &["evening".into()], 1).await.unwrap();
    assert!(!format!("{preview:?}").contains("theirs"));

    // What a file makes is gone for everybody while it belongs to somebody, and comes back.
    let everybody = |home: &SmartHome| home.follow().0.iter().any(|row| row.name == "We have guests");
    let mine = rule("evening", &["bedButton", "sofaLamp"], RULES);
    let (_, mut news) = home.home.follow();
    home.home.set_rules(vec![RuleFile { is_private: true, ..mine.clone() }]).unwrap();
    assert!(!everybody(&home.home));
    let is_gone =
        async { while !matches!(news.recv().await, Ok(News::Gone { keys }) if keys.contains(&guests.key)) {} };
    timeout(Duration::from_secs(10), is_gone).await.unwrap();
    // Whoever it belongs to still has it.
    let own = home.home.rules_now().await.unwrap().files.remove(0).own;
    assert!(own.iter().any(|row| row.key == guests.key));
    home.home.set_rules(vec![mine]).unwrap();
    assert!(home.home.rules_now().await.unwrap().files.remove(0).own.is_empty());
    assert!(everybody(&home.home));

    // A copy for a backup has all of it, and can be opened somewhere else.
    let copy = tempfile::tempdir().unwrap();
    home.home.copy_to(copy.path()).unwrap();
    let copied = SmartHome::open(copy.path()).unwrap();
    let names =
        |home: &SmartHome| home.follow().0.into_iter().map(|row| (row.key, row.name)).collect::<BTreeMap<_, _>>();
    assert!(names(&copied).contains_key(&row.key));
    let ask = AskGraph {
        key: "1/6/0".into(),
        from: Timestamp::now() - SignedDuration::from_mins(5),
        to: Timestamp::now(),
        columns: 10,
    };
    let moments =
        |home: &SmartHome| home.graph(id(&row), &ask).unwrap().moments.iter().filter(|moment| !moment.is_gone).count();
    assert_eq!(moments(&copied), moments(&home.home));
    let did = home.home.rules_now().await.unwrap().lines;
    copied.start_rules().unwrap();
    let there = copied.rules_now().await.unwrap();
    assert_eq!((there.files.len(), there.lines.get(..did.len())), (1, Some(&did[..])));
    copied.stop_rules();
    drop(copied);

    // Without the hub, everything goes on where it was.
    home.home.stop_rules();
    home.close().await;
    drop((button, lamp));
    let home = Home::open(folder.path(), &[]);
    assert!(home.home.rules_now().await.is_err());
    home.home.start_rules().unwrap();
    let guests = home.until("We have guests", |row| row.reachable).await;
    assert_eq!(guests.is_on, Some(true));
    assert_eq!(home.home.rules_now().await.unwrap().lines.get(..did.len()), Some(&did[..]));
    let row = home.until("Sofa lamp", |_| true).await;
    // A name in code stays while a rule uses it.
    home.home.rename(&row.key, "Corner lamp").unwrap();
    assert_eq!(home.home.in_code().await.unwrap().names[&id(&row)], "sofaLamp");
    home.home.set_rules(Vec::new()).unwrap();
    home.home.rename(&row.key, "Reading lamp").unwrap();
    let renamed = async {
        while home.home.in_code().await.unwrap().names.get(&id(&row)).is_none_or(|name| name != "readingLamp") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(10), renamed).await.unwrap();
    assert!(home.home.follow().0.iter().all(|row| row.name != "We have guests"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lamp_does_what_another_did_a_while_ago() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "First"), (8, "Second")]);
    home.home.start_rules().unwrap();
    let first = home.add(7, Model::switched("Lamp", 0x0100));
    let _second = home.add(8, Model::switched("Lamp", 0x0100));
    for name in ["First", "Second"] {
        home.until(name, |row| row.reachable).await;
    }
    home.home.in_code().await.unwrap();
    let code = "import { ago, keep } from \"home\";\nimport { first, second } from \"devices\";\n\
                keep(second.isOn, ago(first.isOn, \"2 s\"));";
    home.home.set_rules(vec![rule("again", &["first", "second"], code)]).unwrap();
    let begun = Instant::now();
    first.set(1, 6, 0, true.into());
    home.until("Second", |row| row.is_on == Some(true)).await;
    assert!(begun.elapsed() >= Duration::from_secs(2), "{:?}", begun.elapsed());
    first.set(1, 6, 0, false.into());
    home.until("Second", |row| row.is_on == Some(false)).await;
}

/// An update takes the smart home a few seconds, and somebody may press a button just then.
#[tokio::test(flavor = "multi_thread")]
async fn a_button_pressed_during_a_restart_counts() {
    let folder = tempfile::tempdir().unwrap();
    let names = [(7, "Bed button"), (8, "Sofa lamp")];
    let home = Home::open(folder.path(), &names);
    home.home.start_rules().unwrap();
    let mut model = Model::new("Button", &[(1, 0x000F)]);
    model.values.set(0, 0x33, 2, Value::Uint(0));
    model.values.set(1, 0x3B, 0xFFFC, Value::Uint(0b10));
    model.values.set(1, 0x3B, 1, Value::Uint(0));
    let (button, lamp) = (home.add(7, model), home.add(8, Model::switched("Lamp", 0x0100)));
    for (_, name) in names {
        home.until(name, |row| row.reachable).await;
    }
    home.home.in_code().await.unwrap();
    let toggles = "import { whenever } from \"home\";\nimport { bedButton, sofaLamp } from \"devices\";\n\
                   whenever(bedButton.pressed, () => sofaLamp.toggle());";
    home.home.set_rules(vec![rule("bed", &["bedButton", "sofaLamp"], toggles)]).unwrap();

    let connections = home.matter.rest().await;
    let Home { home: old, network, keys, live, .. } = home;
    live.await.unwrap();
    old.stop_rules();
    old.keep();
    drop(old);
    button.happen(1, 0x3B, 1, Value::Struct(vec![(0, Value::Uint(1))]));

    let home = Home::open_with(folder.path(), &names, network, keys, Memory { connections, ..Memory::default() });
    home.home.start_rules().unwrap();
    home.matter.place(7, Some(button.place));
    home.matter.place(8, Some(lamp.place));
    let row = home.until("Sofa lamp", |row| row.is_on == Some(true)).await;
    let ask = AskGraph {
        key: "connected".into(),
        from: Timestamp::now() - SignedDuration::from_mins(1),
        to: Timestamp::now(),
        columns: 10,
    };
    let graph = home.home.graph(id(&row), &ask).unwrap();
    assert!(graph.moments.iter().all(|moment| moment.value != json!(false)), "nobody lost it: {:?}", graph.moments);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lamp_knows_how_bright_it_should_be_before_it_goes_on() {
    const CODE: &str = r#"import { keep, observable, percent } from "home";
import { sofaLamp } from "devices";
export const evening = observable(false, { label: "Evening" });
keep(sofaLamp.level, () => percent(20));
keep(sofaLamp.isOn, evening);"#;
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(8, "Sofa lamp")]);
    home.home.start_rules().unwrap();
    let _lamp = home.add(8, Model::lamp("Lamp"));
    let row = home.until("Sofa lamp", |row| row.is_on == Some(true) && row.level == Some(63.)).await;
    home.home.set_rules(vec![rule("evening", &["sofaLamp"], CODE)]).unwrap();
    home.until("Sofa lamp", |row| row.is_on == Some(false) && row.level == Some(20.)).await;
    let evening = home.until("Evening", |_| true).await;
    home.home.order(&evening.key, &Command::new("on")).await.unwrap();
    home.until("Sofa lamp", |row| row.is_on == Some(true) && row.level == Some(20.)).await;
    // Somebody makes it brighter while it's off, which turns it on.
    home.home.order(&row.key, &Command::new("off")).await.unwrap();
    home.home.order(&row.key, &Command::to("level", 80)).await.unwrap();
    home.until("Sofa lamp", |row| row.is_on == Some(true) && row.level == Some(80.) && row.details.by_hand.is_some())
        .await;
    home.close().await;
}

/// A lamp or a sensor that a plugin brings, as the hub says it.
#[tokio::test(flavor = "multi_thread")]
async fn a_heater_turns_itself_off_without_the_hub() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "Heater"), (8, "Old heater")]);
    home.home.start_rules().unwrap();
    let _plugs =
        [home.add(7, Model::switched("Plug", PLUG).counts_down()), home.add(8, Model::switched("Old plug", PLUG))];
    let heater = home.until("Heater", |row| row.reachable).await;
    home.until("Old heater", |row| row.reachable).await;
    const WARM: &str = r#"import { keep } from "home";
import { heater, oldHeater } from "devices";
keep(heater.isOn, () => true, { failSafe: "off" });
keep(oldHeater.isOn, () => true, { failSafe: "off" });"#;
    home.home.set_rules(vec![rule("warm", &["heater", "oldHeater"], WARM)]).unwrap();
    home.until("Heater", |row| row.is_on == Some(true)).await;
    home.until("Old heater", |row| row.is_on == Some(true)).await;
    let heard = timeout(Duration::from_secs(20), async {
        loop {
            let inside = home.home.look(id(&heater)).unwrap();
            let time = inside.values.iter().find(|value| value.key == "1/6/16385").map(|value| value.value.clone());
            let lines = home.home.rules_now().await.unwrap().lines;
            let problem = lines.iter().find(|line| line.is_problem).map(|line| line.words.clone());
            if let (Some(time), Some(problem)) = (time.filter(|time| time.as_f64() > Some(0.)), problem) {
                return (time, problem);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let wanted = (json!(1_800.), "Old heater can't turn itself off, so it stays on if the hub stops".to_owned());
    assert_eq!(heard.await.unwrap(), wanted);
}

fn guest(id: u128, name: &str, row: serde_json::Value) -> Guest {
    let row = Row { name: name.into(), ..serde_json::from_value(row).unwrap() };
    Guest { id: Uuid::from_u128(id), row, through: "MELCloud".into() }
}

const PUMP: &str = r#"import { celsius, keep, whenever } from "home";
import { heatPump, sofaLamp } from "devices";
keep(sofaLamp.isOn, () => heatPump.temperature() > celsius(25), { label: "The heat pump is hot" });
whenever(sofaLamp.isOn, () => heatPump.targetTemperature.set(celsius(18)));"#;

#[tokio::test(flavor = "multi_thread")]
async fn automations_use_what_plugins_bring() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[]);
    home.home.start_rules().unwrap();
    let pump = |value: f64| {
        let can = json!(["target", "mode"]);
        let row = json!({ "kind": "climate", "state": "heating", "mode": "heat", "is_on": true, "value": value,
            "target": 21.0, "unit": "°C", "can": can, "reachable": true,
            "details": { "modes": ["heat", "off"], "lowest": 10.0, "highest": 30.0 } });
        guest(1, "Heat pump", row)
    };
    let lamp = |is_on: bool| {
        let state = if is_on { "on" } else { "off" };
        guest(
            2,
            "Sofa lamp",
            json!({ "kind": "light", "state": state, "is_on": is_on, "can": ["on", "off"], "reachable": true }),
        )
    };
    let (mut news, mut more) = (home.home.follow().1, home.home.follow().1);
    let mut known = async |is_it: &dyn Fn(&[GuestNow]) -> bool| {
        let next = async {
            loop {
                if let News::Guests { guests } = more.recv().await.unwrap()
                    && is_it(&guests)
                {
                    return guests;
                }
            }
        };
        timeout(Duration::from_secs(10), next).await.expect("nothing is known about them")
    };
    home.home.hear_guests(vec![pump(20.), lamp(false)], true).unwrap();
    let both = known(&|_| true).await;
    assert_eq!(both.iter().map(|one| one.graph.as_deref()).collect::<Vec<_>>(), [Some("value"), Some("is_on")]);
    let in_code = async {
        loop {
            let in_code = home.home.in_code().await.unwrap();
            if in_code.names.len() == 2 {
                return in_code;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let in_code = timeout(Duration::from_secs(10), in_code).await.unwrap();
    assert_eq!(in_code.names[&Uuid::from_u128(1)], "heatPump");
    assert!(in_code.types.contains("export declare const heatPump: "), "{}", in_code.types);
    assert!(home.home.follow().0.is_empty(), "the hub knows them already");
    home.home.set_rules(vec![rule("pump", &["heatPump", "sofaLamp"], PUMP)]).unwrap();

    // What an automation wants goes to the hub, and only the device says that it's so.
    let mut wish = async || {
        let next = async {
            loop {
                if let News::Wish { wish, device, command } = news.recv().await.unwrap() {
                    return (wish, device.as_u128(), command);
                }
            }
        };
        timeout(Duration::from_secs(10), next).await.expect("nobody wants anything")
    };
    let (number, device, command) = wish().await;
    assert_eq!((device, command), (2, Command::new("off")), "a new automation says it once");
    home.home.guest_did(number, None);
    home.home.hear_guests(vec![pump(26.)], false).unwrap();
    let (number, device, command) = wish().await;
    assert_eq!((device, command), (2, Command::new("on")));
    home.home.guest_did(number, None);
    home.home.hear_guests(vec![lamp(true)], false).unwrap();
    let (number, device, command) = wish().await;
    assert_eq!((device, command), (1, Command::to("target", 18)));
    home.home.guest_did(number, Some("MELCloud doesn't answer".into()));
    let inside = async {
        loop {
            let inside = home.home.look(Uuid::from_u128(1)).unwrap();
            if !inside.happened.is_empty() {
                return inside;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let inside = timeout(Duration::from_secs(10), inside).await.unwrap();
    assert_eq!(inside.happened[0].value["Started by"], "Automation pump");
    assert_eq!(inside.happened[0].value["Problem"], "MELCloud doesn't answer");
    assert_eq!((inside.values[0].name.as_str(), &inside.values[0].value), ("Temperature", &json!(26.)));

    // Its history is the same as that of all others.
    let ask = |key: &str| AskGraph {
        key: key.into(),
        from: Timestamp::now() - SignedDuration::from_mins(1),
        to: Timestamp::now(),
        columns: 10,
    };
    let graph = home.home.graph(Uuid::from_u128(1), &ask("value")).unwrap();
    assert_eq!((graph.name.as_str(), graph.unit.as_deref()), ("Temperature", Some("°C")));
    assert_eq!(graph.last.map(|last| last.value), Some(json!(26.)));

    // Somebody turns the lamp off in the hub, and changes their mind.
    let is_by_hand = |wanted: bool| {
        move |guests: &[GuestNow]| guests.iter().any(|one| one.id.as_u128() == 2 && one.by_hand.is_some() == wanted)
    };
    home.home.guest_by_hand(Uuid::from_u128(2), &Command::new("off"));
    home.home.hear_guests(vec![lamp(false)], false).unwrap();
    known(&is_by_hand(true)).await;
    home.home.order(&Guest::key(Uuid::from_u128(2)), &Command::new(AUTOMATIC)).await.unwrap();
    let (number, device, command) = wish().await;
    assert_eq!((device, command), (2, Command::new("on")));
    home.home.guest_did(number, None);
    known(&is_by_hand(false)).await;
    home.home.hear_guests(vec![lamp(true)], false).unwrap();
    let (number, device, _) = wish().await;
    assert_eq!(device, 1, "the lamp is on again");
    home.home.guest_did(number, None);

    // What a change would have done goes by what was recorded.
    let other = rule("pump", &["heatPump", "sofaLamp"], &PUMP.replace("celsius(25)", "celsius(30)"));
    let preview = home.home.preview(vec![other], &["pump".into()], 1).await.unwrap();
    assert_eq!(preview.problems, Vec::<String>::new());
    let of = preview.rows.iter().find(|one| one.key == Guest::key(Uuid::from_u128(2))).unwrap();
    assert!(of.before.iter().any(|step| step.is_on == Some(true)), "{of:?}");
    assert!(of.after.iter().all(|step| step.is_on != Some(true)), "{of:?}");

    // They are known after a restart, and offline until the hub is there.
    home.home.stop_rules();
    home.close().await;
    let home = Home::open(folder.path(), &[]);
    home.home.start_rules().unwrap();
    let inside = home.home.look(Uuid::from_u128(1)).unwrap();
    assert_eq!((inside.contact.state, inside.values[0].value.clone()), (ContactState::Silent, json!(26.)));
    assert_eq!(home.home.in_code().await.unwrap().names[&Uuid::from_u128(1)], "heatPump");
    home.home.hear_guests(vec![pump(20.)], true).unwrap();
    assert!(home.home.look(Uuid::from_u128(2)).is_err(), "it's gone");
}

fn floor_lamp(name: &str, parts: &[&str]) -> Appliance {
    let parts = parts.iter().map(|part| (*part).to_owned()).collect();
    let what = Some("floor_lamp".to_owned());
    Appliance { id: Uuid::from_u128(9), name: name.into(), kind: DeviceKind::Light, what, parts }
}

async fn soon<T>(is_it: impl AsyncFn() -> Option<T>) -> T {
    let wait = async {
        loop {
            if let Some(it) = is_it().await {
                return it;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(20), wait).await.expect("it never happened")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plug_becomes_the_lamp_on_it() {
    const ON: &str = r#"import { keep } from "home";
import { windowPlug } from "devices";
keep(windowPlug.isOn, () => true);"#;
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[(7, "Window plug")]);
    home.home.start_rules().unwrap();
    let pretend = home.add(7, Model::switched("Plug", PLUG));
    let plug = home.until("Window plug", |row| row.reachable).await;
    home.home.set_rules(vec![rule("window", &["windowPlug"], ON)]).unwrap();
    home.until("Window plug", |row| row.is_on == Some(true)).await;
    let told = async || {
        let lines = home.home.rules_now().await.unwrap().lines;
        lines.into_iter().filter(|line| line.command.is_some()).filter_map(|line| line.row).collect::<Vec<_>>()
    };
    assert_eq!(told().await, [plug.key.clone()]);

    // The automation is about the lamp from now on, and nothing is switched because of that.
    home.home.set_appliances(vec![floor_lamp("Floor lamp", &[&plug.key])]).unwrap();
    let lamp = home.until("Floor lamp", |_| true).await;
    assert_eq!((lamp.key.as_str(), lamp.kind), (Appliance::key(Uuid::from_u128(9)).as_str(), DeviceKind::Light));
    assert_eq!((lamp.reachable, lamp.is_on, lamp.can.join(" ")), (true, Some(true), "on off later".into()));
    assert_eq!(lamp.details.made_of, Some(vec![plug.key.clone()]));
    let names = home.home.in_code().await.unwrap().names;
    assert_eq!((names[&id(&lamp)].as_str(), names[&id(&plug)].as_str()), ("windowPlug", "windowPlug2"));
    assert_eq!(told().await, [plug.key.clone()]);
    // Its past is that of the plug.
    let ask = AskGraph {
        key: "is_on".into(),
        from: Timestamp::now() - SignedDuration::from_mins(2),
        to: Timestamp::now(),
        columns: 10,
    };
    soon(async || {
        let values = home.home.graph(id(&lamp), &ask).unwrap().moments;
        let mut values: Vec<_> = values.iter().map(|moment| moment.value.clone()).collect();
        values.dedup();
        values.ends_with(&[json!(false), json!(true)]).then_some(())
    })
    .await;

    // Somebody turns the lamp off in the app, and later at the plug.
    home.home.order(&lamp.key, &Command::new("off")).await.unwrap();
    home.until("Window plug", |row| row.is_on == Some(false)).await;
    home.until("Floor lamp", |row| row.is_on == Some(false) && row.details.by_hand.is_some()).await;
    home.home.order(&lamp.key, &Command::new(AUTOMATIC)).await.unwrap();
    home.until("Floor lamp", |row| row.is_on == Some(true) && row.details.by_hand.is_none()).await;
    assert_eq!(told().await, [plug.key.clone(), lamp.key.clone()], "people read about the lamp");
    let inside = home.home.look(id(&lamp)).unwrap();
    let started: Vec<_> = inside.happened.iter().map(|one| one.value["Started by"].as_str().unwrap()).collect();
    assert_eq!(started, ["Automation window", "App", "App"]);
    assert_eq!(inside.contact.way[0].value, "Window plug");
    let refused = home.home.order(&lamp.key, &Command::to("level", 20)).await.unwrap_err();
    assert_eq!(refused.to_string(), "Floor lamp can't do this");
    let other = rule("window", &["windowPlug"], &ON.replace("true", "false"));
    let preview = home.home.preview(vec![other], &["window".into()], 1).await.unwrap();
    assert_eq!(preview.rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["Floor lamp"]);

    // It's there after a restart, and the same.
    home.home.stop_rules();
    home.close().await;
    drop(pretend);
    let home = Home::open(folder.path(), &[]);
    home.home.start_rules().unwrap();
    let again = home.until("Floor lamp", |_| true).await;
    assert_eq!((again.reachable, again.is_on, &again.details.made_of), (false, Some(true), &lamp.details.made_of));
    assert_eq!(home.home.in_code().await.unwrap().names[&id(&lamp)], "windowPlug");
    let inside = home.home.look(id(&lamp)).unwrap();
    assert_eq!(inside.contact.problem.as_deref(), Some("Window plug can't be reached"));

    // Without the lamp, the automation is about the plug again.
    home.home.hear_guests(Vec::new(), true).unwrap();
    assert!(home.home.look(id(&lamp)).is_ok(), "it isn't a guest");
    home.home.set_appliances(Vec::new()).unwrap();
    assert!(home.home.look(id(&lamp)).is_err());
    assert_eq!(home.home.in_code().await.unwrap().names[&id(&plug)], "windowPlug");
    home.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn smart_bulbs_behind_a_plug_are_one_lamp() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::open(folder.path(), &[]);
    home.home.start_rules().unwrap();
    let one = |id: u128, kind: &str, is_on: bool, reachable: bool, level: Option<f64>| {
        let can = if level.is_some() { vec!["on", "off", "level"] } else { vec!["on", "off"] };
        let row = json!({ "kind": kind, "is_on": is_on, "level": level, "can": can, "reachable": reachable });
        guest(id, &format!("{kind} {id}"), row)
    };
    let guests = |is_on: bool, starts: bool| {
        let bulb = |id| one(id, "light", is_on && starts, is_on && starts, Some(50.));
        vec![one(1, "switch", is_on, true, None), bulb(2), bulb(3)]
    };
    let mut news = home.home.follow().1;
    home.home.hear_guests(guests(false, false), true).unwrap();
    let keys = [1, 2, 3].map(|id| Guest::key(Uuid::from_u128(id)));
    home.home.set_appliances(vec![floor_lamp("Floor lamp", &keys.each_ref().map(String::as_str))]).unwrap();
    let lamp = home.until("Floor lamp", |_| true).await;
    assert_eq!((lamp.reachable, lamp.is_on, lamp.level), (true, Some(false), Some(50.)), "it's off, and not offline");

    let mut wish = async || {
        let next = async {
            loop {
                if let News::Wish { wish, device, command } = news.recv().await.unwrap() {
                    return (wish, device.as_u128(), command);
                }
            }
        };
        timeout(Duration::from_secs(10), next).await.expect("nobody wants anything")
    };
    // The plug first, and the bulbs once they are there.
    let (own, key) = (home.home.clone(), lamp.key.clone());
    let done =
        tokio::spawn(
            async move { own.order(&key, &Command::to("level", 30)).await.map_err(|error| error.to_string()) },
        );
    let (number, device, command) = wish().await;
    assert_eq!((device, command), (1, Command::new("on")));
    home.home.hear_guests(guests(true, false), true).unwrap();
    home.home.guest_did(number, None);
    done.await.unwrap().unwrap();
    home.home.hear_guests(guests(true, true), true).unwrap();
    let mut wanted = [wish().await, wish().await];
    wanted.sort_by_key(|(_, device, _)| *device);
    let wanted = wanted.map(|(number, device, command)| {
        home.home.guest_did(number, None);
        (device, command)
    });
    assert_eq!(wanted, [(2, Command::to("level", 30)), (3, Command::to("level", 30))]);
    home.until("Floor lamp", |row| row.reachable && row.is_on == Some(true)).await;

    // The bulbs go off one after the other, and the lamp once.
    let bulbs = |upper: bool, lower: bool| {
        let bulb = |id, is_on, level| one(id, "light", is_on, true, Some(level));
        home.home
            .hear_guests(vec![one(1, "switch", true, true, None), bulb(2, upper, 20.), bulb(3, lower, 80.)], true)
            .unwrap();
    };
    bulbs(true, true);
    home.until("Floor lamp", |row| row.level == Some(50.)).await;
    let (own, key) = (home.home.clone(), lamp.key.clone());
    let done =
        tokio::spawn(async move { own.order(&key, &Command::new("off")).await.map_err(|error| error.to_string()) });
    let wanted = [wish().await, wish().await];
    bulbs(false, true);
    assert!(
        home.home.follow().0.iter().any(|row| row.key == lamp.key && row.is_on == Some(true) && row.level == Some(50.))
    );
    bulbs(false, false);
    assert!(
        home.home
            .follow()
            .0
            .iter()
            .any(|row| row.key == lamp.key && row.is_on == Some(false) && row.level == Some(50.))
    );
    wanted.into_iter().for_each(|(number, ..)| home.home.guest_did(number, None));
    done.await.unwrap().unwrap();

    // When the hub is gone, so is what it reaches, and the lamp with it. And with nothing in it, nothing works it.
    home.home.hear_guests(Vec::new(), true).unwrap();
    home.until("Floor lamp", |row| !row.reachable && row.can.is_empty()).await;
    let refused = home.home.order(&lamp.key, &Command::new("on")).await.unwrap_err();
    assert_eq!(refused.to_string(), "Floor lamp isn't controlled by any device");
    home.close().await;
}
