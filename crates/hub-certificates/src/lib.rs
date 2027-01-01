//! Certificates that every browser and every hub trusts, from Let's Encrypt or another place that speaks the same
//! language (ACME).
//!
//! - **Nobody needs an account or a domain for one.** A public IP address is enough. Whoever makes the certificate only
//!   looks whether the server at that address is ours, see [`Proof`].
//! - **They last six days**, so there is a new one every three. That also shows all the time that others on the internet
//!   still get here.

use std::{net::IpAddr, sync::Arc};

use anyhow::{Context, anyhow, ensure};
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt, NewAccount, NewOrder, Order, OrderStatus,
    Problem, RetryPolicy,
};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use rcgen::{CertificateParams, CustomExtension, KeyPair};
use rustls::sign::CertifiedKey;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde::{Deserialize, Serialize};

pub use instant_acme::AccountCredentials;

pub const LETS_ENCRYPT: &str = LetsEncrypt::Production.url();

/// The only kind that there is for an address without a name.
const KIND: &str = "shortlived";
/// How long such a certificate is certainly good for, which is 160 hours, and when to get the next one. Let's Encrypt makes
/// five of the same in a week.
const GOOD_FOR: SignedDuration = SignedDuration::from_hours(150);
const RENEWED_AFTER: SignedDuration = SignedDuration::from_hours(72);

/// What a browser says that only wants to see [`Proof::Handshake`].
pub const ACME: &[u8] = b"acme-tls/1";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// They looked, and didn't find this server at that address. In their own words.
    #[error("Let's Encrypt couldn't confirm the address: {0}")]
    NotOurs(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<instant_acme::Error> for Error {
    fn from(error: instant_acme::Error) -> Self {
        Self::Other(match error {
            instant_acme::Error::Api(problem) => anyhow!("Let's Encrypt says: {}", said(&problem)),
            error => anyhow::Error::from(error).context("Couldn't reach Let's Encrypt"),
        })
    }
}

fn said(problem: &Problem) -> String {
    problem.detail.clone().unwrap_or_else(|| problem.to_string())
}

/// A certificate with its key, both as PEM.
#[derive(Clone, Serialize, Deserialize)]
pub struct Certificate {
    /// `203.0.113.5` or `home.example.com`.
    pub host: String,
    pub made: Timestamp,
    pub chain: String,
    pub key: String,
}

impl Certificate {
    fn age(&self) -> SignedDuration {
        self.made.duration_until(Timestamp::now())
    }

    pub fn is_good(&self) -> bool {
        self.age() < GOOD_FOR
    }

    pub fn is_due(&self) -> bool {
        self.age() >= RENEWED_AFTER
    }

    /// The way a server needs it.
    pub fn read(&self) -> anyhow::Result<CertifiedKey> {
        let chain = CertificateDer::pem_slice_iter(self.chain.as_bytes()).collect::<Result<Vec<_>, _>>()?;
        ensure!(!chain.is_empty(), "the certificate is empty");
        let key = PrivateKeyDer::from_pem_slice(self.key.as_bytes())?;
        Ok(CertifiedKey::from_der(chain, key, &hub_primitives::tls())?)
    }
}

/// How this server shows that an address is its own. While somebody makes a certificate, they look there for something
/// that only the two of them know.
#[derive(Clone)]
pub enum Proof {
    /// At port 80, where every request gets an [`Answer`].
    Plain(Answer),
    /// At port 443, in the [`Handshake`]. So no other port has to be open.
    Handshake(Handshake),
}

/// What to say at port 80, at `/.well-known/acme-challenge/` with the token.
#[derive(Clone, Default)]
pub struct Answer(Arc<Mutex<Option<(String, String)>>>);

impl Answer {
    pub fn to(&self, token: &str) -> Option<String> {
        self.0.lock().as_ref().filter(|(asked, _)| asked == token).map(|(_, answer)| answer.clone())
    }
}

/// The certificate for everybody who speaks [`ACME`], and for nobody else.
#[derive(Clone, Default)]
pub struct Handshake(Arc<Mutex<Option<Arc<CertifiedKey>>>>);

impl Handshake {
    pub fn certificate(&self) -> Option<Arc<CertifiedKey>> {
        self.0.lock().clone()
    }
}

impl Proof {
    fn kind(&self) -> ChallengeType {
        match self {
            Self::Plain(_) => ChallengeType::Http01,
            Self::Handshake(_) => ChallengeType::TlsAlpn01,
        }
    }

    fn show(&self, host: &str, token: &str, answer: &instant_acme::KeyAuthorization) -> anyhow::Result<()> {
        match self {
            Self::Plain(plain) => *plain.0.lock() = Some((token.into(), answer.as_str().into())),
            Self::Handshake(handshake) => {
                *handshake.0.lock() = Some(Arc::new(shows(host, answer.digest().as_ref())?));
            }
        }
        Ok(())
    }

    fn hide(&self) {
        match self {
            Self::Plain(plain) => *plain.0.lock() = None,
            Self::Handshake(handshake) => *handshake.0.lock() = None,
        }
    }
}

/// The certificate that has the answer in it (RFC 8737). rustls refuses to read one with something in it that it doesn't
/// know, so it isn't asked whether the key belongs to it.
fn shows(host: &str, answer: &[u8]) -> anyhow::Result<CertifiedKey> {
    let mut params = CertificateParams::new([host.to_owned()])?;
    params.custom_extensions = vec![CustomExtension::new_acme_identifier(answer)];
    let key = KeyPair::generate()?;
    let made = params.self_signed(&key)?;
    let key = hub_primitives::tls().key_provider.load_private_key(key.into())?;
    Ok(CertifiedKey::new(vec![made.into()], key))
}

/// Whoever makes certificates, to whom this server is known already.
pub struct Authority(Account);

impl Authority {
    /// Makes this server known to `from`, such as [`LETS_ENCRYPT`]. Nothing about it or anybody is said there. Keep what
    /// comes with it for the next time.
    pub async fn meet(from: &str) -> anyhow::Result<(Self, AccountCredentials)> {
        prepare();
        let new = NewAccount { contact: &[], terms_of_service_agreed: true, only_return_existing: false };
        let created = Account::builder()?.create(&new, from.to_owned(), None).await;
        let (account, known) = created.context("Couldn't reach Let's Encrypt to get a certificate")?;
        Ok((Self(account), known))
    }

    pub async fn known(known: AccountCredentials) -> anyhow::Result<Self> {
        prepare();
        Ok(Self(Account::builder()?.from_credentials(known).await?))
    }

    pub async fn certify(&self, host: &str, proof: &Proof) -> Result<Certificate, Error> {
        let mut order = self.prove(host, proof).await?;
        let key = order.finalize().await?;
        let chain = order.poll_certificate(&RetryPolicy::default()).await?;
        forget(&mut order).await;
        Ok(Certificate { host: host.to_owned(), made: Timestamp::now(), chain, key })
    }

    /// Has them look from the internet whether the address leads to this server, without making a certificate.
    pub async fn look(&self, host: &str, proof: &Proof) -> Result<(), Error> {
        let mut order = self.prove(host, proof).await?;
        forget(&mut order).await;
        Ok(())
    }

    async fn prove(&self, host: &str, proof: &Proof) -> Result<Order, Error> {
        let order = self.order(host, proof).await;
        proof.hide();
        order
    }

    async fn order(&self, host: &str, proof: &Proof) -> Result<Order, Error> {
        let who = [host.parse::<IpAddr>().map_or_else(|_| Identifier::Dns(host.to_owned()), Identifier::Ip)];
        let mut order = self.0.new_order(&NewOrder::new(&who).profile(KIND)).await?;
        let mut asked = order.authorizations();
        while let Some(authorization) = asked.next().await {
            let mut authorization = authorization?;
            match authorization.status {
                AuthorizationStatus::Valid => continue,
                AuthorizationStatus::Pending => {}
                other => return Err(Error::NotOurs(format!("{other:?}"))),
            }
            let mut wanted = authorization.challenge(proof.kind()).context("Let's Encrypt asks for something else")?;
            proof.show(host, &wanted.token, &wanted.key_authorization())?;
            wanted.set_ready().await?;
        }
        match order.poll_ready(&RetryPolicy::default()).await {
            Ok(OrderStatus::Ready) => {}
            Ok(status) => {
                let why = why(&mut order).await;
                return Err(Error::NotOurs(why.unwrap_or_else(|| format!("{status:?}"))));
            }
            Err(instant_acme::Error::Api(problem)) => return Err(Error::NotOurs(said(&problem))),
            Err(error) => return Err(error.into()),
        }
        Ok(order)
    }
}

/// What they found would count for some hours. Without this, they wouldn't look again when somebody asks for that.
async fn forget(order: &mut Order) {
    let mut found = order.authorizations();
    while let Some(Ok(mut found)) = found.next().await {
        if let Err(error) = found.deactivate().await {
            tracing::debug!(%error, "Let's Encrypt still believes what it found");
        }
    }
}

/// What they say about it, such as that nobody answered.
async fn why(order: &mut Order) -> Option<String> {
    let mut asked = order.authorizations();
    while let Some(Ok(mut authorization)) = asked.next().await {
        // They say so only now.
        let state = authorization.refresh().await.ok()?;
        if let Some(problem) = state.challenges.iter().find_map(|challenge| challenge.error.as_ref()) {
            return Some(said(problem));
        }
    }
    None
}

/// What talks to Let's Encrypt takes what this program uses by default. Somebody may have chosen that already.
fn prepare() {
    let _ = Arc::unwrap_or_clone(hub_primitives::tls()).install_default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_in_a_certificate_of_its_own() {
        for host in ["home.example.com", "203.0.113.5"] {
            let shown = shows(host, &[7; 32]).unwrap();
            let has = |bytes: &[u8]| shown.cert[0].windows(bytes.len()).any(|part| part == bytes);
            // Critical, and named 1.3.6.1.5.5.7.1.31.
            assert!(has(&[0x2b, 6, 1, 5, 5, 7, 1, 0x1f, 1, 1, 0xff]) && has(&[7; 32]), "{host}");
        }
    }
}
