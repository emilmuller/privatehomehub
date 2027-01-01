//! New devices come into the home, and leave it again. They only exist in memory, but what they do while they are added is
//! what rs-matter does in a real one.

use std::time::Duration;

use hub_matter::{
    AddError, Code, Controller, Heard, Introduction, Invitation, Keys, MatterError, Networks, New, State, Step, Value,
    Way,
    pretend::{CODE, Model, Network, Unboxed},
};
use tokio::{
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
    time::timeout,
};
use zeroize::Zeroizing;

const LAMP: u16 = 0x0100;

/// A dataset with only the name and the number of the network.
fn thread(name: &str) -> Vec<u8> {
    [&[3, name.len() as u8][..], name.as_bytes(), &[2, 8, 1, 2, 3, 4, 5, 6, 7, 8]].concat()
}

struct Home {
    controller: Controller,
    heard: UnboundedReceiver<Heard>,
}

fn home() -> (Home, Network) {
    let _ = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).try_init();
    let (network, wire) = Network::new();
    let (say, heard) = unbounded_channel();
    let controller = Controller::start(&Keys::new().unwrap(), wire, say).unwrap();
    (Home { controller, heard }, network)
}

impl Home {
    /// Adds a new lamp with this code to a network with this name.
    async fn add(&self, node: u64, lamp: &Unboxed, code: &str, to: &str) -> (Result<(), AddError>, Vec<Step>) {
        let (steps, mut said) = unbounded_channel();
        let networks = Networks { thread: Some(Zeroizing::new(thread(to))), wifi: None };
        let way = Way::Bluetooth(lamp.connect());
        let new = New { node, code: Code::read(code).unwrap(), way, networks };
        let mut registered = lamp.node.clone();
        let shows_up = async {
            registered.wait_for(|own| *own == Some(node)).await.unwrap();
            self.controller.place(node, Some(lamp.device.place));
            std::future::pending::<()>().await;
        };
        let added = tokio::select! {
            added = timeout(Duration::from_secs(60), self.controller.add(new, steps)) => added.expect("it takes too long"),
            () = shows_up => unreachable!(),
        };
        let mut all = Vec::new();
        while let Ok(step) = said.try_recv() {
            all.push(step);
        }
        (added, all)
    }

    async fn switch(&self, node: u64) -> Result<(), MatterError> {
        self.controller.command((node, 1, 6, 1), Value::NOTHING, false).await.map(drop)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_lamp_comes_and_goes() {
    let (mut home, network) = home();
    let lamp = Unboxed::new(&network, 1, Model::switched("Lamp", LAMP), Some(thread("Home"))).unwrap();

    // Digits of another device, and then a network that isn't there. Nothing of that stays.
    let (wrong, steps) = home.add(7, &lamp, "3494-560-6850", "Home").await;
    assert_eq!((wrong, steps), (Err(AddError::WrongCode), vec![Step::Greets]));
    let (lost, _) = home.add(7, &lamp, CODE, "Elsewhere").await;
    assert_eq!(lost, Err(AddError::NoNetwork("Elsewhere".into())));

    let (added, steps) = home.add(8, &lamp, CODE, "Home").await;
    assert_eq!(added, Ok(()));
    let who = Introduction { maker: Some("Pretend".into()), name: Some("Lamp".into()) };
    assert_eq!(steps, [Step::Greets, Step::Joins(who), Step::Connects(Some("Home".into())), Step::Appears]);

    home.controller.follow(8, None);
    home.switch(8).await.unwrap();
    let connected = async {
        while let Some(heard) = home.heard.recv().await {
            if matches!(heard, Heard::Contact { node: 8, contact } if contact.state == State::Connected) {
                return;
            }
        }
    };
    timeout(Duration::from_secs(30), connected).await.unwrap();

    // The code of an invitation is right, but this home has the lamp already.
    let Invitation { qr, digits, .. } = home.controller.invite(8, (0xFFF1, 0x8000)).await.unwrap();
    assert!(Code::read(&digits).is_ok());
    let (steps, _said) = unbounded_channel();
    let way = Way::Network(lamp.device.place);
    let new = New { node: 9, code: Code::read(&qr).unwrap(), way, networks: Networks::default() };
    assert_eq!(home.controller.add(new, steps).await, Err(AddError::IsHere));
    home.switch(8).await.unwrap();

    home.controller.remove(8).await.unwrap();
    home.controller.place(8, Some(lamp.device.place));
    assert!(home.switch(8).await.is_err(), "it has forgotten the home");
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_cancels_can_begin_again() {
    let (home, network) = home();
    let lamp = Unboxed::new(&network, 2, Model::switched("Lamp", LAMP), Some(thread("Home"))).unwrap();
    {
        let (steps, mut said) = unbounded_channel();
        let networks = Networks { thread: Some(Zeroizing::new(thread("Home"))), wifi: None };
        let new = New { node: 7, code: Code::read(CODE).unwrap(), way: Way::Bluetooth(lamp.connect()), networks };
        let until = async { while !matches!(said.recv().await, Some(Step::Joins(_))) {} };
        tokio::select! {
            _ = home.controller.add(new, steps) => panic!("it can't be done yet"),
            () = until => {}
        }
    }
    let (added, _) = home.add(9, &lamp, CODE, "Home").await;
    assert_eq!(added, Ok(()));
    home.switch(9).await.unwrap();
}
