//! The door for apps that are not at home.
//!
//! It is only there while the owner wants it, and only devices that signed in before and people with an invitation get
//! to it (`hub-away`). Behind it is the same web interface as at home, with the same encryption and the same sign-in.

use std::{convert::Infallible, net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Context;
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, State},
    http::{Request, StatusCode},
    routing::{get, put},
};
use futures::{FutureExt, future::BoxFuture};
use hub_apps::Apps;
use hub_away::{DeviceName, Door, Porter, Reach, Visit};
use hub_live::{Live, To};
use hub_protocol::{AWAY, Bytes, FromAnywhere, NewWay, Place, RemoteAccess, WayHome};
use hub_vault::Vault;
use hub_web::{Administrator, ApiError, SignedIn};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto::Builder,
};
use rustls::ServerConfig;
use tokio::{sync::Mutex, sync::mpsc, task::JoinSet};
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

use crate::{app::App, front::Front, relay::Relay, site::Site};

/// The hub learns within a few seconds how it looks from outside, bit by bit. Devices only have to hear the end of it.
const SETTLING: Duration = Duration::from_secs(2);

/// A device that says it wants to talk has to do so within this time.
const HANDSHAKE: Duration = Duration::from_secs(20);

pub fn router() -> Router<App> {
    Router::new().route("/hub/away", get(who).put(switch)).route("/hub/way", put(way))
}

async fn who(
    State(apps): State<Apps>,
    State(vault): State<Vault>,
    State(site): State<Site>,
    State(relay): State<Relay>,
    State(front): State<Front>,
    _: SignedIn,
) -> Result<Json<RemoteAccess>, ApiError> {
    Ok(Json(RemoteAccess {
        who: vault.from_anywhere().await?,
        has_page: site.is_there(),
        page: apps.public_address(),
        here: Some(apps.address_here()),
        at_home: front.addresses(),
        relay: relay.in_use(),
    }))
}

async fn switch(
    State(away): State<Away>,
    State(site): State<Site>,
    State(vault): State<Vault>,
    _: Administrator,
    Json(who): Json<FromAnywhere>,
) -> Result<StatusCode, ApiError> {
    away.switch(who.on).await?;
    site.switch(who.browsers).await?;
    // Everybody hears of this and asks for the way.
    vault.set_from_anywhere(who).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A device says what it is called on the network, and hears how to find the hub when it is not at home.
async fn way(
    State(away): State<Away>,
    State(vault): State<Vault>,
    me: SignedIn,
    Json(NewWay { device }): Json<NewWay>,
) -> Result<Json<WayHome>, ApiError> {
    vault.goes_by(&me, &endpoint(&device)?).await?;
    Ok(Json(WayHome { place: away.place().await }))
}

pub fn endpoint(name: &Bytes) -> Result<DeviceName, ApiError> {
    name.0.as_slice().try_into().map_err(|_| ApiError::bad_request("The name of the device is not valid"))
}

#[derive(Clone)]
pub struct Away(Arc<Inner>);

struct Inner {
    secret: [u8; 32],
    reach: Reach,
    tls: TlsAcceptor,
    vault: Vault,
    live: Live,
    state: Mutex<Inside>,
}

#[derive(Default)]
struct Inside {
    /// What is behind the door. Only there while the hub runs.
    behind: Option<Router>,
    door: Option<Door>,
    /// Everybody who came in. They have to go when the door is closed.
    work: JoinSet<()>,
}

impl Away {
    pub fn new(secret: [u8; 32], reach: Reach, tls: Arc<ServerConfig>, vault: Vault, live: Live) -> Self {
        Self(Arc::new(Inner { secret, reach, tls: tls.into(), vault, live, state: Mutex::default() }))
    }

    /// Opens the door if the owner wants that.
    pub async fn start(&self, behind: Router) -> anyhow::Result<()> {
        let mut state = self.0.state.lock().await;
        state.behind = Some(behind);
        // Without it everything at home still works.
        if self.0.vault.from_anywhere().await?.on
            && let Err(error) = self.open(&mut state).await
        {
            tracing::warn!("Nobody can reach the hub from outside: {error:#}");
        }
        Ok(())
    }

    async fn switch(&self, is_on: bool) -> anyhow::Result<()> {
        let mut state = self.0.state.lock().await;
        if is_on {
            self.open(&mut state).await?;
        } else {
            close(&mut state).await;
        }
        Ok(())
    }

    pub async fn stop(&self) {
        let mut state = self.0.state.lock().await;
        state.behind = None;
        close(&mut state).await;
    }

    /// Where devices find the hub. Nothing if the owner does not want them to.
    pub async fn place(&self) -> Option<Place> {
        self.0.state.lock().await.door.as_ref().map(Door::place)
    }

    async fn open(&self, state: &mut Inside) -> anyhow::Result<()> {
        if state.door.is_some() {
            return Ok(());
        }
        let behind = state.behind.clone().context("the hub is stopping")?;
        let porter = Arc::new(Doorman(self.0.vault.clone()));
        let (door, visits) = Door::open(&self.0.secret, self.0.reach.clone(), porter).await?;
        state.work.spawn(welcome(visits, self.0.tls.clone(), behind));
        let (moved, live) = (door.moved(), self.0.live.clone());
        state.work.spawn(async move {
            loop {
                moved.notified().await;
                tokio::time::sleep(SETTLING).await;
                live.tell(To::Everyone, AWAY);
            }
        });
        let online = door.online();
        state.work.spawn(async move {
            online.await;
            tracing::info!("Remote access works: the hub is connected to a relay");
        });
        state.door = Some(door);
        Ok(())
    }
}

async fn close(state: &mut Inside) {
    state.work.shutdown().await;
    if let Some(door) = state.door.take() {
        door.close().await;
    }
}

struct Doorman(Vault);

impl Porter for Doorman {
    fn knows(&self, device: DeviceName) -> BoxFuture<'_, bool> {
        async move {
            let known = self.0.knows(&device).await;
            known
                .inspect_err(|error| tracing::error!(%error, "the hub cannot look up who is at the door"))
                .unwrap_or(false)
        }
        .boxed()
    }
}

/// Serves everybody who comes, until the door is closed.
async fn welcome(mut visits: mpsc::Receiver<Visit>, tls: TlsAcceptor, router: Router) {
    let mut guests = JoinSet::new();
    loop {
        tokio::select! {
            visit = visits.recv() => match visit {
                Some(visit) => guests.spawn(serve(visit, tls.clone(), router.clone())),
                None => return,
            },
            Some(_) = guests.join_next() => continue,
        };
    }
}

async fn serve(visit: Visit, tls: TlsAcceptor, router: Router) {
    // Where a device really is says nothing, because everybody behind a relay comes from the same address.
    let from: SocketAddr = hub_away::stand_in(&visit.device);
    let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE, tls.accept(visit.stream)).await else { return };
    tracing::info!("A signed-in device connected with Remote access");
    let service = service_fn(move |request: Request<Incoming>| {
        let mut request = request.map(Body::new);
        request.extensions_mut().insert(ConnectInfo(from));
        // For calls, whose packets come next to the requests.
        request.extensions_mut().insert(visit.flows.clone());
        let answer = router.clone().oneshot(request);
        async move { Ok::<_, Infallible>(answer.await.unwrap_or_else(|never| match never {})) }
    });
    let mut http = Builder::new(TokioExecutor::new());
    // The same as at home, see `Hub::start`.
    http.http2().initial_connection_window_size(8 << 20);
    if let Err(error) = http.serve_connection(TokioIo::new(stream), service).await {
        tracing::debug!(%error, "a device that is not at home went away");
    }
}
