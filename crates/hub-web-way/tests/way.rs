//! A page and a hub on one computer, with a WebSocket between them.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use axum::{
    Router,
    extract::ws::{WebSocket, WebSocketUpgrade},
    routing::get,
};
use futures::{FutureExt, future::BoxFuture};
use hub_crypto::{away::AwayKey, device::DeviceKey};
use hub_tls::{HubIdentity, LearnedKey, Trust};
use hub_web_way::{Elsewhere, Limits, Open, PATH, Socket, Way, WayError, Who, receive};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;

#[derive(Clone)]
struct Hub {
    tls: TlsAcceptor,
    knows: Arc<Mutex<Vec<[u8; 32]>>>,
    came: Arc<Mutex<Vec<Who>>>,
}

impl Hub {
    async fn start(identity: &HubIdentity) -> (Self, SocketAddr) {
        let mut tls = identity.server_config().unwrap();
        tls.alpn_protocols.clear();
        let hub = Self { tls: Arc::new(tls).into(), knows: Arc::default(), came: Arc::default() };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let serves = hub.clone();
        let router = Router::new().route(
            PATH,
            get(async move |upgrade: WebSocketUpgrade| {
                upgrade.on_upgrade(async move |socket| serves.serve(socket).await)
            }),
        );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (hub, address)
    }

    /// Says everything back.
    async fn serve(&self, socket: WebSocket) {
        let limits = |_| Limits { streams: 128, room: 32 << 20 };
        let may_come = async |who| match who {
            Who::SignsIn => true,
            Who::Device(name) => self.knows.lock().unwrap().contains(&name),
        };
        let Ok((who, mut streams)) = receive(socket, &self.tls, limits, may_come).await else { return };
        self.came.lock().unwrap().push(who);
        while let Some(stream) = streams.next().await {
            tokio::spawn(async move {
                let (mut from, mut to) = tokio::io::split(stream);
                _ = tokio::io::copy(&mut from, &mut to).await;
                _ = to.shutdown().await;
            });
        }
    }
}

async fn echo(way: &Way, what: &[u8]) {
    let (mut from, mut to) = tokio::io::split(way.stream().await.unwrap());
    let says = async {
        to.write_all(what).await.unwrap();
        to.shutdown().await.unwrap();
    };
    let mut heard = Vec::new();
    let hears = async { from.read_to_end(&mut heard).await.unwrap() };
    tokio::join!(says, hears);
    assert!(heard == what, "{} of {}", heard.len(), what.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn many_streams_go_through_one_socket() {
    let identity = HubIdentity::from_secret(&HubIdentity::generate_secret().unwrap()).unwrap();
    let (hub, address) = Hub::start(&identity).await;
    let learned = LearnedKey::default();
    let way = Way::new(Elsewhere(address.to_string()), Trust::Learn(learned.clone()), None).unwrap();
    let large: Vec<u8> = (0..20_000_000_u32).map(|n| (n / 7) as u8).collect();
    let small = async {
        for n in 0..100_u8 {
            echo(&way, &[n; 300]).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), async { tokio::join!(echo(&way, &large), small) }).await.unwrap();
    assert_eq!(learned.get(), Some(identity.key()));
    assert_eq!(*hub.came.lock().unwrap(), [Who::SignsIn]);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_devices_that_the_hub_knows_get_in() {
    let identity = HubIdentity::from_secret(&HubIdentity::generate_secret().unwrap()).unwrap();
    let (hub, address) = Hub::start(&identity).await;
    let key = AwayKey::of_device(&DeviceKey::generate());
    let name = key.name();
    let way = Way::new(Elsewhere(address.to_string()), Trust::Only(identity.key()), Some(key)).unwrap();
    assert!(matches!(way.check().await, Err(WayError::TurnedAway)));
    hub.knows.lock().unwrap().push(name);
    echo(&way, b"hello").await;
    assert_eq!(*hub.came.lock().unwrap(), [Who::Device(name)]);

    let other = HubIdentity::from_secret(&HubIdentity::generate_secret().unwrap()).unwrap();
    let wrong = Way::new(Elsewhere(address.to_string()), Trust::Only(other.key()), None).unwrap();
    assert!(matches!(wrong.check().await, Err(WayError::Unreachable(_))), "somebody else answers");
}

/// The network is bad: so many connections fail before one opens.
struct Bad {
    fail: Arc<AtomicUsize>,
    then: Elsewhere,
}

impl Open for Bad {
    fn open(&self) -> BoxFuture<'_, io::Result<Socket>> {
        match self.fail.fetch_update(Relaxed, Relaxed, |left| left.checked_sub(1)) {
            Ok(_) => async { Err(io::ErrorKind::ConnectionRefused.into()) }.boxed(),
            Err(_) => self.then.open(),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_connection_that_fails_is_no_reason_to_give_up() {
    let identity = HubIdentity::from_secret(&HubIdentity::generate_secret().unwrap()).unwrap();
    let (_hub, address) = Hub::start(&identity).await;
    let fail = Arc::new(AtomicUsize::new(2));
    let bad = Bad { fail: fail.clone(), then: Elsewhere(address.to_string()) };
    let way = Way::new(bad, Trust::Only(identity.key()), None).unwrap();
    echo(&way, b"hello").await;
    // Once it has worked, whoever asks hears at once that the hub is gone, and tries again themselves.
    way.hang_up().await;
    fail.store(1, Relaxed);
    assert!(matches!(way.check().await, Err(WayError::Unreachable(_))));
    echo(&way, b"hello again").await;
    // Nobody waits forever for a hub that isn't there.
    let gone = Bad { fail: Arc::new(AtomicUsize::new(usize::MAX)), then: Elsewhere(address.to_string()) };
    let way = Way::new(gone, Trust::Only(identity.key()), None).unwrap();
    let gave_up = tokio::time::timeout(Duration::from_secs(10), way.check()).await.unwrap();
    assert!(matches!(gave_up, Err(WayError::Unreachable(_))));
}
