//! Visitors come straight to the hub, with nobody in between. The hub asks the router at home to let them through, and gets
//! a certificate that every browser trusts, for a domain or for the address that the home has on the internet anyway.
//! Whoever makes the certificate looks from the internet whether the address leads here, so the hub knows that as well.

use std::{net::IpAddr, time::Duration};

use anyhow::anyhow;
use hub_certificates::{Authority, Certificate, Error, Proof};
use hub_protocol::web_address::AddressState;
use tokio::{
    net::lookup_host,
    time::{Instant, sleep},
};

use super::AtAddress;

/// Routers forget the hub after an hour, and the home may have another address any time.
const LOOKS: Duration = Duration::from_secs(20 * 60);
/// How long the hub believes that the internet gets here if it can't see that itself.
const BELIEVES: Duration = Duration::from_secs(6 * 60 * 60);
/// How long to wait before each further try, and then always the last of these. After five that went wrong, Let's Encrypt
/// doesn't listen for an hour.
const TRIES_AGAIN: [Duration; 4] =
    [Duration::from_secs(60), Duration::from_secs(5 * 60), Duration::from_secs(10 * 60), Duration::from_secs(20 * 60)];

/// What the hub finds out about the way to it from the internet.
struct Way {
    /// Whom others on the internet see.
    public: Option<IpAddr>,
    /// Whether the router has none of its own, because other homes have the same one or another router is behind it.
    is_shared: bool,
    router: Option<IpAddr>,
    /// Where the router has to send visitors to.
    here: String,
    port: u16,
    /// Why it doesn't.
    refused: Option<String>,
}

impl AtAddress {
    pub(super) async fn go_direct(self, host: Option<String>) {
        let mut tries = TRIES_AGAIN.into_iter();
        let (mut known, mut seen) = (None, None);
        self.say(AddressState::Starting, None);
        loop {
            let found = self.come_directly(host.as_deref(), &mut seen).await;
            let pause = match found {
                Ok(address) => {
                    tries = TRIES_AGAIN.into_iter();
                    if known.as_ref() != Some(&address) {
                        if let Err(error) = self.0.vault.found_web_address(&address).await {
                            tracing::error!(%error, "the hub cannot note its address");
                        }
                        known = Some(address);
                    }
                    self.say(AddressState::Works, None);
                    LOOKS
                }
                Err(state) => {
                    self.say(state, None);
                    tries.next().unwrap_or(TRIES_AGAIN[TRIES_AGAIN.len() - 1])
                }
            };
            self.0.looked.send_replace(());
            tokio::select! {
                () = sleep(pause) => {}
                () = self.0.look_again.notified() => (tries, seen) = (TRIES_AGAIN.into_iter(), None),
            }
        }
    }

    /// Does everything that is missing, and returns the address. Or says what somebody has to do if that isn't enough.
    /// `seen` is when somebody last got here from the internet.
    async fn come_directly(&self, host: Option<&str>, seen: &mut Option<Instant>) -> Result<String, AddressState> {
        let broken = |error: anyhow::Error| AddressState::Broken { error: format!("{error:#}") };
        // The router would send visitors to where nobody answers.
        if self.0.front.is_only_here() {
            return Err(broken(anyhow!(
                "Your hub only answers browsers on its own computer. Port forwarding needs the option \
                 “--web-listen 0.0.0.0:{}”. A tunnel works without it.",
                self.0.front.port()
            )));
        }
        self.0.front.for_address(true).await.map_err(broken)?;
        let way = self.look_for_way().await;
        *self.0.public.lock() = way.public;
        let host = match (host, way.public) {
            (Some(host), _) => host.to_owned(),
            (None, Some(public)) => public.to_string(),
            (None, None) if way.is_shared => return Err(AddressState::SharedAddress),
            (None, None) => return Err(AddressState::NoPublicAddress),
        };
        let address = format!("https://{host}");
        let entrance = self.0.front.entrance();
        let kept = entrance.kept(|kept| kept.certificate(&host).cloned());
        if let Some(kept) = &kept {
            entrance.open(&host, way.router, kept.read().map_err(broken)?);
            self.0.address.set(Some(address.clone()));
            match self.leads_here(&address).await {
                Some(true) => *seen = Some(Instant::now()),
                Some(false) => return Err(AddressState::Fails { leads_elsewhere: true }),
                // Not every router lets those out and in again who are at home already.
                None => {}
            }
        }
        if !leads_to(&host, way.public).await {
            return Err(AddressState::Point { to: way.public.map(|public| public.to_string()) });
        }
        let is_due = kept.as_ref().is_none_or(Certificate::is_due);
        if !is_due && seen.is_some_and(|seen| seen.elapsed() < BELIEVES) {
            return Ok(address);
        }
        // Whoever makes the certificates looks from the internet.
        match self.look_from_outside(&host, is_due).await {
            Ok(made) => {
                if let Some(made) = made {
                    entrance.open(&host, way.router, made.read().map_err(broken)?);
                    self.0.address.set(Some(address.clone()));
                }
                *seen = Some(Instant::now());
                Ok(address)
            }
            Err(Error::NotOurs(_)) if way.is_shared => Err(AddressState::SharedAddress),
            Err(Error::NotOurs(_)) if hub_service::is_this() && hub_service::keeps_visitors_out() => {
                Err(AddressState::Firewall)
            }
            Err(Error::NotOurs(why)) => {
                tracing::warn!("Nobody on the internet can reach the hub at {host}: {why}");
                Err(AddressState::Forward { to: way.here, port: way.port, said: Some(way.refused.unwrap_or(why)) })
            }
            // It worked not long ago, and the certificate from before is still good for some days.
            Err(Error::Other(error)) if kept.is_some() && seen.is_some() => {
                tracing::warn!("Let's Encrypt can't look whether the hub can be reached. It'll try again: {error:#}");
                Ok(address)
            }
            Err(Error::Other(error)) => Err(broken(error)),
        }
    }

    async fn look_for_way(&self) -> Way {
        let port = self.0.front.port();
        let router = hub_entrance::forward(port).await;
        // The hub's own devices find out where it is when they aren't at home. They ask for that anyway.
        let seen = self.0.away.place().await.into_iter().flat_map(|place| place.addresses);
        let seen = seen.map(|address| address.ip()).find(|ip| ip.is_ipv4() && hub_entrance::is_public(*ip));
        let Some(router) = router else {
            let here = self.0.front.on_the_network().unwrap_or_default();
            return Way { public: seen, is_shared: false, router: hub_entrance::gateway(), here, port, refused: None };
        };
        // The router comes first, because the computer may go to the internet through a VPN.
        let known = router.public.filter(|ip| hub_entrance::is_public(*ip));
        Way {
            public: known.or(seen),
            is_shared: router.public.is_some() && known.is_none(),
            router: Some(router.ip),
            here: router.here.to_string(),
            port,
            refused: router.forwards.err().map(|refusal| refusal.to_string()),
        }
    }

    /// Whether visitors get to the hub, and a new certificate if it needs one.
    async fn look_from_outside(&self, host: &str, needs_certificate: bool) -> Result<Option<Certificate>, Error> {
        let entrance = self.0.front.entrance();
        let authority = match entrance.kept(|kept| kept.account())? {
            Some(known) => Authority::known(known).await?,
            None => {
                let (authority, known) = Authority::meet(&self.0.certificates_from).await?;
                entrance.kept(|kept| kept.set_account(known))?;
                authority
            }
        };
        let proof = Proof::Handshake(entrance.handshake());
        if !needs_certificate {
            return authority.look(host, &proof).await.map(|()| None);
        }
        let made = authority.certify(host, &proof).await?;
        entrance.kept(|kept| kept.set_certificate(made.clone()))?;
        Ok(Some(made))
    }
}

/// Whether browsers that look for this host go to the home, as far as this computer can tell.
async fn leads_to(host: &str, public: Option<IpAddr>) -> bool {
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    let Ok(found) = lookup_host((host, hub_entrance::WEB)).await else { return false };
    let found: Vec<_> = found.map(|address| address.ip()).collect();
    !found.is_empty() && public.is_none_or(|public| found.contains(&public))
}
