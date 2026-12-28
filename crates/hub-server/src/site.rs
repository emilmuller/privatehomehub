//! The app in a browser, on whatever computer somebody has at hand.
//!
//! The hub serves the page behind the same door as it does for apps that somebody else made ([`hub_apps`]), at the address
//! that leads there from the internet. The page is the same for everybody and says nothing about the home. It comes back
//! over a WebSocket ([`hub_web_way`]), which carries what every app says to the hub.
//!
//! Until somebody has signed in on it, a page gets to nothing but that.

use std::{
    convert::Infallible,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State, WebSocketUpgrade, ws::WebSocket},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{any, get},
};
use hub_live::Live;
use hub_vault::Vault;
use hub_web::{
    ApiError,
    visitors::{Visit, Visitors, place},
};
use hub_web_pages::Pages;
use hub_web_way::{Limits, PATH, Stream, Who, receive};
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use parking_lot::{Mutex, RwLock};
use rustls::ServerConfig;
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use crate::{
    app::App,
    approvals,
    auth::{self, InBrowser},
    front::Front,
    sign_ins::devices_changed,
};

/// How often to look for browsers that somebody has closed.
const LOOKS_FOR_BROWSERS: Duration = Duration::from_secs(60);

/// Pages on which nobody has signed in yet, at the same time.
const STRANGERS: usize = 64;
const STRANGERS_FROM_ONE_PLACE: usize = 8;
/// Longer than a code is good for.
const SIGNS_IN_WITHIN: Duration = Duration::from_secs(12 * 60);
const FOR_STRANGERS: Limits = Limits { streams: 16, room: 4 << 20 };

const FOR_DEVICES: Limits = Limits { streams: 128, room: 64 << 20 };

/// More than one message of a page ever has.
const MESSAGE: usize = 256 * 1024;

/// What a browser may do with the page. All of it comes from the hub, and no other page can show it.
const PAGE_MAY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; \
                        img-src 'self' blob: data:; media-src blob:; connect-src 'self'; base-uri 'none'; \
                        form-action 'none'; frame-ancestors 'none'";

#[derive(Clone)]
pub struct Site(Arc<Inner>);

struct Inner {
    /// Where the files of the page are. Not everybody who builds the hub also builds that.
    page: Option<PathBuf>,
    /// The files, while browsers may come.
    pages: RwLock<Option<Arc<Pages>>>,
    tls: TlsAcceptor,
    vault: Vault,
    live: Live,
    is_on: AtomicBool,
    /// Browsers on other devices at home come through there.
    front: Front,
    /// Everything that is open now ends with this.
    open: Mutex<CancellationToken>,
    strangers: Visitors,
}

/// What is behind the page.
#[derive(Clone)]
struct Behind {
    site: Site,
    everything: Router,
    for_strangers: Router,
}

impl Site {
    pub fn new(page: Option<PathBuf>, tls: Arc<ServerConfig>, vault: Vault, live: Live, front: Front) -> Self {
        let (pages, is_on, open) = Default::default();
        let strangers = Visitors::new(STRANGERS, STRANGERS_FROM_ONE_PLACE);
        Self(Arc::new(Inner { page, pages, tls: tls.into(), vault, live, is_on, front, open, strangers }))
    }

    /// Whether the hub has the page at all.
    pub fn is_there(&self) -> bool {
        self.0.page.is_some()
    }

    /// Lets browsers in if an administrator wants that.
    pub async fn start(&self) -> anyhow::Result<()> {
        self.let_in(self.0.vault.from_anywhere().await?.browsers).await;
        tokio::spawn(end_closed(Arc::downgrade(&self.0)));
        Ok(())
    }

    /// When they may not come any more, everybody who is there has to go.
    pub async fn switch(&self, is_on: bool) -> anyhow::Result<()> {
        self.let_in(is_on).await;
        if !is_on {
            self.stop();
            self.0.end_browsers(true).await?;
        }
        Ok(())
    }

    async fn let_in(&self, is_on: bool) {
        let pages = match self.0.page.clone().filter(|_| is_on) {
            Some(page) => match tokio::task::spawn_blocking(move || Pages::read(&page, PAGE_MAY)).await {
                Ok(Ok(pages)) => Some(pages.into()),
                Ok(Err(error)) => {
                    tracing::error!(%error, "the page for browsers cannot be read");
                    None
                }
                Err(_) => None,
            },
            None => None,
        };
        self.0.front.for_browsers(pages.is_some()).await;
        *self.0.pages.write() = pages;
        self.0.is_on.store(is_on, Relaxed);
    }

    pub fn stop(&self) {
        std::mem::take(&mut *self.0.open.lock()).cancel();
    }

    /// `everything` is what the hub has for its own apps.
    pub fn router(&self, app: &App, everything: Router) -> Router {
        let for_strangers = Router::new()
            .nest("/v1", auth::for_strangers().merge(approvals::for_strangers()))
            .fallback(async || ApiError::not_found())
            .layer(DefaultBodyLimit::max(64 * 1024))
            .with_state(app.clone());
        let behind = Behind { site: self.clone(), everything, for_strangers };
        Router::new()
            .route(PATH, any(come))
            .with_state(behind)
            // Programs for calendars ask at the same address, in their own way.
            .route("/", get(offer).with_state(self.clone()))
            .fallback_service(get(offer).with_state(self.clone()))
            .layer(middleware::from_fn_with_state(self.clone(), if_on))
    }
}

impl Inner {
    /// Signs out the browsers that nobody uses any more, or `all` of them.
    async fn end_browsers(&self, all: bool) -> anyhow::Result<()> {
        for owner in self.vault.end_browsers(all).await? {
            devices_changed(&self.vault, &self.live, owner).await?;
        }
        Ok(())
    }

    /// Whether whoever is at the other end may come in, or still may.
    async fn lets_in(&self, who: Who) -> bool {
        match who {
            Who::SignsIn => true,
            Who::Device(name) => {
                let known = self.vault.knows_browser(&name).await;
                known.inspect_err(|error| tracing::error!(%error, "the hub cannot look up a browser")).unwrap_or(false)
            }
        }
    }
}

async fn end_closed(site: std::sync::Weak<Inner>) {
    while let Some(site) = site.upgrade() {
        if let Err(error) = site.end_browsers(false).await {
            tracing::warn!(%error, "browsers that nobody uses could not be signed out");
        }
        drop(site);
        sleep(LOOKS_FOR_BROWSERS).await;
    }
}

/// In front of the page and everything that belongs to it.
async fn if_on(State(site): State<Site>, request: Request, next: Next) -> Response {
    if site.0.is_on.load(Relaxed) {
        return next.run(request).await;
    }
    says("Browser access is off. An administrator can turn it on in the app.")
}

async fn offer(State(site): State<Site>, address: Uri, asks: HeaderMap) -> Response {
    let Some(pages) = site.0.pages.read().clone() else {
        return says("This hub was built without the web app.");
    };
    let mut response = pages.offer(address.path().trim_start_matches('/'), &asks).await;
    let always_encrypted = HeaderValue::from_static("max-age=31536000");
    response.headers_mut().insert(header::STRICT_TRANSPORT_SECURITY, always_encrypted);
    response
}

/// A page with one sentence, in place of the app.
fn says(what: &str) -> Response {
    let page = format!(
        "<!doctype html><html lang=\"en\"><meta name=\"viewport\" content=\"width=device-width\"><title>Private Home \
         Hub</title><style>:root{{color-scheme:light dark}}body{{display:grid;place-content:center;min-height:90vh;\
         padding:0 24px;text-align:center;font:17px/1.5 system-ui,sans-serif}}</style><p>{what}</p></html>"
    );
    (StatusCode::NOT_FOUND, Html(page)).into_response()
}

/// A page opens its WebSocket.
async fn come(
    State(behind): State<Behind>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let place = place(from, &headers);
    let Some(visit) = behind.site.0.strangers.enter(place) else {
        return (StatusCode::TOO_MANY_REQUESTS, "Too many attempts. Please wait a moment and try again.")
            .into_response();
    };
    let closes = behind.site.0.open.lock().clone();
    upgrade.max_message_size(MESSAGE).max_frame_size(MESSAGE).on_upgrade(async move |web_socket| {
        _ = closes.run_until_cancelled(serve(web_socket, behind, place, visit)).await;
    })
}

async fn serve(web_socket: WebSocket, behind: Behind, place: IpAddr, visit: Visit) {
    let site = &behind.site.0;
    let limits = |who| if who == Who::SignsIn { FOR_STRANGERS } else { FOR_DEVICES };
    let received = receive(web_socket, &site.tls, limits, async |who| site.lets_in(who).await).await;
    let (who, mut streams) = match received {
        Ok(received) => received,
        Err(error) => return tracing::debug!(%error, "a browser did not get in"),
    };
    let router = if who == Who::SignsIn { &behind.for_strangers } else { &behind.everything };
    let mut open = JoinSet::new();
    let serves = async {
        loop {
            tokio::select! {
                stream = streams.next() => match stream {
                    Some(stream) if site.lets_in(who).await => {
                        open.spawn(answer(stream, router.clone(), SocketAddr::new(place, 0)));
                    }
                    _ => return,
                },
                Some(_) = open.join_next() => {}
            }
        }
    };
    match who {
        Who::SignsIn => {
            _ = timeout(SIGNS_IN_WITHIN, serves).await;
            drop(visit);
        }
        Who::Device(_) => {
            drop(visit);
            serves.await;
        }
    }
}

/// Each stream has one request.
async fn answer(stream: Stream, router: Router, from: SocketAddr) {
    let service = service_fn(move |request: hyper::Request<Incoming>| {
        let mut request = request.map(Body::new);
        request.extensions_mut().insert(ConnectInfo(from));
        request.extensions_mut().insert(InBrowser);
        let answer = router.clone().oneshot(request);
        async move { Ok::<_, Infallible>(answer.await.unwrap_or_else(|never| match never {})) }
    });
    let served = http1::Builder::new().timer(TokioTimer::new()).serve_connection(TokioIo::new(stream), service).await;
    if let Err(error) = served {
        tracing::debug!(%error, "a browser went away");
    }
}
