//! A client and a hub on one computer. What encrypts the way between them is up to that.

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
    extract::{DefaultBodyLimit, Query},
    http::HeaderMap,
    routing::{get, post},
};
use futures::{FutureExt, StreamExt, future::BoxFuture, future::join_all, stream};
use hub_http::{Client, Dial, Error, Stream, header::CONTENT_TYPE};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use tokio::net::{TcpListener, TcpStream};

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

async fn hub() -> SocketAddr {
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
            )
            .layer(DefaultBodyLimit::disable());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let served = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), TowerToHyperService::new(router.clone()));
            tokio::spawn(served);
        }
    });
    address
}

async fn client() -> (Client, Arc<AtomicUsize>) {
    let dialled = Arc::<AtomicUsize>::default();
    (Client::new(Door { address: hub().await, dialled: dialled.clone() }), dialled)
}

#[tokio::test]
async fn says_what_the_hub_needs_to_hear() {
    let (client, _) = client().await;
    let answer = client.get("https://hub/query?a=1").query(&[("b", "å &")]).send().await.unwrap();
    assert!(answer.status().is_success());
    assert_eq!(answer.text().await.unwrap(), r#"[("a", "1"), ("b", "å &")]"#);

    let answer = client.post("https://hub/echo").json(&[1, 2, 3]).send().await.unwrap();
    assert_eq!(answer.headers()[CONTENT_TYPE], "application/json");
    assert_eq!(answer.json::<Vec<u8>>().await.unwrap(), [1, 2, 3]);

    let large: Vec<u8> = (0..5_000_000u32).map(|n| n as u8).collect();
    let pieces: Vec<_> = large.chunks(100_000).map(|piece| Ok::<_, io::Error>(piece.to_vec())).collect();
    let build = client.post("https://hub/echo").header(CONTENT_TYPE, "application/octet-stream");
    let answer = build.body(hub_http::Body::wrap_stream(stream::iter(pieces))).send().await.unwrap();
    assert!(answer.bytes().await.unwrap() == large);
}

#[tokio::test]
async fn reads_while_the_hub_still_speaks() {
    let (client, _) = client().await;
    let live = client.get("https://hub/live").send().await.unwrap().bytes_stream();
    // Everybody else gets through in the meantime.
    assert!(client.get("https://hub/query").send().await.unwrap().status().is_success());
    let heard: Vec<_> = live.map(|piece| String::from_utf8(piece.unwrap().to_vec()).unwrap()).collect().await;
    assert_eq!(heard.concat(), "0 1 2 ");
}

#[tokio::test]
async fn many_at_once_take_turns() {
    let (client, dialled) = client().await;
    let all = join_all((0..300).map(|_| client.get("https://hub/slow").send()));
    let most = async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        dialled.load(Relaxed)
    };
    let (all, at_first) = tokio::join!(all, most);
    assert!(all.into_iter().all(|answer| answer.unwrap().status().is_success()));
    assert!(at_first < 300 && dialled.load(Relaxed) == 300);
}

#[tokio::test]
async fn says_when_there_is_no_hub() {
    let nowhere = Door { address: (Ipv4Addr::LOCALHOST, 1).into(), dialled: Arc::default() };
    let error = Client::new(nowhere).get("https://hub/query").send().await.unwrap_err();
    assert!(matches!(error, Error::Unreachable(_)));
}
