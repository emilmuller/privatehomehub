//! A relay that a home runs itself, on a small server on the internet.
//!
//! Hubs and devices behind different routers find each other at a relay. If there is no direct way between them, it goes
//! on passing sealed packets on. The public ones are meant for trying things out, and may slow down or stop at any time.
//! This is the same program (`iroh-relay`), with what a home needs around it:
//!
//! - **It needs no domain name.** A public IP address is enough, because Let's Encrypt also makes certificates for those.
//!   They last six days, so the relay gets a new one every three.
//! - **It is only for whoever knows its address.** That ends in a secret, and everything else is not found. Hubs hand the address on to their own devices, to connected homes, and in links to meetings. This needs
//!   nothing that older homes don't have: to them it is an address like any other.
//!
//! It never sees what is in a packet, only who sends how much to whom, and from where.

mod certificate;
mod kept;
mod web;

use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use anyhow::Context;
use hyper::{server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use iroh_relay::{
    defaults::DEFAULT_RELAY_QUIC_PORT,
    server::{
        ClientRateLimit, QuicConfig, RelayUrls, Server, ServerConfig,
        http_server::{RelayService, RelayServiceWithNotify},
        streams::MaybeTlsStream,
    },
};
use rustls::version::TLS13;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Notify, Semaphore},
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

pub use crate::{
    certificate::LETS_ENCRYPT,
    kept::{known_address, new_secret},
};
use crate::{
    certificate::{Certificates, Challenge},
    kept::Kept,
    web::PATIENCE,
};

/// Everybody who has connected but not said yet what they want.
const ARRIVING: usize = 1024;

/// What one device or hub can send, in bytes for each second. That is enough for a video call and for photos, and one of
/// them can't take all that a small server has.
const EACH: u32 = 25_000_000;

pub struct Setup {
    /// How the internet knows this server: `203.0.113.5` or `relay.example.com`.
    pub host: String,
    /// What its address ends in. Without one, it makes one the first time.
    pub secret: Option<String>,
    /// Folder for the address and the certificate.
    pub data: PathBuf,
    pub listen: Listen,
    /// Who makes the certificate, see [`LETS_ENCRYPT`].
    pub certificates_from: String,
}

/// Where it listens. Hubs and Let's Encrypt only look at these ports, so something else is for tests, and for servers that
/// lead them elsewhere.
#[derive(Debug, Clone, Copy)]
pub struct Listen {
    /// TCP 443.
    pub web: SocketAddr,
    /// TCP 80. Let's Encrypt looks here whether the server belongs to whoever asks.
    pub plain: SocketAddr,
    /// UDP 7842. Hubs and devices see here how they look from outside, which they need for a direct way.
    pub mirror: SocketAddr,
}

impl Listen {
    /// The usual ports of every network that this computer is in.
    pub fn usual(on: std::net::IpAddr) -> Self {
        let at = |port| SocketAddr::new(on, port);
        Self { web: at(443), plain: at(80), mirror: at(DEFAULT_RELAY_QUIC_PORT) }
    }
}

/// A running relay. It ends when this is dropped.
pub struct Relay {
    address: String,
    web: SocketAddr,
    mirror: Option<SocketAddr>,
    work: JoinSet<anyhow::Result<()>>,
    _mirror: Server,
}

impl Relay {
    /// Gets a certificate if there is none yet, and lets others in.
    pub async fn start(setup: Setup) -> anyhow::Result<Self> {
        let kept = Kept::open(&setup.data, &setup.host, setup.secret)?;
        let challenge = Challenge::default();
        let plain = listen(setup.listen.plain).await?;
        let mut work = JoinSet::new();
        work.spawn(web::answer_plain(plain, challenge.clone()));
        let certificates = Certificates::open(kept, &setup.certificates_from, challenge).await?;
        work.spawn(certificates.clone().renew());
        Self::with(&setup.listen, certificates, work).await
    }

    async fn with(
        places: &Listen,
        certificates: Certificates,
        mut work: JoinSet<anyhow::Result<()>>,
    ) -> anyhow::Result<Self> {
        let tls = rustls::ServerConfig::builder_with_provider(hub_primitives::tls())
            .with_protocol_versions(&[&TLS13])?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(certificates.clone()));
        let listener = listen(places.web).await?;
        let web = listener.local_addr()?;
        let kept = certificates.kept();
        let address = match places.web.port() {
            // For tests, which take any port that is free.
            0 => kept::address(&format!("{}:{}", kept.host(), web.port()), kept.secret()),
            // Whoever listens somewhere else has something in front of it that leads the usual port here.
            _ => kept::address(kept.host(), kept.secret()),
        };
        let relay = RelayService::builder()
            .client_rx_ratelimit(ClientRateLimit::new(EACH.try_into()?))
            .relay_urls(RelayUrls::new([address.parse()?])?)
            .build()?;
        let mut quic = QuicConfig::new(places.mirror);
        quic.server_config = Some(tls.clone());
        let mut config = ServerConfig::default();
        config.quic = Some(quic);
        let mirror =
            Server::spawn(config).await.with_context(|| format!("UDP port {} can't be used", places.mirror.port()))?;
        work.spawn(let_in(listener, tls, relay, kept.secret().to_owned()));
        Ok(Self { address, web, mirror: mirror.quic_addr(), work, _mirror: mirror })
    }

    /// What hubs have to know to use it. Whoever knows it can use it too.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Where it really listens: for connections, and for those who look at themselves.
    pub fn listens(&self) -> (SocketAddr, Option<SocketAddr>) {
        (self.web, self.mirror)
    }

    /// Returns only if something goes wrong that it can't get over by itself.
    pub async fn run(mut self) -> anyhow::Result<()> {
        match self.work.join_next().await {
            Some(ended) => ended?,
            None => Ok(()),
        }
    }
}

async fn listen(on: SocketAddr) -> anyhow::Result<TcpListener> {
    TcpListener::bind(on).await.with_context(|| {
        format!("Port {} can't be used. Another program may be using it, or this needs administrator rights", on.port())
    })
}

async fn let_in(
    listener: TcpListener,
    tls: rustls::ServerConfig,
    relay: RelayService,
    secret: String,
) -> anyhow::Result<()> {
    let (tls, secret) = (TlsAcceptor::from(Arc::new(tls)), Arc::<str>::from(secret));
    let arriving = Arc::new(Semaphore::new(ARRIVING));
    loop {
        let Some(stream) = web::next(&listener).await else { continue };
        let Ok(room) = arriving.clone().try_acquire_owned() else { continue };
        let (tls, relay, secret) = (tls.clone(), relay.clone(), secret.clone());
        tokio::spawn(async move {
            // The relay looks after those who have arrived itself.
            _ = timeout(PATIENCE * 3, serve(stream, tls, relay, &secret)).await;
            drop(room);
        });
    }
}

async fn serve(stream: TcpStream, tls: TlsAcceptor, relay: RelayService, secret: &str) {
    let Ok(Ok(stream)) = timeout(PATIENCE, tls.accept(stream)).await else { return };
    let relay = RelayServiceWithNotify::new(relay, Arc::new(Notify::new()));
    let service = service_fn(|request| web::answer(request, &relay, secret));
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(PATIENCE);
    let connection = http.serve_connection(TokioIo::new(MaybeTlsStream::Tls(stream)), service).with_upgrades();
    if let Err(error) = connection.await {
        tracing::debug!(%error, "somebody went away");
    }
}
