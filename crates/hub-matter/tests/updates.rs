//! Devices get new software. They only exist in memory, but ask for it and fetch it the way real ones do.

use std::time::Duration;

use hub_matter::{
    Attribute, Controller, Firmware, Heard, Keys, UpdateError, UpdateStep, Value,
    pretend::{Model, Network, Pretend, Updates, firmware},
};
use tokio::{
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
    time::timeout,
};

const LAMP: u16 = 0x0100;
const VERSION: Attribute = Attribute { endpoint: 0, cluster: 0x28, attribute: 9 };

struct Home {
    controller: Controller,
    network: Network,
    keys: Keys,
    _heard: UnboundedReceiver<Heard>,
}

fn home() -> Home {
    let _ = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).try_init();
    let (network, wire) = Network::new();
    let keys = Keys::new().unwrap();
    let (say, heard) = unbounded_channel();
    let controller = Controller::start(&keys, wire, say).unwrap();
    Home { controller, network, keys, _heard: heard }
}

impl Home {
    fn lamp(&self, node: u64, updates: Option<Updates>) -> Pretend {
        let mut model = Model::switched("Lamp", LAMP);
        if let Some(updates) = updates {
            model = model.takes_updates(updates);
        }
        let lamp = Pretend::start(&self.network, &self.keys, node, model).unwrap();
        self.controller.place(node, Some(lamp.place));
        self.controller.follow(node, None);
        lamp
    }

    async fn update(&self, node: u64, new: &Firmware) -> (Result<(), UpdateError>, Vec<UpdateStep>) {
        let (says, mut said) = unbounded_channel();
        let updated = timeout(Duration::from_secs(90), self.controller.update(node, new.clone(), says)).await;
        let mut steps = Vec::new();
        while let Ok(step) = said.try_recv() {
            steps.push(step);
        }
        (updated.expect("it takes too long"), steps)
    }

    async fn version(&self, node: u64) -> Value {
        self.controller.read(node, vec![VERSION.into()]).await.unwrap().remove(0).value
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lamp_gets_new_software() {
    let home = home();
    let _lamp = home.lamp(7, Some(Updates::Installs));
    let new = Firmware::read(firmware(3, "3.0", 100_000).unwrap()).unwrap();
    let of = new.size();
    let (updated, steps) = home.update(7, &new).await;
    assert_eq!(updated, Ok(()));
    assert_eq!(home.version(7).await, Value::Uint(3));
    assert_eq!(steps[..2], [UpdateStep::Asks, UpdateStep::Fetches { done: 0, of }]);
    assert_eq!(steps[steps.len() - 2..], [UpdateStep::Fetches { done: of, of }, UpdateStep::Installs]);

    // It has it already, and nobody goes back to an older one.
    assert_eq!(home.update(7, &new).await, (Ok(()), Vec::new()));
    let old = Firmware::read(firmware(2, "2.0", 10).unwrap()).unwrap();
    assert_eq!(home.update(7, &old).await.0, Err(UpdateError::NotForIt));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lamp_can_keep_its_old_software() {
    let home = home();
    let _lamps = [home.lamp(8, Some(Updates::PutsBack)), home.lamp(9, None)];
    let new = Firmware::read(firmware(3, "3.0", 1000).unwrap()).unwrap();
    let ((put_back, _), (never, _)) = tokio::join!(home.update(8, &new), home.update(9, &new));
    assert_eq!((put_back, never), (Err(UpdateError::KeptOld), Err(UpdateError::Never)));
    assert_eq!(home.version(8).await, Value::Uint(1));
}

#[test]
fn a_damaged_file_is_noticed() {
    let mut file = firmware(3, "3.0", 1000).unwrap();
    *file.last_mut().unwrap() ^= 1;
    assert_eq!(Firmware::read(file.clone()), Err(UpdateError::Broken));
    file.truncate(700);
    assert_eq!(Firmware::read(file), Err(UpdateError::Broken));
}
