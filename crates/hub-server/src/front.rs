//! Where the hub answers browsers itself, see [`hub_entrance`]. This is only open while somebody has a use for it: while
//! people may sign in with a browser, or while an address leads there.

use std::{
    future::ready,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use axum::{Router, extract::Request, middleware::map_request};
use axum_server::Handle;
use hub_entrance::Entrance;
use hub_web_address::AtHome;
use hyper_util::rt::TokioTimer;
use tokio::sync::Mutex;

/// Whoever connects says what they want within this time.
const PATIENCE: Duration = Duration::from_secs(20);

/// Cheap to clone.
#[derive(Clone)]
pub struct Front(Arc<Inner>);

struct Inner {
    listen: SocketAddr,
    entrance: Entrance,
    at_home: AtHome,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// What browsers find. Only there while the hub runs.
    behind: Option<Router>,
    for_browsers: bool,
    for_address: bool,
    open: Option<Handle<SocketAddr>>,
}

impl Front {
    pub fn new(listen: SocketAddr, entrance: Entrance, at_home: AtHome) -> Self {
        Self(Arc::new(Inner { listen, entrance, at_home, state: Mutex::default() }))
    }

    pub fn entrance(&self) -> &Entrance {
        &self.0.entrance
    }

    pub async fn start(&self, behind: Router) {
        let mut state = self.0.state.lock().await;
        state.behind = Some(behind);
        self.0.adjust_and_note(&mut state).await;
    }

    pub async fn stop(&self) {
        let mut state = self.0.state.lock().await;
        state.behind = None;
        self.0.adjust_and_note(&mut state).await;
    }

    /// Somebody at home may sign in with a browser.
    pub async fn for_browsers(&self, is_needed: bool) {
        let mut state = self.0.state.lock().await;
        state.for_browsers = is_needed;
        self.0.adjust_and_note(&mut state).await;
    }

    /// An address on the internet leads here, or something at home that has one.
    pub async fn for_address(&self, is_needed: bool) -> anyhow::Result<()> {
        let mut state = self.0.state.lock().await;
        state.for_address = is_needed;
        self.0.adjust(&mut state).await
    }

    pub fn port(&self) -> u16 {
        self.0.at_home.port().unwrap_or(self.0.listen.port())
    }

    /// Whether nobody but the hub's own computer gets there, whatever a router does.
    pub fn is_only_here(&self) -> bool {
        self.0.listen.ip().is_loopback()
    }

    /// Where browsers on the network at home find the hub, best guess first. Nothing while it isn't open.
    pub fn addresses(&self) -> Vec<String> {
        if self.0.at_home.port().is_some() { self.will_be_at() } else { vec![] }
    }

    /// The same for as soon as it is open.
    pub fn will_be_at(&self) -> Vec<String> {
        let port = self.port();
        self.places().iter().map(|ip| format!("https://{ip}:{port}")).collect()
    }

    /// Where the computer with the hub is on the network at home.
    pub fn on_the_network(&self) -> Option<String> {
        self.places().first().map(ToString::to_string)
    }

    fn places(&self) -> Vec<IpAddr> {
        match self.0.listen.ip() {
            ip if ip.is_unspecified() => hub_entrance::here().into_iter().map(IpAddr::V4).collect(),
            ip if ip.is_loopback() => vec![],
            ip => vec![ip],
        }
    }
}

impl Inner {
    /// Everything else in the hub works without it.
    async fn adjust_and_note(&self, state: &mut State) {
        if let Err(error) = self.adjust(state).await {
            tracing::warn!("Browsers on other devices at home can't reach the hub: {error:#}");
        }
    }

    async fn adjust(&self, state: &mut State) -> anyhow::Result<()> {
        let behind = state.behind.clone().filter(|_| state.for_browsers || state.for_address);
        match (behind, &state.open) {
            (Some(behind), None) => state.open = Some(self.open(behind)?),
            (None, Some(open)) => {
                self.at_home.set(None);
                open.shutdown();
                state.open = None;
            }
            _ => {}
        }
        Ok(())
    }

    fn open(&self, behind: Router) -> anyhow::Result<Handle<SocketAddr>> {
        let wanted = self.listen;
        let listener = std::net::TcpListener::bind(wanted)
            .with_context(|| format!("Another program on the hub's computer uses port {}", wanted.port()))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        // A router may let all visitors come from its own address. So nobody can say here that they are somebody else.
        let entrance = self.entrance.clone();
        let behind = behind.layer(map_request(move |mut request: Request| {
            if entrance.is_open() {
                request.headers_mut().remove("x-forwarded-for");
            }
            ready(request)
        }));
        let handle = Handle::new();
        let mut server = axum_server::from_tcp(listener)?.acceptor(self.entrance.clone()).handle(handle.clone());
        server.http_builder().http1().timer(TokioTimer::new()).header_read_timeout(PATIENCE);
        let serves = server.serve(behind.into_make_service_with_connect_info::<SocketAddr>());
        tokio::spawn(async move {
            if let Err(error) = serves.await {
                tracing::error!(%error, "the hub no longer answers browsers");
            }
        });
        self.at_home.set(Some(port));
        Ok(handle)
    }
}
