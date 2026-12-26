//! A client and a hub on one computer, with the encryption that they always have.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::Query,
    http::HeaderMap,
    routing::{get, post},
};
use futures::{FutureExt, StreamExt, future::BoxFuture, future::join_all, stream};
use hub_http::{Client, Dial, Error, Stream, header::CONTENT_TYPE};
use hub_tls::{HubIdentity, Trust, client_config};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

fn identity() -> HubIdentity {
    HubIdentity::from_secret(&HubIdentity::generate_secret().unwrap()).unwrap()
}

struct Door {
    address: SocketAddr,
    dialled: Arc<AtomicUsize>,
}

impl Dial for Door {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>> {
        self.dialled.fetch_add(1, Relaxed);
        async { Ok(Box::new(TcpStream::connect(self.address).await?) as _) }.boxed()
    }
}

/// `lasts` is how long the hub keeps a line that nobody uses.
async fn hub(identity: &HubIdentity, lasts: Duration) -> SocketAddr {
    let router =
        Router::new()
            .route("/query", get(|Query(all): Query<Vec<(String, String)>>| async move { format!("{all:?}") }))
            .route(
                "/echo",
                post(|headers: HeaderMap, body: Bytes| async move {
                    ([(CONTENT_TYPE, headers[CONTENT_TYPE].clone())], body)
                }),
            )
            .route("/slow", get(|| async { tokio::time::sleep(Duration::from_millis(50)).await }))
            .route(
                "/live",
                get(|| async {
                    Body::from_stream(stream::unfold(0, |count| async move {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        (count < 3).then(|| (Ok::<_, io::Error>(format!("{count} ")), count + 1))
                    }))
                }),
            );
    let tls = TlsAcceptor::from(Arc::new(identity.server_config().unwrap()));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (tls, router) = (tls.clone(), router.clone());
            tokio::spawn(async move {
                let Ok(stream) = tls.accept(stream).await else { return };
                let served = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), TowerToHyperService::new(router));
                _ = tokio::time::timeout(lasts, served).await;
            });
        }
    });
    address
}

async fn client(identity: &HubIdentity, trusts: &HubIdentity, lasts: Duration) -> (Client, Arc<AtomicUsize>) {
    let dialled = Arc::<AtomicUsize>::default();
    let door = Door { address: hub(identity, lasts).await, dialled: dialled.clone() };
    (Client::new(door, client_config(Trust::Only(trusts.key())).unwrap()), dialled)
}

const LONG: Duration = Duration::from_secs(60);

#[tokio::test]
async fn says_what_the_hub_needs_to_hear() {
    let hub = identity();
    let (client, dialled) = client(&hub, &hub, LONG).await;
    let answer = client.get("https://hub/query?a=1").query(&[("b", "å &")]).send().await.unwrap();
    assert!(answer.status().is_success());
    assert_eq!(answer.text().await.unwrap(), r#"[("a", "1"), ("b", "å &")]"#);

    let answer = client.post("https://hub/echo").json(&[1, 2, 3]).send().await.unwrap();
    assert_eq!(answer.headers()[CONTENT_TYPE], "application/json");
    assert_eq!(answer.json::<Vec<u8>>().await.unwrap(), [1, 2, 3]);

    let large: Vec<u8> = (0..5_000_000u32).map(|n| n as u8).collect();
    let pieces: Vec<_> = large.chunks(100_000).map(|piece| Ok::<_, io::Error>(piece.to_vec())).collect();
    let build = client.post("https://hub/echo").header(CONTENT_TYPE, "application/octet-stream");
    // More than the hub takes at once, so it only looks at how it begins.
    let answer = build.body(hub_http::Body::wrap_stream(stream::iter(pieces))).send().await.unwrap();
    assert!(answer.status().as_u16() == 413 || answer.bytes().await.unwrap() == large);
    assert!(dialled.load(Relaxed) <= 2, "one after the other goes over the same line");
}

#[tokio::test]
async fn reads_while_the_hub_still_speaks() {
    let hub = identity();
    let (client, _) = client(&hub, &hub, LONG).await;
    let live = client.get("https://hub/live").send().await.unwrap().bytes_stream();
    // Everybody else gets through in the meantime.
    assert!(client.get("https://hub/query").send().await.unwrap().status().is_success());
    let heard: Vec<_> = live.map(|piece| String::from_utf8(piece.unwrap().to_vec()).unwrap()).collect().await;
    assert_eq!(heard.concat(), "0 1 2 ");
}

#[tokio::test]
async fn many_at_once_take_turns() {
    let hub = identity();
    let (client, dialled) = client(&hub, &hub, LONG).await;
    let all = join_all((0..100).map(|_| client.get("https://hub/slow").send())).await;
    assert!(all.into_iter().all(|answer| answer.unwrap().status().is_success()));
    assert!(dialled.load(Relaxed) < 100);
}

#[tokio::test]
async fn a_line_that_was_closed_is_replaced() {
    let hub = identity();
    let (client, dialled) = client(&hub, &hub, Duration::from_millis(100)).await;
    for _ in 0..2 {
        assert!(client.get("https://hub/query").send().await.unwrap().status().is_success());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(dialled.load(Relaxed), 2);
}

#[tokio::test]
async fn only_the_right_hub_gets_a_request() {
    let (hub, other) = (identity(), identity());
    let (client, _) = client(&other, &hub, LONG).await;
    let error = client.get("https://hub/query").send().await.unwrap_err();
    assert!(matches!(error, Error::Unreachable(_)) && error.to_string().contains("ApplicationVerificationFailure"));
}
