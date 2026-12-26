//! The door for apps that are not at home.
//!
//! It is only there while the owner wants it, and only devices that signed in before and people with an invitation get
//! to it (`hub-away`). Behind it is the same web interface as at home, with the same encryption and the same sign-in.
//!
//! If the owner wants that too, people of the home get in with a browser that nobody knows. Until they have signed in,
//! they are at another door, where they find nothing but that. It says nothing about the home, not even its name.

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
use hub_away::{DeviceName, Door, Porter, Reach, Relays, Visit};
use hub_live::{Live, To};
use hub_primitives::ed25519_public;
use hub_protocol::{AWAY, Bytes, FromAnywhere, NewWay, Place, RemoteAccess, WayHome, passkeys::PAGE};
use hub_vault::{DEVICES, Vault};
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

use crate::{app::App, relay::Relay};

/// The hub learns within a few seconds how it looks from outside, bit by bit. Devices only have to hear the end of it.
const SETTLING: Duration = Duration::from_secs(2);

/// How often to look for browsers that somebody has closed.
const LOOKS_FOR_BROWSERS: Duration = Duration::from_secs(60);

/// A device that says it wants to talk has to do so within this time.
const HANDSHAKE: Duration = Duration::from_secs(20);

pub fn router() -> Router<App> {
    Router::new().route("/hub/away", get(who).put(switch)).route("/hub/way", put(way))
}

async fn who(
    State(away): State<Away>,
    State(vault): State<Vault>,
    State(relay): State<Relay>,
    _: SignedIn,
) -> Result<Json<RemoteAccess>, ApiError> {
    Ok(Json(RemoteAccess { who: vault.from_anywhere().await?, page: away.page(), relay: relay.in_use() }))
}

async fn switch(
    State(away): State<Away>,
    _: Administrator,
    Json(who): Json<FromAnywhere>,
) -> Result<StatusCode, ApiError> {
    away.switch(who).await?;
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
    /// What is behind the doors. Only there while the hub runs.
    behind: Option<Behind>,
    door: Option<Door>,
    /// Everybody who came in. They have to go when the door is closed.
    work: JoinSet<()>,
}

#[derive(Clone)]
pub struct Behind {
    pub door: Router,
    /// The one for browsers that nobody knows.
    pub for_browsers: Router,
}

impl Away {
    pub fn new(secret: [u8; 32], reach: Reach, tls: Arc<ServerConfig>, vault: Vault, live: Live) -> Self {
        Self(Arc::new(Inner { secret, reach, tls: tls.into(), vault, live, state: Mutex::default() }))
    }

    /// What the hub is called on the internet, whether it can be reached there now or not.
    pub fn name(&self) -> [u8; 32] {
        ed25519_public(&self.0.secret)
    }

    /// Where browsers sign in. The page only has to be told of relays that are not the usual ones.
    fn page(&self) -> String {
        let Reach::Internet { relays, .. } = &self.0.reach else { return PAGE.into() };
        let Relays::Own(relays) = relays.now() else { return PAGE.into() };
        let relays: Vec<String> = relays.iter().map(|relay| format!("relay={relay}")).collect();
        format!("{PAGE}#{}", relays.join("&"))
    }

    /// Opens the door if the owner wants that.
    pub async fn start(&self, behind: Behind) -> anyhow::Result<()> {
        let mut state = self.0.state.lock().await;
        state.behind = Some(behind);
        let who = self.0.vault.from_anywhere().await?;
        if who.on {
            // Without it everything at home still works.
            if let Err(error) = self.open(&mut state, who.browsers).await {
                tracing::warn!("Nobody can reach the hub from outside: {error:#}");
            }
        }
        Ok(())
    }

    async fn switch(&self, who: FromAnywhere) -> anyhow::Result<()> {
        let mut state = self.0.state.lock().await;
        if who.on {
            self.open(&mut state, who.browsers).await?;
        } else {
            close(&mut state).await;
        }
        // Everybody hears of this and asks for the way.
        self.0.vault.set_from_anywhere(who).await?;
        if !(who.on && who.browsers) {
            end_browsers(&self.0.vault, &self.0.live, true).await?;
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

    async fn open(&self, state: &mut Inside, for_browsers: bool) -> anyhow::Result<()> {
        if let Some(door) = &state.door {
            door.lets_strangers_sign_in(for_browsers);
            return Ok(());
        }
        let behind = state.behind.clone().context("the hub is stopping")?;
        let porter = Arc::new(Doorman(self.0.vault.clone()));
        let (door, visits) = Door::open(&self.0.secret, self.0.reach.clone(), porter).await?;
        door.lets_strangers_sign_in(for_browsers);
        state.work.spawn(welcome(visits, self.0.tls.clone(), behind));
        let (vault, live) = (self.0.vault.clone(), self.0.live.clone());
        state.work.spawn(async move {
            loop {
                if let Err(error) = end_browsers(&vault, &live, false).await {
                    tracing::warn!(%error, "browsers that nobody uses could not be signed out");
                }
                tokio::time::sleep(LOOKS_FOR_BROWSERS).await;
            }
        });
        let (moved, live) = (door.moved(), self.0.live.clone());
        state.work.spawn(async move {
            loop {
                moved.notified().await;
                tokio::time::sleep(SETTLING).await;
                live.tell(To::Everyone, AWAY);
            }
        });
        state.door = Some(door);
        Ok(())
    }
}

/// Signs out the browsers that nobody uses any more, or `all` of them.
async fn end_browsers(vault: &Vault, live: &Live, all: bool) -> anyhow::Result<()> {
    for owner in vault.end_browsers(all).await? {
        for user in vault.who_sees_devices_of(owner).await? {
            live.tell(To::User(user), DEVICES);
        }
    }
    Ok(())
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
async fn welcome(mut visits: mpsc::Receiver<Visit>, tls: TlsAcceptor, behind: Behind) {
    let mut guests = JoinSet::new();
    loop {
        tokio::select! {
            visit = visits.recv() => match visit {
                Some(visit) => {
                    let router = if visit.is_known { &behind.door } else { &behind.for_browsers };
                    guests.spawn(serve(visit, tls.clone(), router.clone()))
                }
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
