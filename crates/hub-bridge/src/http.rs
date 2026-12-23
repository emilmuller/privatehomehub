//! Requests between hubs are HTTP, like those of apps, so a feature writes its routes for other homes the way it writes
//! all others. Each request has a stream of its own: a large photo does not hold up a call that wants to ring.

use std::{
    pin::Pin,
    task::{Context, Poll},
};

use axum::{Router, body::Body, extract::Request, response::Response};
use hub_protocol::HubKey;
use hyper::{
    body::Incoming,
    client,
    header::{HOST, HeaderValue},
    server,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::io::join;
use tower::ServiceExt;

use crate::{BridgeError, Result};

/// The hub on the other end of a request, in the extensions of the request. It has proven that it holds this key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caller(pub HubKey);

pub(crate) async fn request(connection: &Connection, mut request: Request) -> Result<Response> {
    let (send, receive) = connection.open_bi().await.map_err(BridgeError::lost)?;
    request.headers_mut().entry(HOST).or_insert(HeaderValue::from_static("home"));
    let io = TokioIo::new(join(receive, send));
    let (mut sender, line) = client::conn::http1::handshake(io).await.map_err(BridgeError::lost)?;
    let line = tokio::spawn(line);
    let answer = sender.send_request(request).await.map_err(BridgeError::lost)?;
    // The stream ends when somebody has read the answer or is not interested any more.
    let line = StopWhenDropped(line);
    Ok(answer.map(|body| Body::new(Held { body, _line: line })))
}

struct StopWhenDropped(tokio::task::JoinHandle<hyper::Result<()>>);

impl Drop for StopWhenDropped {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The body of an answer, together with what brings it.
struct Held {
    body: Incoming,
    _line: StopWhenDropped,
}

impl hyper::body::Body for Held {
    type Data = bytes::Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}

pub(crate) async fn serve(caller: HubKey, streams: (SendStream, RecvStream), router: Router) {
    let (send, receive) = streams;
    let service = service_fn(move |request: hyper::Request<Incoming>| {
        let mut request = request.map(Body::new);
        request.extensions_mut().insert(Caller(caller));
        let router = router.clone();
        // A router always has an answer.
        router.oneshot(request)
    });
    let served = server::conn::http1::Builder::new()
        .keep_alive(false)
        .serve_connection(TokioIo::new(join(receive, send)), service)
        .await;
    if let Err(error) = served {
        tracing::debug!(%error, "a request of another home ended early");
    }
}
