//! A home that only exists to ask another one. It has no people and nothing to share, and what it answers can be as odd as
//! it gets.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, anyhow};
use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use futures::{FutureExt, future::BoxFuture};
use hub_bridge::{Bridge, BridgeError, Doorkeeper, Place, Reach, Relays, Welcome};
use hub_protocol::{HubKey, homes::HomeLink};
use hub_tls::HubIdentity;
use serde_json::{Value, json};

use crate::newer::{NEW, add};

/// Longer than any hub needs for an answer, even through a relay on the other side of the world.
const PATIENCE: Duration = Duration::from_secs(30);

/// Lets everybody in, because nobody but the hub that is checked can find this.
struct Everybody;

impl Doorkeeper for Everybody {
    fn welcomes(&self, _: HubKey) -> BoxFuture<'_, Welcome> {
        std::future::ready(Welcome::Home).boxed()
    }
}

/// What the other hub asked for, how often, and how it is answered.
#[derive(Default)]
struct Asked {
    paths: Mutex<BTreeMap<String, usize>>,
    is_mad: AtomicBool,
}

pub struct Home {
    bridge: Bridge,
    hub: HubKey,
    place: Place,
    asked: Arc<Asked>,
}

pub struct Answer {
    pub status: StatusCode,
    pub body: Bytes,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

impl Home {
    pub async fn new(link: &HomeLink) -> anyhow::Result<Self> {
        let place = serde_json::from_value(link.place.clone()).context("the invitation says no place")?;
        let secret = HubIdentity::generate_secret()?;
        let identity = HubIdentity::from_secret(&secret)?;
        let name = identity.key().0;
        // Nothing goes out into the internet for a hub on this computer.
        let reach = match Reach::to(&place) {
            Reach::Internet { .. } => Reach::Internet { relays: Relays::Public, port: 0 },
            here => here,
        };
        let asked = Arc::new(Asked::default());
        let router = Router::new().fallback(answer).with_state(asked.clone());
        let bridge = Bridge::open(Arc::new(identity), &name, &reach, Arc::new(Everybody), router).await?;
        Ok(Self { bridge, hub: link.hub_key, place, asked })
    }

    /// Calls the hub, and says how this home is received.
    pub async fn call(&self) -> anyhow::Result<Welcome> {
        let visit = tokio::time::timeout(PATIENCE, self.bridge.visit(self.hub, &self.place));
        match visit.await.context("the hub does not answer")? {
            Err(BridgeError::TurnedAway) => Ok(Welcome::Nobody),
            welcome => Ok(welcome?),
        }
    }

    /// From now on this home is connected and stays it.
    pub fn stay(&self) {
        self.bridge.keep(self.hub, self.place.clone());
    }

    pub async fn card(&self) -> Value {
        let place = serde_json::to_value(self.bridge.settled_place().await).unwrap_or_default();
        let software = json!({ "name": "Conformance check", "version": env!("CARGO_PKG_VERSION") });
        let features = json!([{ "name": "org.example.newer", "title": "Something new" }, { "name": "photos" }]);
        let hub = json!({ "software": software, "features": features });
        json!({ "name": "Conformance check", "place": place, "hub": hub })
    }

    pub async fn ask(&self, method: Method, path: &str, body: impl Into<Body>) -> anyhow::Result<Answer> {
        let request = Request::builder().method(method.clone()).uri(path).header(CONTENT_TYPE, "application/json");
        let request = request.body(body.into())?;
        let answer = async {
            let answer = self.bridge.request(self.hub, request).await?;
            let status = answer.status();
            anyhow::Ok(Answer { status, body: to_bytes(answer.into_body(), 64 << 20).await? })
        };
        let answer = tokio::time::timeout(PATIENCE, answer).await;
        answer.map_err(|_| anyhow!("no answer to {method} {path}"))?.with_context(|| format!("{method} {path}"))
    }

    pub async fn get(&self, path: &str) -> anyhow::Result<Answer> {
        self.ask(Method::GET, path, Body::empty()).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> anyhow::Result<Answer> {
        self.ask(Method::POST, path, body.to_string()).await
    }

    /// From now on, whatever the hub asks for has an answer that makes no sense.
    pub fn go_mad(&self) {
        self.asked().clear();
        self.asked.is_mad.store(true, Ordering::Relaxed);
    }

    /// What the hub asked for since, and how often.
    pub fn asked(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, usize>> {
        self.asked.paths.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn close(self) {
        self.bridge.close().await;
    }
}

async fn answer(State(asked): State<Arc<Asked>>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let turn = {
        let mut paths = asked.paths.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = paths.entry(path.clone()).or_default();
        *turn += 1;
        *turn
    };
    if asked.is_mad.load(Ordering::Relaxed) {
        return nonsense(turn);
    }
    let mut said = match path.as_str() {
        "/v1/shared" => json!({ "items": [
            { "area": NEW, "item": "1", "name": "Something new", "since": "2026-01-01T00:00:00Z" },
            { "area": "photos", "item": "2", "name": "An album", "since": "2026-01-01T00:00:00Z", "access": NEW },
        ] }),
        "/v1/people" => json!({ "items": [] }),
        "/v1/ready" | "/v1/changed" | "/v1/goodbye" => json!({ "thanks": true }),
        _ => return (StatusCode::NOT_IMPLEMENTED, "<h1>What?</h1>").into_response(),
    };
    add(&mut said, true);
    Json(said).into_response()
}

/// Something else each time, and none of it is of any use.
fn nonsense(turn: usize) -> Response {
    let json = |body: String| ([(CONTENT_TYPE, "application/json")], body).into_response();
    match turn % 9 {
        // A list that never ends.
        0 => json(json!({ "items": [], "next": "again" }).to_string()),
        1 => json(json!({ "items": [{ "id": null, "name": "\u{202e}\u{0}".repeat(1000), "kind": NEW }] }).to_string()),
        2 => json("[".repeat(200_000)),
        3 => (StatusCode::INTERNAL_SERVER_ERROR, "<h1>Error</h1>").into_response(),
        4 => json(r#"{"items":[{"id":"00000000-0000-0000-0000-000000000000","version":-1e400}]}"#.into()),
        5 => json(json!({ "items": vec![json!({ NEW: 1 }); 100_000] }).to_string()),
        6 => (StatusCode::IM_A_TEAPOT, Bytes::from_static(&[0xff, 0xfe, 0])).into_response(),
        7 => json("true".into()),
        _ => StatusCode::OK.into_response(),
    }
}
