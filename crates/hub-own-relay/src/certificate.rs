//! The certificate, which shows hubs and browsers that this is the server they were looking for.

use std::{fmt, sync::Arc, time::Duration};

use anyhow::{Context, bail, ensure};
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Error, Identifier, LetsEncrypt, NewAccount, NewOrder, OrderStatus,
    RetryPolicy,
};
use jiff::{SignedDuration, Timestamp};
use parking_lot::{Mutex, MutexGuard, RwLock};
use rustls::{
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use tokio::time::sleep;

use crate::kept::{Certificate, Kept};

pub const LETS_ENCRYPT: &str = LetsEncrypt::Production.url();

/// The only kind that there is for an address without a name.
const KIND: &str = "shortlived";
/// How long such a certificate is certainly good for, which is 160 hours, and when to get the next one. Let's Encrypt makes
/// five of the same in a week.
const GOOD_FOR: SignedDuration = SignedDuration::from_hours(150);
const RENEWED_AFTER: SignedDuration = SignedDuration::from_hours(72);
/// How often to look, and to try again if it did not work.
const LOOKS: Duration = Duration::from_secs(60 * 60);
/// How long to wait before each further try to get the first one, and then always the last of these. After five that went
/// wrong, Let's Encrypt doesn't listen for an hour.
const TRIES_AGAIN: [Duration; 4] =
    [Duration::from_secs(60), Duration::from_secs(5 * 60), Duration::from_secs(10 * 60), Duration::from_secs(20 * 60)];

/// What Let's Encrypt asks for on port 80, while it finds out whether the server is ours.
#[derive(Clone, Default)]
pub struct Challenge(Arc<Mutex<Option<(String, String)>>>);

impl Challenge {
    fn set(&self, asked: Option<(String, String)>) {
        *self.0.lock() = asked;
    }

    pub fn answer(&self, token: &str) -> Option<String> {
        self.0.lock().as_ref().filter(|(asked, _)| asked == token).map(|(_, answer)| answer.clone())
    }
}

/// Always the newest certificate. Whoever is connected already does not notice a new one.
#[derive(Clone)]
pub struct Certificates(Arc<Inner>);

struct Inner {
    kept: Mutex<Kept>,
    now: RwLock<Arc<CertifiedKey>>,
    challenge: Challenge,
}

impl fmt::Debug for Certificates {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("Certificates")
    }
}

impl ResolvesServerCert for Certificates {
    /// An address without a name comes with no name to choose by, and there is only one anyway.
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.now.read().clone())
    }
}

impl Certificates {
    /// Uses the one that is there, or tries to get the first one until somebody has done what is missing for it, such as in
    /// the firewall of the provider.
    pub async fn open(mut kept: Kept, from: &str, challenge: Challenge) -> anyhow::Result<Self> {
        // What talks to Let's Encrypt takes what this program uses by default. Somebody may have chosen that already.
        let _ = Arc::unwrap_or_clone(hub_primitives::tls()).install_default();
        let usable = kept.certificate().filter(|it| it.made.duration_until(Timestamp::now()) < GOOD_FOR);
        let certificate = match usable {
            Some(certificate) => certificate.clone(),
            None => {
                let mut pauses = TRIES_AGAIN.into_iter();
                loop {
                    match first(&mut kept, from, &challenge).await {
                        Ok(certificate) => break certificate,
                        Err(error) => tracing::warn!("{error:#}"),
                    }
                    sleep(pauses.next().unwrap_or(TRIES_AGAIN[TRIES_AGAIN.len() - 1])).await;
                }
            }
        };
        let now = RwLock::new(Arc::new(read(&certificate)?));
        Ok(Self(Arc::new(Inner { kept: Mutex::new(kept), now, challenge })))
    }

    pub fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.kept.lock()
    }

    /// Gets the next one in time, for as long as the relay runs.
    pub async fn renew(self) -> anyhow::Result<()> {
        loop {
            sleep(LOOKS).await;
            let made = self.kept().certificate().map(|certificate| certificate.made);
            if made.is_some_and(|made| made.duration_until(Timestamp::now()) < RENEWED_AFTER) {
                continue;
            }
            match self.next().await {
                Ok(()) => tracing::info!("The relay has a new certificate."),
                Err(error) => tracing::warn!("The relay didn't get a new certificate. It'll try again: {error:#}"),
            }
        }
    }

    async fn next(&self) -> anyhow::Result<()> {
        let (host, known) = {
            let kept = self.kept();
            (kept.host().to_owned(), kept.account().map(serde_json::to_value).transpose()?)
        };
        let known = known.context("nobody knows this relay yet")?;
        let account = Account::builder()?.from_credentials(serde_json::from_value(known)?).await?;
        let certificate = order(&account, &host, &self.0.challenge).await?;
        let read = Arc::new(read(&certificate)?);
        self.kept().set_certificate(certificate)?;
        *self.0.now.write() = read;
        Ok(())
    }
}

async fn first(kept: &mut Kept, from: &str, challenge: &Challenge) -> anyhow::Result<Certificate> {
    let account = account(kept, from).await?;
    let certificate = order(&account, kept.host(), challenge).await?;
    kept.set_certificate(certificate.clone())?;
    Ok(certificate)
}

/// Who the relay is to those who make certificates. They want nothing to be known about it.
async fn account(kept: &mut Kept, from: &str) -> anyhow::Result<Account> {
    if let Some(known) = kept.account() {
        let known = serde_json::from_value(serde_json::to_value(known)?)?;
        return Ok(Account::builder()?.from_credentials(known).await?);
    }
    let new = NewAccount { contact: &[], terms_of_service_agreed: true, only_return_existing: false };
    let created = Account::builder()?.create(&new, from.to_owned(), None).await;
    let (account, known) = created.context("Couldn't reach Let's Encrypt to get a certificate")?;
    kept.set_account(known)?;
    Ok(account)
}

async fn order(account: &Account, host: &str, challenge: &Challenge) -> anyhow::Result<Certificate> {
    let who = [host.parse().map_or_else(|_| Identifier::Dns(host.to_owned()), Identifier::Ip)];
    let mut order = account.new_order(&NewOrder::new(&who).profile(KIND)).await?;
    let mut asked = order.authorizations();
    while let Some(authorization) = asked.next().await {
        let mut authorization = authorization?;
        match authorization.status {
            AuthorizationStatus::Valid => continue,
            AuthorizationStatus::Pending => {}
            other => bail!("Let's Encrypt doesn't accept {host}: {other:?}"),
        }
        let mut wanted =
            authorization.challenge(ChallengeType::Http01).context("Let's Encrypt asks for something else")?;
        challenge.set(Some((wanted.token.clone(), wanted.key_authorization().as_str().to_owned())));
        wanted.set_ready().await?;
    }
    let ready = order.poll_ready(&RetryPolicy::default()).await;
    challenge.set(None);
    let why = match ready {
        Ok(OrderStatus::Ready) => None,
        Ok(status) => Some(format!("{status:?}")),
        Err(Error::Api(problem)) => Some(problem.to_string()),
        Err(error) => return Err(error.into()),
    };
    if let Some(why) = why {
        bail!(
            "Let's Encrypt couldn't reach this server at {host}. Check the address, and that the firewall allows TCP \
             ports 80 and 443 and UDP port 7842. The answer was: {why}"
        );
    }
    let key = order.finalize().await?;
    let chain = order.poll_certificate(&RetryPolicy::default()).await?;
    Ok(Certificate { host: host.to_owned(), made: Timestamp::now(), chain, key })
}

fn read(certificate: &Certificate) -> anyhow::Result<CertifiedKey> {
    let chain = CertificateDer::pem_slice_iter(certificate.chain.as_bytes()).collect::<Result<Vec<_>, _>>()?;
    ensure!(!chain.is_empty(), "the certificate is empty");
    let key = PrivateKeyDer::from_pem_slice(certificate.key.as_bytes())?;
    Ok(CertifiedKey::from_der(chain, key, &hub_primitives::tls())?)
}
