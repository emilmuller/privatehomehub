//! The relay through which other homes, guests and the devices of this one find the hub: a public one, or one that the
//! owner runs.
//!
//! The public ones promise nothing, so a home that depends on them can have its own (`hub-own-relay`). The hub does not
//! fall back to the public ones by itself when that is gone, because its owner may not want them, and nobody would find
//! it there anyway. It says that something is wrong instead.

use std::{sync::Arc, time::Duration};

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use hub_homes::{Chosen, Relays, is_relay};
use hub_live::{Live, To};
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    AWAY, ChooseRelay, NewRelay, RelayInUse,
    notices::{NOTICES, Notice, Thing, ThingKind, Weight},
};
use hub_vault::Vault;
use hub_web::{Administrator, ApiError};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use reqwest::{Client, Url, redirect::Policy};
use tokio::{sync::Notify, time::timeout};

use crate::{Config, app::App};

/// How often to look whether it responds, and how often if it did not the last time.
const LOOKS: Duration = Duration::from_secs(5 * 60);
const LOOKS_AGAIN: Duration = Duration::from_secs(30);
/// A relay that starts anew after an update is back before that.
const WORTH_A_WORD: SignedDuration = SignedDuration::from_mins(10);
const PATIENCE: Duration = Duration::from_secs(10);

pub fn router() -> Router<App> {
    Router::new().route("/hub/relay", get(new).put(choose))
}

/// What a new server has to do to become the relay of this home.
async fn new(State(relay): State<Relay>, _: Administrator) -> Json<NewRelay> {
    let secret = &relay.0.secret;
    Json(match hub_release::relay_command(secret) {
        Some(command) => NewRelay { command, downloads: true },
        None => NewRelay { command: format!("./homehub-relay install --secret={secret}"), downloads: false },
    })
}

async fn choose(
    State(relay): State<Relay>,
    _: Administrator,
    Json(ChooseRelay { address }): Json<ChooseRelay>,
) -> Result<StatusCode, ApiError> {
    relay.choose(address).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Clone)]
pub struct Relay(Arc<Inner>);

struct Inner {
    chosen: Chosen,
    is_fixed: bool,
    /// What the address of a relay ends in that was set up for this home.
    secret: String,
    vault: Vault,
    live: Live,
    web: Client,
    silent_since: Mutex<Option<Timestamp>>,
    /// Rings when somebody has chosen another one.
    look: Notify,
}

impl Relay {
    pub async fn open(config: &Config, vault: Vault, live: Live, secret: String) -> anyhow::Result<Self> {
        let is_fixed = !config.relays.is_empty();
        let own = if is_fixed { config.relays.clone() } else { vault.relay().await?.into_iter().collect() };
        let web = Client::builder().redirect(Policy::none()).timeout(PATIENCE).build()?;
        let (chosen, silent_since, look) = (of(own).into(), Mutex::default(), Notify::new());
        Ok(Self(Arc::new(Inner { chosen, is_fixed, secret, vault, live, web, silent_since, look })))
    }

    pub fn chosen(&self) -> Chosen {
        self.0.chosen.clone()
    }

    fn address(&self) -> Option<String> {
        match self.0.chosen.now() {
            Relays::Own(relays) => relays.into_iter().next(),
            Relays::Public => None,
        }
    }

    pub fn in_use(&self) -> RelayInUse {
        let silent_since = *self.0.silent_since.lock();
        RelayInUse { address: self.address(), silent_since, is_fixed: self.0.is_fixed }
    }

    /// Looks first whether there is one, so that nobody chooses something that nobody can find the hub through.
    async fn choose(&self, address: Option<String>) -> Result<(), ApiError> {
        if self.0.is_fixed {
            return Err(ApiError::refused("The relay is set with an option of the server. Change it there"));
        }
        let address = match address {
            Some(typed) => Some(self.find(&typed).await?),
            None => None,
        };
        self.0.vault.set_relay(address.as_ref().map(Url::as_str)).await?;
        *self.0.silent_since.lock() = None;
        self.0.chosen.choose(of(address.into_iter().map(Into::into).collect()));
        self.0.live.tell(To::Everyone, AWAY);
        self.0.live.tell(To::Everyone, NOTICES);
        self.0.look.notify_one();
        Ok(())
    }

    /// The whole address of a relay. People only have to know its server if it was set up for this home.
    async fn find(&self, typed: &str) -> Result<Url, ApiError> {
        let address = complete(typed)?;
        let ours = address.join(&format!("{}/", self.0.secret)).ok().filter(|_| address.path() == "/");
        for address in ours.into_iter().chain([address]) {
            // Other servers answer as well, so the hub meets nobody there before it has tried that.
            if self.responds(&address).await && is_relay(address.as_str()).await {
                return Ok(address);
            }
        }
        Err(ApiError::refused(
            "The relay isn't responding. Check the address, and that the firewall of its server allows TCP ports 80 and 443 \
             and UDP port 7842",
        ))
    }

    async fn responds(&self, address: &Url) -> bool {
        let Ok(ping) = address.join("ping") else { return false };
        let answer = self.0.web.get(ping).send().await.and_then(reqwest::Response::error_for_status);
        answer.inspect_err(|error| tracing::debug!(%error, "the relay does not respond")).is_ok()
    }

    /// Looks now and then whether the own relay responds, for as long as the hub runs.
    pub async fn work(self) {
        loop {
            let address = self.address().and_then(|address| address.parse::<Url>().ok());
            let responds = match &address {
                Some(address) => self.responds(address).await,
                None => true,
            };
            let is_new = {
                let mut since = self.0.silent_since.lock();
                let before = *since;
                *since = (!responds).then(|| before.unwrap_or_else(Timestamp::now));
                before != *since
            };
            if is_new {
                self.0.live.tell(To::Everyone, AWAY);
            }
            if is_new || !responds {
                self.0.live.tell(To::Everyone, NOTICES);
            }
            _ = timeout(if responds { LOOKS } else { LOOKS_AGAIN }, self.0.look.notified()).await;
        }
    }
}

impl Lookout for Relay {
    fn id(&self) -> &'static str {
        "relay"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let Some(notice) = notice(&self.in_use(), asked) else { return Ok(vec![]) };
            let in_charge = self.0.vault.in_charge().await.map_err(|error| error.to_string())?;
            // The others can do nothing about it.
            Ok(if in_charge.iter().any(|(user, _)| *user == asked.user) { vec![notice] } else { vec![] })
        })
    }
}

fn notice(relay: &RelayInUse, asked: &Asked) -> Option<Notice> {
    let since = relay.silent_since.filter(|since| since.duration_until(asked.now) > WORTH_A_WORD)?;
    let host = relay.host()?;
    Some(Notice {
        // The next time is another matter.
        id: format!("silent@{}", since.as_second()),
        kind: "silent".into(),
        icon: "📡".into(),
        title: "Your relay isn't responding".into(),
        text: format!(
            "Without it, devices outside your home and connected homes may not reach your hub. Check the server at {host}, \
             or switch to the public relays."
        ),
        weight: Weight::Matters,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: Some(Thing::new(ThingKind::SetUp, "relay")),
        presses: vec![],
    })
}

fn of(own: Vec<String>) -> Relays {
    if own.is_empty() { Relays::Public } else { Relays::Own(own) }
}

/// The address the way that everybody can add something to it.
fn complete(address: &str) -> Result<Url, ApiError> {
    let address = address.trim();
    let whole = if address.contains("://") { address.to_owned() } else { format!("https://{address}") };
    let mut url: Url = whole.parse().map_err(|_| ApiError::refused("This isn't the address of a relay"))?;
    url.set_fragment(None);
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    match (url.scheme(), url.host_str()) {
        // Without a certificate, everybody on the way could read the secret at the end of the address. Only this computer
        // has no way to it.
        ("https", Some(_)) | ("http", Some("localhost" | "127.0.0.1")) => Ok(url),
        _ => Err(ApiError::refused("The address of a relay begins with https://")),
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn an_address_is_completed_and_never_goes_over_an_open_connection() {
        let address = |typed| complete(typed).ok().map(String::from);
        assert_eq!(address(" https://203.0.113.5/x7Qw "), Some("https://203.0.113.5/x7Qw/".into()));
        assert_eq!(address("relay.example.com"), Some("https://relay.example.com/".into()));
        assert_eq!(address("http://localhost:3340/"), Some("http://localhost:3340/".into()));
        for wrong in ["", "http://203.0.113.5/x7Qw/", "ftp://relay.example.com", "my relay"] {
            assert_eq!(address(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn only_a_relay_that_stays_away_is_worth_a_word() {
        let now: Timestamp = "2026-12-24T12:00:00Z".parse().unwrap();
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true };
        let silent = |minutes| {
            let silent_since = Some(now - SignedDuration::from_mins(minutes));
            let address = Some("https://203.0.113.5/x7Qw/".into());
            notice(&RelayInUse { address, silent_since, is_fixed: false }, &asked)
        };
        assert_eq!(silent(5), None);
        let text = silent(15).unwrap().text;
        assert!(text.contains("203.0.113.5,") && !text.contains("x7Qw"), "{text}");
    }
}
