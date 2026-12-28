//! Lets browsers in that come straight to the hub, without a tunnel or another company on the way.
//!
//! - [`Entrance`] answers them with HTTPS, on a port of its own. From the network at home and over a VPN it always does.
//!   Visitors from the internet get an answer only while an administrator wants that, and only at the right address.
//! - [`forward`] asks the router at home to let them through.
//! - [`Kept`] is what the hub has to know again after it was started anew: its certificates.
//!
//! What browsers find behind it is up to the hub. Who they are is not decided here either.

mod kept;
mod network;
mod own;
mod router;

use std::{io, net::IpAddr, pin::Pin, sync::Arc, time::Duration};

use axum_server::accept::Accept;
use hub_certificates::{ACME, Handshake};
use parking_lot::{Mutex, RwLock};
use rustls::{
    ServerConfig,
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use tokio::{
    net::TcpStream,
    time::{Instant, timeout_at},
};
use tokio_rustls::{LazyConfigAcceptor, server::TlsStream};

pub use kept::Kept;
pub use network::{gateway, here, is_at_home, is_public};
pub use router::{Refusal, Router, WEB, close, forward};

/// Whoever connects says what they want within this time.
const PATIENCE: Duration = Duration::from_secs(10);

/// Decides who gets an answer, and with which certificate. Cheap to clone.
#[derive(Clone)]
pub struct Entrance(Arc<Inner>);

struct Inner {
    kept: Mutex<Kept>,
    /// What this hub is called at home, such as `homehub-1a2b3c4d.local`.
    names: Vec<String>,
    /// For the network at home. Made when somebody comes from there.
    own: Mutex<Option<Arc<CertifiedKey>>>,
    public: RwLock<Option<Public>>,
    handshake: Handshake,
}

/// How the internet gets here.
struct Public {
    host: String,
    /// Whoever is at home and enters the public address comes back from there.
    router: Option<IpAddr>,
    certificate: Arc<CertifiedKey>,
}

/// Always the same one, whatever it is that somebody says.
#[derive(Debug)]
struct Only(Arc<CertifiedKey>);

impl ResolvesServerCert for Only {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

impl Entrance {
    pub fn new(kept: Kept, names: Vec<String>) -> Self {
        let (own, public, handshake) = Default::default();
        Self(Arc::new(Inner { kept: Mutex::new(kept), names, own, public, handshake }))
    }

    /// What it keeps, for whoever gets the certificate for the address on the internet.
    pub fn kept<T>(&self, look: impl FnOnce(&mut Kept) -> T) -> T {
        look(&mut self.0.kept.lock())
    }

    /// Shows whoever makes certificates that the address leads here.
    pub fn handshake(&self) -> Handshake {
        self.0.handshake.clone()
    }

    /// Lets visitors from the internet in at this address, or nobody anymore. `router` is the one at home.
    pub fn open(&self, host: &str, router: Option<IpAddr>, certificate: CertifiedKey) {
        let host = host.to_ascii_lowercase();
        *self.0.public.write() = Some(Public { host, router, certificate: Arc::new(certificate) });
    }

    pub fn close(&self) {
        *self.0.public.write() = None;
    }

    /// Whether visitors from the internet come in here. Then nobody is in between who could speak for them.
    pub fn is_open(&self) -> bool {
        self.0.public.read().is_some()
    }

    /// The certificate for somebody at `from` who wants to get to `name` here. An address without a name comes with none.
    /// Whoever doesn't get one learns nothing, not even that there is a hub.
    fn choose(&self, from: IpAddr, here: IpAddr, name: Option<&str>) -> Option<Arc<CertifiedKey>> {
        if let Some(public) = &*self.0.public.read() {
            let is_meant = match name {
                Some(name) => name.eq_ignore_ascii_case(&public.host),
                None => public.host.parse::<IpAddr>().is_ok() && (is_public(from) || public.router == Some(from)),
            };
            if is_meant {
                return Some(public.certificate.clone());
            }
        }
        if !is_at_home(from) {
            return None;
        }
        // Also for a proxy that asks for any other name.
        let mut kept = self.0.kept.lock();
        let mut own = self.0.own.lock();
        if own.is_none() || !kept.is_for(here) {
            let made = kept.for_home(here, &self.0.names);
            let made = made.inspect_err(|error| tracing::warn!("Browsers at home can't reach the hub: {error:#}"));
            *own = Some(Arc::new(made.ok()?));
        }
        own.clone()
    }

    async fn greet(&self, stream: TcpStream) -> io::Result<TlsStream<TcpStream>> {
        let ends_at = Instant::now() + PATIENCE;
        let (from, here) = (stream.peer_addr()?.ip().to_canonical(), stream.local_addr()?.ip().to_canonical());
        let greeting = LazyConfigAcceptor::new(rustls::server::Acceptor::default(), stream);
        let greeting = timeout_at(ends_at, greeting).await??;
        let hello = greeting.client_hello();
        let asks_for_proof = hello.alpn().is_some_and(|mut all| all.any(|protocol| protocol == ACME));
        let (certificate, protocol) = if asks_for_proof {
            (self.0.handshake.certificate(), ACME)
        } else {
            (self.choose(from, here, hello.server_name()), &b"http/1.1"[..])
        };
        let Some(certificate) = certificate else {
            tracing::debug!(%from, "a stranger at the web port");
            return Err(io::ErrorKind::PermissionDenied.into());
        };
        let config = Arc::new(config(certificate, protocol).map_err(io::Error::other)?);
        timeout_at(ends_at, greeting.into_stream(config)).await?
    }
}

fn config(certificate: Arc<CertifiedKey>, protocol: &[u8]) -> Result<ServerConfig, rustls::Error> {
    let config = ServerConfig::builder_with_provider(hub_primitives::tls().into())
        .with_safe_default_protocol_versions()?
        .with_no_client_auth();
    let mut config = config.with_cert_resolver(Arc::new(Only(certificate)));
    config.alpn_protocols = vec![protocol.to_vec()];
    Ok(config)
}

impl<S: Send + 'static> Accept<TcpStream, S> for Entrance {
    type Stream = TlsStream<TcpStream>;
    type Service = S;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, S)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let this = self.clone();
        Box::pin(async move { Ok((this.greet(stream).await?, service)) })
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use hub_certificates::Certificate;
    use rustls::{
        ClientConfig, RootCertStore,
        pki_types::{CertificateDer, ServerName, pem::PemObject},
    };
    use tokio::net::TcpListener;
    use tokio_rustls::TlsConnector;

    use super::*;

    const NAME: &str = "homehub-1a2b3c4d.local";

    fn entrance() -> (Entrance, tempfile::TempDir) {
        let folder = tempfile::tempdir().unwrap();
        (Entrance::new(Kept::open(folder.path().join("web.json")), vec![NAME.into()]), folder)
    }

    fn certificate(host: &str) -> CertifiedKey {
        let made = rcgen::generate_simple_self_signed([host.to_owned()]).unwrap();
        let (chain, key) = (made.cert.pem(), made.signing_key.serialize_pem());
        Certificate { host: host.into(), made: jiff::Timestamp::now(), chain, key }.read().unwrap()
    }

    #[test]
    fn strangers_learn_nothing() {
        let (entrance, _folder) = entrance();
        let [home, router, stranger] = ["192.168.1.7", "192.168.1.1", "203.0.113.9"].map(|ip| ip.parse().unwrap());
        let here = "192.168.1.2".parse().unwrap();
        let gets = |from, name: Option<&str>| {
            entrance.choose(from, here, name).map(|certificate| certificate.cert[0].to_vec())
        };
        let own = gets(home, None).unwrap();
        assert_eq!(gets(home, Some(NAME)), Some(own.clone()));
        assert!(gets(stranger, None).is_none() && gets(stranger, Some(NAME)).is_none());

        let public = certificate("home.example.com");
        let its = Some(public.cert[0].to_vec());
        entrance.open("Home.example.com", Some(router), public);
        assert_eq!(gets(stranger, Some("home.example.com")), its);
        assert_eq!(gets(home, Some("home.example.com")), its);
        assert_eq!(gets(home, None), Some(own.clone()));
        // Those who only try addresses.
        assert!(gets(stranger, None).is_none() && gets(stranger, Some("other.example.com")).is_none());

        let public = certificate("203.0.113.5");
        let its = Some(public.cert[0].to_vec());
        entrance.open("203.0.113.5", Some(router), public);
        assert!(gets(stranger, None) == its && gets(router, None) == its);
        assert_eq!(gets(home, None), Some(own));
        entrance.close();
        assert!(gets(stranger, None).is_none());
    }

    #[tokio::test]
    async fn devices_at_home_can_trust_it() {
        let (entrance, folder) = entrance();
        let authority = entrance.kept(|kept| kept.authority(&[NAME.into()])).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let serves = entrance.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let serves = serves.clone();
                tokio::spawn(async move { serves.greet(stream).await });
            }
        });
        let mut trusts = RootCertStore::empty();
        trusts.add(CertificateDer::from_pem_slice(authority.as_bytes()).unwrap()).unwrap();
        let config = ClientConfig::builder_with_provider(hub_primitives::tls().into())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(trusts)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(config));
        let reaches = async |name: &'static str| {
            let stream = TcpStream::connect(address).await.unwrap();
            connector.connect(ServerName::try_from(name).unwrap(), stream).await.is_ok()
        };
        assert!(reaches("127.0.0.1").await && reaches(NAME).await);
        assert!(!reaches("192.168.1.2").await && !reaches("www.example.com").await);

        // Whoever has trusted it doesn't have to do so again.
        let again = Entrance::new(Kept::open(folder.path().join("web.json")), vec![NAME.into()]);
        let [before, after] = [&entrance, &again].map(|entrance| {
            let here = Ipv4Addr::LOCALHOST.into();
            entrance.choose(here, here, None).unwrap().cert[0].to_vec()
        });
        assert_eq!(before, after);
    }
}
