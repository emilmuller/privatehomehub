//! A controller with devices that only exist in memory. They speak real Matter.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use hub_matter::{
    Attribute, Controller, Heard, Keys, MatterError, Memory, Pace, Said, State, Value, Versions, Where,
    pretend::{Fault, Model, Network, Pretend},
};
use tokio::{
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
    time::{Instant, sleep, timeout},
};

const PLUG: u16 = 0x010A;
const ON_OFF: u32 = 6;
const IS_ON: Attribute = Attribute { endpoint: 1, cluster: ON_OFF, attribute: 0 };

struct House {
    network: Network,
    keys: Keys,
    controller: Controller,
    heard: UnboundedReceiver<Heard>,
}

fn house() -> House {
    let _ = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).try_init();
    let (network, wire) = Network::new();
    let keys = Keys::new().unwrap();
    let (say, heard) = unbounded_channel();
    let controller = Controller::start(&keys, wire, say).unwrap();
    House { network, keys, controller, heard }
}

/// Which device has just connected.
fn is_connected(heard: &Heard) -> Option<u64> {
    match heard {
        Heard::Contact { node, contact } if contact.state == State::Connected => Some(*node),
        _ => None,
    }
}

impl House {
    fn add(&self, node: u64, model: Model) -> Pretend {
        let device = Pretend::start(&self.network, &self.keys, node, model).unwrap();
        self.controller.follow(node);
        self.controller.place(node, Some(device.place));
        device
    }

    /// Waits until something comes that is wanted.
    async fn until<T>(&mut self, mut wanted: impl FnMut(&Heard) -> Option<T>) -> T {
        let wait = async {
            loop {
                let heard = self.heard.recv().await.unwrap();
                if let Some(found) = wanted(&heard) {
                    return found;
                }
            }
        };
        timeout(Duration::from_secs(60), wait).await.expect("nothing came")
    }

    async fn until_connected(&mut self, node: u64) {
        self.until_state(node, State::Connected).await;
    }

    async fn until_state(&mut self, node: u64, state: State) {
        self.until(|heard| {
            matches!(heard, Heard::Contact { node: from, contact } if *from == node && contact.state == state)
                .then_some(())
        })
        .await;
    }

    async fn until_on(&mut self, node: u64, is_on: bool) {
        self.until(|heard| match heard {
            Heard::Said { node: from, said, .. } if *from == node => {
                said.iter().any(|said| said.attribute == IS_ON && said.value == Value::Bool(is_on)).then_some(())
            }
            _ => None,
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hears_and_switches_a_plug() {
    let mut house = house();
    let plug = house.add(7, Model::switched("Plug", PLUG));

    let everything = house.until(|heard| match heard {
        Heard::Said { node: 7, said, is_all: true, .. } => Some(said.clone()),
        _ => None,
    });
    let everything = everything.await;
    assert!(everything.iter().any(|said| said.attribute == IS_ON && said.value == Value::Bool(false)));
    assert!(everything.iter().any(|said| said.value == Value::Text("Plug".into())));
    house.until_connected(7).await;

    // Its own answer comes first, and the new value by itself.
    let answer = house.controller.command((7, 1, ON_OFF, 1), Value::NOTHING, false).await;
    assert_eq!(answer, Ok(Value::NOTHING));
    house.until_on(7, true).await;

    // Somebody presses the button on the plug.
    plug.set(1, ON_OFF, 0, false.into());
    house.until_on(7, false).await;
    assert_eq!(house.controller.read(7, vec![IS_ON.into()]).await.unwrap()[0].value, Value::Bool(false));

    // It can't do this, and says so.
    let refused = house.controller.command((7, 1, ON_OFF, 9), Value::NOTHING, false).await;
    assert!(matches!(refused, Err(MatterError::Refused(status)) if status.code == 0x81), "{refused:?}");
    let missing = Attribute { attribute: 77, ..IS_ON };
    let refused = house.controller.read(7, vec![missing.into()]).await;
    assert!(matches!(refused, Err(MatterError::Refused(status)) if status.code == 0x86), "{refused:?}");

    let label = Attribute { endpoint: 0, cluster: 0x28, attribute: 5 };
    house.controller.write(7, vec![(label, "Heater".into())]).await.unwrap();
    assert_eq!(house.controller.read(7, vec![label.into()]).await.unwrap()[0].value, Value::Text("Heater".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn hears_what_happens_once() {
    let mut house = house();
    let button = house.add(3, {
        let mut model = Model::new("Button", &[(1, 0x0F)]);
        model.values.set(1, 0x3b, 0, Value::Uint(2));
        model
    });
    house.until_connected(3).await;
    for position in 1..=3 {
        button.happen(1, 0x3b, 1, Value::Struct(vec![(0, Value::Uint(position))]));
    }
    let mut presses = Vec::new();
    while presses.len() < 3 {
        let more = house.until(|heard| match heard {
            Heard::Happened { node: 3, happened } => Some(happened.clone()),
            _ => None,
        });
        presses.extend(more.await.into_iter().filter(|event| event.cluster == 0x3b));
    }
    let positions: Vec<_> = presses.iter().map(|press| press.fields.field(0).and_then(Value::as_int)).collect();
    assert_eq!(positions, [Some(1), Some(2), Some(3)]);
    assert!(presses.is_sorted_by_key(|press| press.number));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_list_comes_in_pieces() {
    let mut house = house();
    let long: Vec<Value> = (0..200).map(|number| Value::Text(format!("Number {number} in a very long list"))).collect();
    let _list = house.add(9, {
        let mut model = Model::new("List", &[(1, PLUG)]);
        model.values.set(1, 0x99, 0, Value::List(long.clone()));
        model
    });
    let list = house.until(|heard| match heard {
        Heard::Said { node: 9, said, .. } => said.iter().find(|said| said.attribute.cluster == 0x99).cloned(),
        _ => None,
    });
    assert_eq!(list.await.value, Value::List(long));
}

/// The one that is broken must not cost the others anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_device_holds_up_nobody() {
    let mut house = house();
    let broken = house.add(1, Model::switched("Broken", PLUG));
    broken.fault(Fault::Silent);
    let slow = house.add(2, Model::switched("Slow", PLUG));
    slow.fault(Fault::Slow(Duration::from_millis(400)));
    let _well = house.add(4, Model::switched("Well", PLUG));
    house.until_connected(4).await;

    let waits = house.controller.command((1, 1, ON_OFF, 1), Value::NOTHING, false);
    let quick = async {
        let began = Instant::now();
        for command in [1, 0, 1, 0] {
            house.controller.command((4, 1, ON_OFF, command), Value::NOTHING, false).await.unwrap();
        }
        began.elapsed()
    };
    let (failed, took) = tokio::join!(waits, quick);
    assert_eq!(failed, Err(MatterError::Silent));
    assert!(took < Duration::from_secs(1), "{took:?}");

    // It gets power again and says where it is, as a device does.
    broken.fault(Fault::None);
    house.controller.place(1, Some(broken.place));
    house.until_connected(1).await;
    house.controller.command((1, 1, ON_OFF, 1), Value::NOTHING, false).await.unwrap();
}

/// Messages to a device that sleeps are repeated only after a long time, and the first ones may have been lost.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_says_that_it_is_there_is_connected_at_once() {
    let mut house = house();
    let mut sleepers = Vec::new();
    for (node, fault) in [(5, Fault::Silent), (6, Fault::Mute)] {
        let mut model = Model::switched("Sleeper", PLUG);
        model.pace = Pace { idle: Some(20_000), ..Pace::default() };
        let device = Pretend::start(&house.network, &house.keys, node, model).unwrap();
        device.fault(fault);
        house.controller.follow(node);
        house.controller.place(node, Some(device.place));
        sleepers.push(device);
    }
    sleep(Duration::from_secs(1)).await;
    let began = Instant::now();
    for device in &sleepers {
        device.fault(Fault::None);
        house.controller.place(device.node, Some(device.place));
    }
    let mut connected = BTreeSet::new();
    while connected.len() < 2 {
        connected.insert(house.until(is_connected).await);
    }
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

/// Somebody turns a lamp off and on again with the switch on the wall.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_was_without_power_for_a_moment_is_connected_again() {
    let mut house = house();
    let _lamp = house.add(8, Model::switched("Lamp", PLUG));
    house.until_connected(8).await;
    sleep(Duration::from_secs(3)).await;

    let began = Instant::now();
    let lamp = Pretend::start(&house.network, &house.keys, 8, Model::switched("Lamp", PLUG)).unwrap();
    house.controller.place(8, Some(lamp.place));
    house.until_connected(8).await;
    assert!(began.elapsed() < Duration::from_secs(15), "{:?}", began.elapsed());
    lamp.set(1, ON_OFF, 0, true.into());
    house.until_on(8, true).await;
}

/// Several people and automations may be talking to a device when it turns out that it has forgotten them. Whoever notices
/// that late doesn't end what the others have begun anew.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_connection_is_not_ended_by_whoever_used_the_old_one() {
    let mut house = house();
    let _before = house.add(8, Model::switched("Lamp", PLUG));
    house.until_connected(8).await;
    sleep(Duration::from_secs(3)).await;

    // It was without power for a moment, and nobody knows that yet.
    let lamp = Pretend::start(&house.network, &house.keys, 8, Model::switched("Lamp", PLUG)).unwrap();
    lamp.fault(Fault::Slow(Duration::from_millis(50)));
    let is_on = || house.controller.read(8, vec![IS_ON.into()]);
    timeout(Duration::from_secs(20), async { while is_on().await.is_err() {} }).await.expect("it's never there again");
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(2) {
        let (one, other) = tokio::join!(is_on(), is_on());
        assert!(one.is_ok() && other.is_ok(), "{one:?}, {other:?} after {:?}", began.elapsed());
    }
}

/// What a device says when it's asked for everything, and what to keep with it.
fn is_everything(heard: &Heard) -> Option<(Vec<Said>, Versions)> {
    match heard {
        Heard::Said { said, is_all: true, versions, .. } => Some((said.clone(), (**versions).clone())),
        _ => None,
    }
}

/// It takes long to receive everything over a radio network, and most of it is always the same.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_break_only_what_has_changed_comes_again() {
    let mut house = house();
    let mut model = Model::lamp("Lamp");
    // The voltage of a battery changes without a word.
    model.values.set(0, 0x2F, 11, Value::Uint(3000));
    let lamp = house.add(7, model);
    let (everything, _) = house.until(is_everything).await;
    house.until_connected(7).await;
    lamp.set(1, 8, 0, Value::Uint(20));
    house.until(|heard| matches!(heard, Heard::Said { is_all: false, .. }).then_some(())).await;

    lamp.fault(Fault::Silent);
    house.controller.command((7, 1, ON_OFF, 1), Value::NOTHING, false).await.unwrap_err();
    lamp.set(1, ON_OFF, 0, false.into());
    lamp.fault(Fault::None);
    house.controller.place(7, Some(lamp.place));
    let (again, versions) = house.until(is_everything).await;
    let clusters = |said: &[Said]| -> BTreeSet<_> { said.iter().map(|said| said.attribute.cluster).collect() };
    assert!(again.iter().any(|said| said.attribute == IS_ON && said.value == Value::Bool(false)));
    // It can't be known whether the lamp has said everything that is new about its brightness.
    assert_eq!(clusters(&again), [0x2F, ON_OFF, 8].into(), "of {:?}", clusters(&everything));

    // The same after a restart of the home, with what it has kept.
    let begin = async |known: Versions| {
        let (say, heard) = unbounded_channel();
        let controller = Controller::start(&house.keys, house.network.connect(), say).unwrap();
        controller.follow_on(7, None, known);
        controller.place(7, Some(lamp.place));
        let mut house = House { network: house.network.clone(), keys: house.keys.clone(), controller, heard };
        house.until(is_everything).await
    };
    let (after_a_restart, same) = begin(versions.clone()).await;
    assert_eq!((clusters(&after_a_restart), &same), ([0x2F].into(), &versions));
    assert_eq!(clusters(&begin(Versions::default()).await.0), clusters(&everything));
}

/// The question gets long when much is known. If that is too much for a device, it still has to be connected.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_cannot_take_a_long_question_says_everything() {
    let mut house = house();
    let strip = house.add(7, power_strip());
    let (everything, versions) = house.until(is_everything).await;
    for (fault, is_told_again) in [(Fault::None, false), (Fault::LosesLong(800), true)] {
        strip.fault(fault);
        let (say, heard) = unbounded_channel();
        let controller = Controller::start(&house.keys, house.network.connect(), say).unwrap();
        controller.follow_on(7, None, versions.clone());
        controller.place(7, Some(strip.place));
        let mut house = House { network: house.network.clone(), keys: house.keys.clone(), controller, heard };
        let (said, _) = house.until(is_everything).await;
        assert_eq!(said.len() == everything.len(), is_told_again, "{} of {}", said.len(), everything.len());
    }
}

/// It has so many values that they don't fit into a few messages.
fn power_strip() -> Model {
    let plugs: Vec<_> = (1..60).map(|plug| (plug, PLUG)).collect();
    Model::new("Power strip", &plugs)
}

/// Radio waves come and go. Wherever that interrupts a device, it doesn't take minutes until somebody asks again.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_stops_in_the_middle_is_connected_soon() {
    let mut house = house();
    let began = Instant::now();
    let nodes = 5..13;
    let all = nodes.clone().map(|node| {
        let mut model = power_strip();
        // Some have a battery.
        if node % 2 == 0 {
            model.pace = Pace { idle: Some(3000), active: Some(1000), awake: Some(4000) };
        }
        let device = Pretend::start(&house.network, &house.keys, node, model).unwrap();
        // First while both prove who they are, later while the device says everything.
        device.fault(Fault::Pauses(u32::try_from(node - 4).unwrap() * 2, Duration::from_secs(20)));
        house.controller.follow(node);
        house.controller.place(node, Some(device.place));
        device
    });
    let _all: Vec<Pretend> = all.collect();
    let mut missing: BTreeSet<u64> = nodes.collect();
    while !missing.is_empty() {
        let node = house.until(is_connected).await;
        println!("{node} after {:?}", began.elapsed());
        missing.remove(&node);
    }
    assert!(began.elapsed() < Duration::from_secs(40), "{:?}", began.elapsed());
}

/// It confirms the request, and then its answer doesn't arrive however often it sends it. One that sleeps for long may take
/// minutes to hear a request, but nobody has to wait that long for its answer.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_got_lost_is_asked_for_again() {
    let mut house = house();
    let mut model = Model::switched("Sensor", PLUG);
    model.pace = Pace { idle: Some(15_000), active: Some(300), awake: Some(4000) };
    model.thinks = Duration::from_millis(500);
    let sensor = Pretend::start(&house.network, &house.keys, 5, model).unwrap();
    // Its certificate has to arrive, and then the answer with all its retries is lost.
    sensor.fault(Fault::Swallows { after: 1, lost: 6 });
    let began = Instant::now();
    house.controller.follow(5);
    house.controller.place(5, Some(sensor.place));
    house.until_connected(5).await;
    assert!((15..45).contains(&began.elapsed().as_secs()), "{:?}", began.elapsed());
}

/// Whether a silent device has no power or has stopped working makes a difference for whoever has to go there.
#[tokio::test(flavor = "multi_thread")]
async fn one_without_power_is_told_from_one_that_is_stuck() {
    let mut house = house();
    let (gone, stuck) = (house.add(5, Model::switched("Gone", PLUG)), house.add(6, Model::switched("Stuck", PLUG)));
    gone.fault(Fault::Silent);
    stuck.fault(Fault::Stuck);
    let mut found = BTreeMap::new();
    while found.len() < 2 {
        let (node, is_there) = house
            .until(|heard| match heard {
                Heard::Contact { node, contact } => Some((*node, contact.is_there?)),
                _ => None,
            })
            .await;
        found.insert(node, is_there);
    }
    assert_eq!(found, BTreeMap::from([(5, false), (6, true)]));
    stuck.fault(Fault::None);
    let contact = house
        .until(|heard| match heard {
            Heard::Contact { node: 6, contact } if contact.state == State::Connected => Some(contact.clone()),
            _ => None,
        })
        .await;
    assert_eq!(contact.is_there, None);
}

/// Such as one that a border router used to reach, which is gone.
#[tokio::test(flavor = "multi_thread")]
async fn another_way_is_tried_when_one_does_not_work() {
    let mut house = house();
    let lamp = Pretend::start(&house.network, &house.keys, 5, Model::switched("Lamp", PLUG)).unwrap();
    let mut nowhere = lamp.place;
    nowhere.address.set_port(9);
    house.controller.place(5, [nowhere, lamp.place]);
    house.controller.follow(5);
    house.until_connected(5).await;
    house.controller.command((5, 1, ON_OFF, 1), Value::NOTHING, false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_connection_still_works() {
    let mut house = house();
    let far = house.add(5, Model::switched("Far away", PLUG));
    far.fault(Fault::Loses(15));
    house.until_connected(5).await;
    for command in [1, 0, 1] {
        house.controller.command((5, 1, ON_OFF, command), Value::NOTHING, false).await.unwrap();
    }
    house.until_on(5, true).await;
}

/// Everything has to be the same when it is sent again, also what is secret in it.
#[tokio::test(flavor = "multi_thread")]
async fn everything_can_be_sent_twice() {
    let mut house = house();
    let far = house.add(5, Model::switched("Far away", PLUG));
    far.fault(Fault::LosesEachOnce);
    let failed = house.until(|heard| match heard {
        Heard::Contact { contact, .. } if contact.failed > 0 => Some(contact.problem.clone()),
        Heard::Contact { contact, .. } if contact.state == State::Connected => Some(None),
        _ => None,
    });
    assert_eq!(failed.await, None);
}

/// After a restart, nobody has to prove again who they are. That would take long messages, which get lost easily.
#[tokio::test(flavor = "multi_thread")]
async fn devices_are_remembered_over_a_restart() {
    let (network, _) = Network::new();
    let keys = Keys::new().unwrap();
    let lamp = Pretend::start(&network, &keys, 8, Model::switched("Lamp", PLUG)).unwrap();
    let begin = async |known: &[u8]| {
        let ((say, heard), (keep, mut kept)) = (unbounded_channel(), unbounded_channel());
        let keep = Box::new(move |new| drop(keep.send(new)));
        let memory = Memory { known: known.to_vec().into(), keep, ..Memory::default() };
        let controller = Controller::start_with(&keys, network.connect(), say, memory).unwrap();
        let mut house = House { network: network.clone(), keys: keys.clone(), controller, heard };
        house.controller.follow(8);
        house.controller.place(8, Some(lamp.place));
        house.until_connected(8).await;
        kept.recv().await.unwrap()
    };
    // What both have agreed on stays the same, and only its number is another one each time.
    let are_the_same =
        |one: &[u8], other: &[u8]| one.windows(32).any(|part| other.windows(32).any(|same| same == part));

    let first = begin(&[]).await;
    let second = begin(&first).await;
    assert!(*first != *second && are_the_same(&first, &second));
    let third = begin(&second).await;
    assert!(are_the_same(&first, &third));
    // The device knows nothing of what is remembered here, or this can't be read.
    for known in [&first[..], &[3, 1, 2, 3, 200]] {
        assert!(!are_the_same(&first, &begin(known).await));
    }
}

/// An update of the home takes a moment, and no device notices it. What one says meanwhile, it says again to the next start.
#[tokio::test(flavor = "multi_thread")]
async fn connections_go_on_after_a_restart() {
    let mut house = house();
    let lamp = house.add(8, Model::switched("Lamp", PLUG));
    house.until_connected(8).await;
    let gone = house.add(9, Model::switched("Gone", PLUG));
    house.until_connected(9).await;
    let connections = house.controller.rest().await;
    assert!(!connections.is_empty());
    assert_eq!(house.controller.read(8, vec![IS_ON.into()]).await, Err(MatterError::Closed));
    gone.fault(Fault::Silent);
    lamp.set(1, ON_OFF, 0, Value::Bool(true));

    let again = |connections| {
        let (say, heard) = unbounded_channel();
        let memory = Memory { connections, ..Memory::default() };
        let controller = Controller::start_with(&house.keys, house.network.connect(), say, memory).unwrap();
        House { network: house.network.clone(), keys: house.keys.clone(), controller, heard }
    };
    let mut next = again(connections.clone());
    for (node, place) in [(8, lamp.place), (9, gone.place)] {
        next.controller.follow(node);
        next.controller.place(node, Some(place));
    }
    let states = next.until(|heard| match heard {
        Heard::Contact { node: 8, contact } => Some(contact.state),
        _ => None,
    });
    assert_eq!(states.await, State::Connected, "it was never gone");
    next.until_on(8, true).await;
    next.controller.command((8, 1, ON_OFF, 0), Value::NOTHING, false).await.unwrap();
    next.until_on(8, false).await;
    next.until_state(9, State::Silent).await;

    // Once more, because a hub that goes back to the last version starts twice.
    let connections = next.controller.rest().await;
    let mut last = again(connections);
    last.controller.follow(8);
    last.controller.place(8, Some(lamp.place));
    last.until_connected(8).await;
    last.controller.command((8, 1, ON_OFF, 1), Value::NOTHING, false).await.unwrap();
    last.until_on(8, true).await;
}

/// Right after a restart, all devices speak at once, and some of it gets lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_after_a_restart_is_no_break() {
    let mut house = house();
    let lamp = house.add(8, Model::switched("Lamp", PLUG));
    house.until_connected(8).await;
    let connections = house.controller.rest().await;
    lamp.set(1, ON_OFF, 0, Value::Bool(true));
    lamp.fault(Fault::Swallows { after: 0, lost: 6 });
    let (say, heard) = unbounded_channel();
    let memory = Memory { connections, ..Memory::default() };
    house.controller = Controller::start_with(&house.keys, house.network.connect(), say, memory).unwrap();
    house.heard = heard;
    house.controller.follow(8);
    house.controller.place(8, Some(lamp.place));
    let mut states = Vec::new();
    let is_on = house.until(|heard| match heard {
        Heard::Contact { contact, .. } => {
            states.push(contact.state);
            None
        }
        Heard::Said { said, .. } => said.iter().find(|one| one.attribute == IS_ON).map(|one| one.value.clone()),
        Heard::Happened { .. } => None,
    });
    assert_eq!(is_on.await, Value::Bool(true));
    assert!(states.iter().all(|state| *state == State::Connected), "{states:?}");
}

/// A question that gets lost is no reason to begin anew with a device that says other things meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_speaks_stays_connected_when_it_misses_a_question() {
    let mut house = house();
    let lamp = house.add(8, Model::switched("Lamp", PLUG));
    house.until_connected(8).await;
    lamp.fault(Fault::LosesLong(150));
    let (controller, long) = (house.controller.clone(), vec![IS_ON.into(); 40]);
    let question = tokio::spawn(async move { controller.read(8, long).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    lamp.set(1, ON_OFF, 0, Value::Bool(true));
    house.until_on(8, true).await;
    assert_eq!(question.await.unwrap(), Err(MatterError::Silent));
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(heard) = house.heard.try_recv() {
        assert!(!matches!(heard, Heard::Contact { .. }), "{heard:?}");
    }
    lamp.set(1, ON_OFF, 0, Value::Bool(false));
    house.until_on(8, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_knows_where_it_is() {
    let house = house();
    let everything = vec![Where::default()];
    assert_eq!(house.controller.read(8, everything).await, Err(MatterError::NotFound));
}

/// A device of the neighbors, or one that was reset.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_of_another_home_is_not_ours() {
    let house = house();
    let theirs = Pretend::start(&house.network, &Keys::new().unwrap(), 6, Model::switched("Theirs", PLUG)).unwrap();
    house.controller.place(6, Some(theirs.place));
    assert_eq!(house.controller.read(6, vec![IS_ON.into()]).await, Err(MatterError::NotOurs));
}
