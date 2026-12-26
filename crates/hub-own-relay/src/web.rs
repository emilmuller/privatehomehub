//! What it answers to a web request.

use std::time::Duration;

use bytes::Bytes;
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri, header::ACCESS_CONTROL_ALLOW_ORIGIN};
use http_body_util::{BodyExt, Empty, Full, combinators::UnsyncBoxBody};
use hyper::{body::Incoming, server::conn::http1, service::Service, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use iroh_relay::{
    http::{RELAY_PROBE_RELATIVE_PATH, RELAY_RELATIVE_PATH},
    server::http_server::RelayServiceWithNotify,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

use crate::certificate::Challenge;

/// Whoever has something to say does so within this time.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// How Let's Encrypt asks.
const CHALLENGE: &str = "/.well-known/acme-challenge/";

/// Hubs ask this to find out whether a network lets them through, or answers everything itself until somebody has signed in.
const LETS_THROUGH: &str = "/generate_204";
const ASKS: &str = "X-Iroh-Challenge";
const ANSWERS: &str = "X-Iroh-Response";

type Body = UnsyncBoxBody<Bytes, Box<dyn std::error::Error + Send + Sync>>;

/// Whoever comes next. None if they are gone already.
pub async fn next(listener: &TcpListener) -> Option<TcpStream> {
    match listener.accept().await {
        Ok((stream, _)) => Some(stream),
        Err(error) => {
            tracing::debug!(%error, "nobody could be let in");
            // Such as too many open connections. That passes, but not at once.
            tokio::time::sleep(Duration::from_millis(100)).await;
            None
        }
    }
}

/// Answers on port 80, where nothing is encrypted and nothing is a secret.
pub async fn answer_plain(listener: TcpListener, challenge: Challenge) -> anyhow::Result<()> {
    loop {
        let Some(stream) = next(&listener).await else { continue };
        let challenge = challenge.clone();
        tokio::spawn(async move {
            let service = service_fn(async |request: Request<Incoming>| plain(&request, &challenge));
            let mut http = http1::Builder::new();
            http.timer(TokioTimer::new()).header_read_timeout(PATIENCE);
            _ = timeout(PATIENCE * 3, http.serve_connection(TokioIo::new(stream), service)).await;
        });
    }
}

fn plain(request: &Request<Incoming>, challenge: &Challenge) -> http::Result<Response<Full<Bytes>>> {
    let path = request.uri().path();
    if let Some(answer) = path.strip_prefix(CHALLENGE).and_then(|token| challenge.answer(token)) {
        return Response::builder().body(Full::from(answer));
    }
    if path != LETS_THROUGH {
        return Response::builder().status(StatusCode::NOT_FOUND).body(Full::default());
    }
    let answer = Response::builder().status(StatusCode::NO_CONTENT);
    let asked = request.headers().get(ASKS).and_then(|asked| asked.to_str().ok()).filter(|asked| asked.len() < 64);
    match asked {
        Some(asked) => answer.header(ANSWERS, format!("response {asked}")),
        None => answer,
    }
    .body(Full::default())
}

/// Lets those through to the relay who know the secret that its address ends in. To everybody else, nothing is here.
pub async fn answer(
    mut request: Request<Incoming>,
    relay: &RelayServiceWithNotify,
    secret: &str,
) -> anyhow::Result<Response<Body>> {
    let wanted = request.uri().path().strip_prefix('/').and_then(|path| path.strip_prefix(secret)?.strip_prefix('/'));
    match (request.method(), wanted) {
        (&Method::GET, Some(RELAY_RELATIVE_PATH)) => {
            *request.uri_mut() = Uri::from_static("/relay");
            let answer = relay.call(request).await.map_err(|error| anyhow::anyhow!("{error}"))?;
            Ok(answer.map(|body| body.map_err(Into::into).boxed_unsync()))
        }
        // How far it is. Pages in a browser ask as well.
        (&Method::GET, Some(RELAY_PROBE_RELATIVE_PATH)) => {
            let mut answer = Response::new(nothing());
            answer.headers_mut().insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
            Ok(answer)
        }
        _ => Ok(Response::builder().status(StatusCode::NOT_FOUND).body(nothing())?),
    }
}

fn nothing() -> Body {
    Empty::new().map_err(|never| match never {}).boxed_unsync()
}
