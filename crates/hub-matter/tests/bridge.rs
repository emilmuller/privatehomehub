//! Other apps use what is in the hub. The hub's own controller is the other app here, so it goes both ways over Matter.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use futures::FutureExt;
use hub_matter::{
    Attribute, Code, Controller, Heard, Keys, Networks, New, Pace, Place, Said, Value, Way,
    bridge::{About, Bridge, Bridged, FIRST, Finds, Kept, Now, Wants, Wish},
    pretend::Network,
};
use parking_lot::Mutex;
use tokio::{
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
    time::timeout,
};

/// What the lamp does after a power cut, which an app can set.
const STARTS: u32 = 0x4003;
const WITHIN: Duration = Duration::from_secs(30);
const PORT: u16 = 5540;

fn lamp(endpoint: u16, is_on: bool) -> Bridged {
    Bridged {
        endpoint,
        types: vec![(0x100, 3)],
        values: vec![
            (6, 0, is_on.into()),
            (6, STARTS, Value::Uint(0)),
            (6, 0xFFFD, Value::Uint(6)),
            (0x39, 5, "Lamp".into()),
        ],
        commands: vec![(6, 0), (6, 1), (6, 2)],
        settings: vec![(6, STARTS)],
    }
}

fn place() -> Place {
    Place { address: ([10, 0, 9, 9], PORT).into(), pace: Pace::default() }
}

/// Starts the hub as a device with what it has kept, and says what it keeps from then on and what somebody wants of it.
fn start(network: &Network, kept: Kept) -> (Bridge, Arc<Mutex<Kept>>, UnboundedReceiver<Wish>) {
    let [name, maker, version, serial] = ["Hub", "Somebody", "1.0", "12345"].map(str::to_owned);
    let (wishes, wanted) = unbounded_channel();
    let keeps = Arc::new(Mutex::new(kept.clone()));
    let keep = { let keeps = keeps.clone(); move |kept: &Kept| *keeps.lock() = kept.clone() };
    let about = About { name, maker, version, serial };
    let bridge = Bridge::start(about, kept, keep, PORT, network.at(place().address), finds(), wishes).unwrap();
    (bridge, keeps, wanted)
}

/// The app is always at the same place.
fn finds() -> Finds {
    Box::new(|_| async { Some(SocketAddr::from(([10, 0, 0, 1], PORT))) }.boxed())
}

async fn until(bridge: &Bridge, is_so: impl Fn(&Now) -> bool) -> Now {
    timeout(WITHIN, bridge.now().wait_for(is_so)).await.expect("it takes too long").unwrap().clone()
}

/// Until the app hears that this value is so.
async fn hears(heard: &mut UnboundedReceiver<Heard>, [endpoint, cluster, attribute]: [u32; 3], wanted: Value) {
    let at = Attribute { endpoint: endpoint as u16, cluster, attribute };
    let next = async {
        loop {
            if let Heard::Said { said, .. } = heard.recv().await.unwrap()
                && said.contains(&Said { attribute: at, value: wanted.clone() })
            {
                return;
            }
        }
    };
    timeout(WITHIN, next).await.expect("it takes too long")
}

#[tokio::test(flavor = "multi_thread")]
async fn another_app_uses_what_is_in_the_hub() {
    let _ = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).try_init();
    let (network, wire) = Network::new();
    let (say, mut heard) = unbounded_channel();
    let app = Controller::start(&Keys::new().unwrap(), wire, say).unwrap();
    let (bridge, kept, mut wanted) = start(&network, Kept::default());
    bridge.show(vec![lamp(FIRST, false)]);
    let new = |code: &str| New {
        node: 5,
        code: Code::read(code).unwrap(),
        way: Way::Network(place()),
        networks: Networks::default(),
    };

    // Nobody can add it before somebody at home says so, and then others find it.
    assert_eq!(*bridge.now().borrow(), Now::default());
    let code = bridge.invite();
    let now = until(&bridge, |now| now.is_open).await;
    let service = &now.services[0];
    assert_eq!((&*service.kind, now.apps.len()), ("_matterc._udp", 0));
    assert!(service.details.iter().any(|(name, value)| name == "DN" && value == "Hub"), "{service:?}");
    let appears = async {
        until(&bridge, |now| now.apps.len() == 1).await;
        app.place(5, Some(place()));
    };
    let (added, ()) = tokio::join!(timeout(WITHIN, app.add(new(&code.digits), unbounded_channel().0)), appears);
    added.unwrap().unwrap();
    let now = until(&bridge, |now| !now.is_open).await;
    assert_eq!((now.services.len(), &*now.services[0].kind), (1, "_matter._tcp"));
    let number = now.apps[0].number;

    app.follow(5);
    let (lamp_is, next_is) = ([FIRST.into(), 6, 0], [u32::from(FIRST) + 1, 6, 0]);
    hears(&mut heard, lamp_is, false.into()).await;
    app.command((5, FIRST, 6, 1), Value::NOTHING, false).await.unwrap();
    let wish = Wish { app: number, endpoint: FIRST, cluster: 6, wants: Wants::Command(1, Value::NOTHING) };
    assert_eq!(wanted.recv().await, Some(wish));
    bridge.show(vec![lamp(FIRST, true)]);
    hears(&mut heard, lamp_is, true.into()).await;

    // Only what the hub allows can be changed.
    let name = Attribute { endpoint: FIRST, cluster: 0x39, attribute: 5 };
    assert!(app.write(5, vec![(name, "Mine".into())]).await.is_err());

    // What it has set doesn't jump back while the device still has the old value, but it does when that stays so.
    let starts = Attribute { endpoint: FIRST, cluster: 6, attribute: STARTS };
    let is = |value: u64| Said { attribute: starts, value: Value::Uint(value) };
    app.write(5, vec![(starts, Value::Uint(1))]).await.unwrap();
    let wish = Wish { app: number, endpoint: FIRST, cluster: 6, wants: Wants::Setting(STARTS, Value::Uint(1)) };
    assert_eq!(wanted.recv().await, Some(wish));
    bridge.show(vec![lamp(FIRST, false)]);
    let is_off = Said { attribute: Attribute { attribute: 0, ..starts }, value: false.into() };
    loop {
        let Ok(Some(Heard::Said { said, .. })) = timeout(WITHIN, heard.recv()).await else { panic!("nothing came") };
        assert!(!said.contains(&is(0)), "it jumps back");
        if said.contains(&is_off) {
            break;
        }
    }
    bridge.refuse(FIRST);
    hears(&mut heard, [FIRST.into(), 6, STARTS], Value::Uint(0)).await;

    // A new device shows up at once, and one that isn't shown any more is gone.
    bridge.show(vec![lamp(FIRST + 1, true)]);
    hears(&mut heard, [1, 0x1D, 3], Value::List(vec![Value::Uint((FIRST + 1).into())])).await;
    assert!(app.command((5, FIRST, 6, 1), Value::NOTHING, false).await.is_err());

    // After a restart it is the same device for the app.
    drop(bridge);
    let (bridge, kept, _wanted) = start(&network, { let kept = kept.lock(); kept.clone() });
    bridge.show(vec![lamp(FIRST + 1, false)]);
    assert_eq!(until(&bridge, |now| !now.apps.is_empty()).await.apps.len(), 1);
    hears(&mut heard, next_is, false.into()).await;

    bridge.remove(number);
    assert!(until(&bridge, |now| now.apps.is_empty()).await.services.is_empty());
    assert!(app.command((5, FIRST + 1, 6, 1), Value::NOTHING, false).await.is_err());
    assert!(!format!("{:?}", kept.lock()).contains("blobs"), "keys never get into a log");
}
