//! One of two homes that find each other through a relay, and what the way between them is like. `far-apart.sh` next to
//! this puts each behind a router of its own.
//!
//! `far_apart <a|b> <folder that both see> <relay>`

use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    routing::get,
};
use futures::{FutureExt, future::BoxFuture};
use hub_bridge::{Bridge, Doorkeeper, Place, Reach, Relays, Welcome};
use hub_protocol::{HubKey, homes::Way};
use hub_tls::HubIdentity;

struct Everybody;

impl Doorkeeper for Everybody {
    fn welcomes(&self, _: HubKey) -> BoxFuture<'_, Welcome> {
        async { Welcome::Home }.boxed()
    }
}

async fn wait_for(file: &Path) -> String {
    loop {
        if let Ok(text) = fs::read_to_string(file)
            && text.ends_with('\n')
        {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let arguments: Vec<String> = std::env::args().collect();
    let [_, me, folder, relay] = arguments.as_slice() else { panic!("far_apart <a|b> <folder> <relay>") };
    let folder = Path::new(folder);
    let is_first = me == "a";

    let identity = HubIdentity::from_secret(&HubIdentity::generate_secret().unwrap()).unwrap();
    let (key, secret) = (identity.key(), identity.key().0);
    let router = Router::new()
        .route("/small", get(|| async { "hello" }))
        .route("/large", get(|| async { vec![7u8; 30_000_000] }));
    let reach = Reach::Internet { relays: Relays::Own(vec![relay.clone()]).into(), port: 7443 };
    let bridge = Bridge::open(Arc::new(identity), &secret, &reach, Arc::new(Everybody), router).await.unwrap();
    let mut place = bridge.settled_place().await;
    println!("{me}: my place is {place:?}");
    // As in an invitation: only the relay.
    place.addresses.clear();
    fs::write(folder.join(me), format!("{}\n", serde_json::to_string(&(key.0, place)).unwrap())).unwrap();
    let other = wait_for(&folder.join(if is_first { "b" } else { "a" })).await;
    let (other, place): ([u8; 32], Place) = serde_json::from_str(&other).unwrap();
    let other = HubKey(other);

    let started = Instant::now();
    bridge.keep(other, place);
    while !bridge.is_here(other) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    println!("{me}: connected after {:?}", started.elapsed());
    while bridge.way(other) != Some(Way::Direct) && started.elapsed() < Duration::from_secs(12) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    println!("{me}: {:?} after {:?}", bridge.way(other), started.elapsed());

    let mut flow = bridge.flow(other, 1);
    if !is_first {
        let echo = async {
            while let Some(packet) = flow.receive().await {
                flow.send(&packet);
            }
        };
        _ = tokio::time::timeout(Duration::from_secs(25), echo).await;
        return bridge.close().await;
    }
    let ask = async |path: &str| {
        let started = Instant::now();
        let answer = bridge.request(other, Request::get(path).body(Body::empty()).unwrap()).await.unwrap();
        let length = to_bytes(answer.into_body(), usize::MAX).await.unwrap().len();
        (length, started.elapsed())
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    println!("a: a small request takes {:?}", ask("/small").await.1);
    let small = async {
        let (mut longest, mut all, mut lost) = (Duration::ZERO, Vec::new(), 0);
        for n in 0..60u32 {
            longest = longest.max(ask("/small").await.1);
            let sent = Instant::now();
            flow.send(&n.to_be_bytes());
            match tokio::time::timeout(Duration::from_millis(500), flow.receive()).await {
                Ok(_) => all.push(sent.elapsed()),
                Err(_) => lost += 1,
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        all.sort();
        println!("a: next to a large file, the slowest small request takes {longest:?}");
        println!(
            "a: packets there and back: {:?} in the middle, {:?} at most, {lost} of 60 lost",
            all[all.len() / 2],
            all.last()
        );
    };
    let large = async {
        let (length, took) = ask("/large").await;
        println!("a: {} MB in {took:?}, {:.0} Mbit/s", length / 1_000_000, length as f64 * 8e-6 / took.as_secs_f64());
    };
    tokio::join!(small, large);
    bridge.close().await;
}
