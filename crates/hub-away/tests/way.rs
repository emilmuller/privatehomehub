//! A device and a hub on one computer that only find each other through the way.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::{FutureExt, future::BoxFuture};
use hub_away::{AwayError, DeviceName, Door, Flow, Porter, Reach, Visit, Way};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
};

const HUB: [u8; 32] = [1; 32];
const DEVICE: [u8; 32] = [2; 32];

#[derive(Default, Clone)]
struct Known(Arc<Mutex<HashSet<DeviceName>>>);

impl Porter for Known {
    fn knows(&self, device: DeviceName) -> BoxFuture<'_, bool> {
        let known = self.0.lock().unwrap().contains(&device);
        async move { known }.boxed()
    }
}

/// Sends everything back that arrives.
fn echo(mut visits: mpsc::Receiver<Visit>) {
    tokio::spawn(async move {
        while let Some(Visit { stream, .. }) = visits.recv().await {
            tokio::spawn(async move {
                let (mut from, mut to) = tokio::io::split(stream);
                _ = tokio::io::copy(&mut from, &mut to).await;
                _ = to.shutdown().await;
            });
        }
    });
}

async fn hub(port: u16) -> (Door, Known) {
    _ = tracing_subscriber::fmt().with_env_filter("warn,hub_away=debug").with_test_writer().try_init();
    let known = Known::default();
    known.0.lock().unwrap().insert(*iroh::SecretKey::from_bytes(&DEVICE).public().as_bytes());
    let (door, visits) = Door::open(&HUB, Reach::ThisComputer { port }, Arc::new(known.clone())).await.unwrap();
    echo(visits);
    (door, known)
}

async fn says(way: &Way, words: &[u8]) -> std::io::Result<Vec<u8>> {
    let talk = async {
        let mut hub = TcpStream::connect(way.address()).await?;
        let (mut from, mut to) = hub.split();
        let mut heard = Vec::new();
        let (sent, read) = tokio::join!(
            async {
                to.write_all(words).await?;
                to.shutdown().await
            },
            from.read_to_end(&mut heard)
        );
        sent.and(read).map(|_| heard)
    };
    tokio::time::timeout(Duration::from_secs(10), talk).await.expect("this takes too long")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_known_device_gets_to_the_hub() {
    let (door, _) = hub(0).await;
    let way = Way::open(&DEVICE, door.place()).await.unwrap();
    assert_eq!(says(&way, b"hello").await.unwrap(), b"hello");

    let large: Vec<u8> = (0..30_000_000u32).map(|n| n as u8).collect();
    let (one, other) = tokio::join!(says(&way, &large), says(&way, b"meanwhile"));
    assert!(one.unwrap() == large);
    assert_eq!(other.unwrap(), b"meanwhile");
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_else_does() {
    let (door, known) = hub(0).await;
    let stranger = Way::open(&[3; 32], door.place()).await;
    if let Ok(stranger) = stranger {
        assert!(says(&stranger, b"let me in").await.map_or(true, |heard| heard.is_empty()));
        is_turned_away(&stranger).await;
    }

    let way = Way::open(&DEVICE, door.place()).await.unwrap();
    assert_eq!(says(&way, b"hello").await.unwrap(), b"hello");
    known.0.lock().unwrap().clear();
    assert!(says(&way, b"still me").await.map_or(true, |heard| heard.is_empty()));
    is_turned_away(&way).await;
}

/// It takes a moment longer to hear the answer than to get to the door.
async fn is_turned_away(way: &Way) {
    let answer = async {
        while !matches!(way.check().await, Err(AwayError::TurnedAway)) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), answer).await.expect("the hub says that it does not know this device");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_finds_the_hub_again_after_a_restart() {
    let (door, _) = hub(0).await;
    let way = Way::open(&DEVICE, door.place()).await.unwrap();
    assert_eq!(says(&way, b"hello").await.unwrap(), b"hello");
    let port = door.place().addresses[0].port();
    door.close().await;
    drop(door);
    let nobody = tokio::time::timeout(Duration::from_millis(300), says(&way, b"anybody?")).await;
    assert!(nobody.map_or(true, |heard| heard.map_or(true, |heard| heard.is_empty())));

    // Another port, as if it had been taken by something else meanwhile.
    let (door, _) = hub(0).await;
    assert_ne!(door.place().addresses[0].port(), port);
    way.leads_to(door.place());
    assert_eq!(says(&way, b"there you are").await.unwrap(), b"there you are");
}

#[tokio::test(flavor = "multi_thread")]
async fn packets_go_both_ways() {
    let known = Known::default();
    known.0.lock().unwrap().insert(*iroh::SecretKey::from_bytes(&DEVICE).public().as_bytes());
    let (door, mut visits) = Door::open(&HUB, Reach::ThisComputer { port: 0 }, Arc::new(known)).await.unwrap();
    let way = Arc::new(Way::open(&DEVICE, door.place()).await.unwrap());
    let mut mine = way.flow(7);
    let mut asks = TcpStream::connect(way.address()).await.unwrap();
    asks.write_all(b"let me in").await.unwrap();
    let visit = visits.recv().await.unwrap();
    let mut theirs = visit.flows.open(7);

    // The second one does not fit into one packet of the network.
    for packet in [vec![1; 900], vec![2; 1400]] {
        assert!(mine.send(&packet));
        assert_eq!(soon(&mut theirs).await, packet);
        assert!(theirs.send(&packet));
        assert_eq!(soon(&mut mine).await, packet);
    }
}

async fn soon(flow: &mut Flow) -> Vec<u8> {
    let packet = tokio::time::timeout(Duration::from_secs(5), flow.receive()).await.expect("nothing came");
    packet.unwrap().into()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_may_only_sign_in_and_only_while_that_is_allowed() {
    const STRANGER: [u8; 32] = [3; 32];
    let known = Known::default();
    let (door, mut visits) = Door::open(&HUB, Reach::ThisComputer { port: 0 }, Arc::new(known)).await.unwrap();
    assert!(matches!(Way::to_sign_in(&STRANGER, door.place()).await, Err(AwayError::Unreachable)));

    door.lets_strangers_sign_in(true);
    let way = Way::to_sign_in(&STRANGER, door.place()).await.unwrap();
    let (heard, visit) = tokio::join!(says(&way, b"hello"), async {
        let mut visit = visits.recv().await.unwrap();
        let mut words = [0; 5];
        visit.stream.read_exact(&mut words).await.unwrap();
        visit.stream.write_all(&words).await.unwrap();
        visit.stream.shutdown().await.unwrap();
        visit
    });
    assert_eq!(heard.unwrap(), b"hello");
    assert!(!visit.is_known);
    // The other door stays shut.
    let way = Way::open(&STRANGER, door.place()).await;
    assert!(match way {
        Err(AwayError::TurnedAway | AwayError::Unreachable) => true,
        // The hub may need a moment to find out who that is.
        Ok(way) => says(&way, b"hello").await.map_or(true, |heard| heard.is_empty()),
        Err(_) => false,
    });

    door.lets_strangers_sign_in(false);
    assert!(matches!(Way::to_sign_in(&[4; 32], door.place()).await, Err(AwayError::Unreachable)));
}
