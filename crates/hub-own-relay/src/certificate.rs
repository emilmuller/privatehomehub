//! The certificate, which shows hubs and browsers that this is the server they were looking for.

use std::{fmt, sync::Arc, time::Duration};

use anyhow::{Context, anyhow};
use hub_certificates::{Answer, Authority, Certificate, Error, Proof};
use parking_lot::{Mutex, MutexGuard, RwLock};
use rustls::{
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use tokio::time::sleep;

use crate::kept::Kept;

/// How often to look, and to try again if it did not work.
const LOOKS: Duration = Duration::from_secs(60 * 60);
/// How long to wait before each further try to get the first one, and then always the last of these. After five that went
/// wrong, Let's Encrypt doesn't listen for an hour.
const TRIES_AGAIN: [Duration; 4] =
    [Duration::from_secs(60), Duration::from_secs(5 * 60), Duration::from_secs(10 * 60), Duration::from_secs(20 * 60)];

/// Always the newest certificate. Whoever is connected already does not notice a new one.
#[derive(Clone)]
pub struct Certificates(Arc<Inner>);

struct Inner {
    kept: Mutex<Kept>,
    now: RwLock<Arc<CertifiedKey>>,
    proof: Proof,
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
    /// the firewall of the provider. `answer` is what this server says at port 80.
    pub async fn open(mut kept: Kept, from: &str, answer: Answer) -> anyhow::Result<Self> {
        let proof = Proof::Plain(answer);
        let certificate = match kept.certificate().filter(|certificate| certificate.is_good()) {
            Some(certificate) => certificate.clone(),
            None => {
                let mut pauses = TRIES_AGAIN.into_iter();
                loop {
                    match first(&mut kept, from, &proof).await {
                        Ok(certificate) => break certificate,
                        Err(error) => tracing::warn!("{error:#}"),
                    }
                    sleep(pauses.next().unwrap_or(TRIES_AGAIN[TRIES_AGAIN.len() - 1])).await;
                }
            }
        };
        let now = RwLock::new(Arc::new(certificate.read()?));
        Ok(Self(Arc::new(Inner { kept: Mutex::new(kept), now, proof })))
    }

    pub fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.kept.lock()
    }

    /// Gets the next one in time, for as long as the relay runs.
    pub async fn renew(self) -> anyhow::Result<()> {
        loop {
            sleep(LOOKS).await;
            if self.kept().certificate().is_some_and(|certificate| !certificate.is_due()) {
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
            (kept.host().to_owned(), kept.account()?)
        };
        let authority = Authority::known(known.context("nobody knows this relay yet")?).await?;
        let certificate = certify(&authority, &host, &self.0.proof).await?;
        let read = Arc::new(certificate.read()?);
        self.kept().set_certificate(certificate)?;
        *self.0.now.write() = read;
        Ok(())
    }
}

async fn first(kept: &mut Kept, from: &str, proof: &Proof) -> anyhow::Result<Certificate> {
    let authority = match kept.account()? {
        Some(known) => Authority::known(known).await?,
        None => {
            let (authority, known) = Authority::meet(from).await?;
            kept.set_account(known)?;
            authority
        }
    };
    let certificate = certify(&authority, kept.host(), proof).await?;
    kept.set_certificate(certificate.clone())?;
    Ok(certificate)
}

async fn certify(authority: &Authority, host: &str, proof: &Proof) -> anyhow::Result<Certificate> {
    authority.certify(host, proof).await.map_err(|error| match error {
        Error::NotOurs(why) => anyhow!(
            "Let's Encrypt couldn't reach this server at {host}. Check the address, and that the firewall allows TCP \
             ports 80 and 443 and UDP port 7842. The answer was: {why}"
        ),
        Error::Other(error) => error,
    })
}
