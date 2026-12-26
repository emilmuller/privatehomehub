//! Hubs on one computer that find each other, prove who they are and talk.

use std::{collections::HashSet, sync::Arc, sync::Mutex, time::Duration};

use axum::{
    Extension, Router,
    body::{Body, to_bytes},
    extract::Request,
    routing::{get, post},
};
use futures::{FutureExt, future::BoxFuture};
use hub_bridge::{Bridge, BridgeError, Caller, Doorkeeper, News, Reach, Welcome};
use hub_protocol::HubKey;
use hub_tls::HubIdentity;
use iroh::endpoint::QuicTransportConfig;

#[derive(Default, Clone)]
struct Known(Arc<Mutex<HashSet<[u8; 32]>>>);

impl Known {
    fn add(&self, hub: HubKey) {
        self.0.lock().unwrap().insert(hub.0);
    }
}

impl Doorkeeper for Known {
    fn welcomes(&self, hub: HubKey) -> BoxFuture<'_, Welcome> {
        let known = self.0.lock().unwrap().contains(&hub.0);
        async move { if known { Welcome::Home } else { Welcome::Nobody } }.boxed()
    }
}

struct Home {
    bridge: Bridge,
    key: HubKey,
    knows: Known,
    secret: Vec<u8>,
}

async fn open(secret: &[u8], knows: Known, port: u16) -> Bridge {
    let identity = HubIdentity::from_secret(secret).unwrap();
    let endpoint = identity.key().0;
    let router = Router::new()
        .route("/who", get(|Extension(Caller(hub)): Extension<Caller>| async move { hub.to_string() }))
        .route("/large", get(|| async { vec![7u8; 20_000_000] }))
        .route("/echo", post(|body: String| async { body }));
    Bridge::open(Arc::new(identity), &endpoint, &Reach::ThisComputer { port }, Arc::new(knows), router).await.unwrap()
}

impl Home {
    async fn new() -> Self {
        _ = tracing_subscriber::fmt().with_env_filter("warn,hub_bridge=debug").with_test_writer().try_init();
        let secret = HubIdentity::generate_secret().unwrap().to_vec();
        let knows = Known::default();
        let bridge = open(&secret, knows.clone(), 0).await;
        Self { key: HubIdentity::from_secret(&secret).unwrap().key(), bridge, knows, secret }
    }

    async fn ask(&self, other: &Self, path: &str) -> Result<Vec<u8>, BridgeError> {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let answer = self.bridge.request(other.key, request).await?;
        Ok(to_bytes(answer.into_body(), usize::MAX).await.unwrap().to_vec())
    }

    async fn reaches(&self, other: &Self) {
        within(async {
            while !self.bridge.is_here(other.key) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
    }
}

async fn within<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), work).await.expect("this takes too long")
}

async fn two() -> (Home, Home) {
    let (a, b) = tokio::join!(Home::new(), Home::new());
    a.knows.add(b.key);
    b.knows.add(a.key);
    (a, b)
}

#[tokio::test]
async fn homes_know_who_asks() {
    let (a, b) = two().await;
    // Both call at the same time.
    a.bridge.keep(b.key, b.bridge.place());
    b.bridge.keep(a.key, a.bridge.place());
    tokio::join!(a.reaches(&b), b.reaches(&a));
    assert_eq!(a.ask(&b, "/who").await.unwrap(), a.key.to_string().into_bytes());
    assert_eq!(b.ask(&a, "/who").await.unwrap(), b.key.to_string().into_bytes());
    assert_eq!(a.ask(&b, "/large").await.unwrap().len(), 20_000_000);
    // One connection is enough, and hanging up the other disturbs nobody.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(a.ask(&b, "/who").await.unwrap(), a.key.to_string().into_bytes());
    assert_eq!(b.ask(&a, "/who").await.unwrap(), b.key.to_string().into_bytes());
}

#[tokio::test]
async fn a_home_that_is_not_known_is_turned_away() {
    let (a, b) = tokio::join!(Home::new(), Home::new());
    let mut news = a.bridge.news();
    a.bridge.keep(b.key, b.bridge.place());
    let turned_away = async { while news.recv().await.unwrap() != News::TurnedAway(b.key) {} };
    within(turned_away).await;
    assert!(matches!(a.ask(&b, "/who").await, Err(BridgeError::Away)));
    assert!(!b.bridge.is_here(a.key));
}

#[tokio::test]
async fn nobody_can_pretend_to_be_another_home() {
    let (a, b) = two().await;
    let impostor = Home::new().await;
    impostor.knows.add(a.key);
    // It even answers where b should be.
    let answer = a.bridge.visit(b.key, &impostor.bridge.place()).await;
    assert!(matches!(answer, Err(BridgeError::Hello(_))), "{answer:?}");
    assert!(!a.bridge.is_here(b.key));
}

#[tokio::test]
async fn homes_find_each_other_again() {
    let (a, mut b) = two().await;
    a.bridge.keep(b.key, b.bridge.place());
    a.reaches(&b).await;
    b.bridge.close().await;
    within(async {
        while a.bridge.is_here(b.key) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    // It comes back somewhere else, and calls.
    b.bridge = open(&b.secret, b.knows.clone(), 0).await;
    b.bridge.keep(a.key, a.bridge.place());
    a.reaches(&b).await;
    assert_eq!(a.ask(&b, "/who").await.unwrap(), a.key.to_string().into_bytes());
    // And when it is over, it is over at once.
    a.bridge.forget(b.key);
    within(async {
        while b.bridge.is_here(a.key) && a.bridge.is_here(b.key) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}

/// A computer that went off says no goodbye.
#[test]
fn nobody_waits_for_a_home_that_has_started_again() {
    let runtime = || tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let (here, there) = (runtime(), runtime());
    let (a, b) = (here.block_on(Home::new()), there.block_on(Home::new()));
    a.knows.add(b.key);
    b.knows.add(a.key);
    here.block_on(async {
        a.bridge.keep(b.key, b.bridge.place());
        a.reaches(&b).await;
        a.ask(&b, "/who").await.unwrap();
    });
    there.shutdown_background();
    here.block_on(async {
        let waits = a.ask(&b, "/who");
        tokio::pin!(waits);
        // Nobody can know yet.
        assert!(tokio::time::timeout(Duration::from_millis(500), &mut waits).await.is_err());
        assert!(a.bridge.is_here(b.key));
        let bridge = open(&b.secret, b.knows.clone(), 0).await;
        bridge.keep(a.key, a.bridge.place());
        within(async {
            while !bridge.is_here(a.key) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        let answer = tokio::time::timeout(Duration::from_secs(1), waits).await.expect("it is known now");
        assert!(matches!(answer, Err(BridgeError::Lost(_))), "{answer:?}");
        assert_eq!(a.ask(&b, "/who").await.unwrap(), a.key.to_string().into_bytes());
    });
}

/// People turn it off and on, and invitations that were sent before still lead here.
#[tokio::test]
async fn a_hub_of_another_time_is_told_apart_from_one_that_is_offline() {
    let a = Home::new().await;
    let secret = HubIdentity::generate_secret().unwrap();
    let key = HubIdentity::from_secret(&secret).unwrap().key();
    let reach = Reach::ThisComputer { port: 0 };
    let much_newer = hub_reach::bind(&key.0, &reach, b"homehub/home/99", QuicTransportConfig::default()).await.unwrap();
    let place = reach.place(&much_newer);
    let answers = tokio::spawn(async move {
        while let Some(caller) = much_newer.accept().await {
            assert!(caller.await.is_err(), "they have no protocol in common");
        }
    });

    let mut news = a.bridge.news();
    let answer = within(a.bridge.visit(key, &place)).await;
    assert!(matches!(answer, Err(BridgeError::OtherVersion)), "{answer:?}");
    a.bridge.keep(key, place);
    within(async { while news.recv().await.unwrap() != News::OtherVersion(key) {} }).await;
    assert!(!a.bridge.is_here(key));
    answers.abort();
}

#[tokio::test]
async fn a_bridge_opens_again_where_it_was() {
    let (a, b) = two().await;
    let place = b.bridge.place();
    a.bridge.visit(b.key, &place).await.unwrap();
    b.reaches(&a).await;
    a.ask(&b, "/who").await.unwrap();
    b.bridge.forget(a.key);
    let Home { bridge, knows, secret, .. } = b;
    bridge.close().await;
    drop(bridge);
    let bridge = open(&secret, knows, place.addresses[0].port()).await;
    assert_eq!(bridge.place(), place);
}

#[tokio::test]
async fn packets_of_calls_arrive_whole() {
    let (a, b) = two().await;
    a.bridge.keep(b.key, b.bridge.place());
    tokio::join!(a.reaches(&b), b.reaches(&a));
    let (here, mut there) = (a.bridge.flow(b.key, 5), b.bridge.flow(a.key, 5));
    let other = b.bridge.flow(a.key, 6);
    for size in [1, 100, 1100, 1200, 1452, 2000] {
        let packet: Vec<u8> = (0..size).map(|n| n as u8).collect();
        assert!(here.send(&packet), "{size}");
        assert_eq!(within(there.receive()).await.unwrap(), packet, "{size}");
    }
    assert!(!here.send(&[0; 9000]));
    drop(other);
    let started = std::time::Instant::now();
    let answers = tokio::spawn(async move {
        let mut here = here;
        for n in 0..200u8 {
            here.send(&[n; 160]);
            within(here.receive()).await.unwrap();
        }
    });
    for _ in 0..200 {
        let packet = within(there.receive()).await.unwrap();
        there.send(&packet);
    }
    answers.await.unwrap();
    eprintln!("there and back in {:?}", started.elapsed() / 200);
}
