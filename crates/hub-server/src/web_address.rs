//! Sets up the address that leads to the hub from the internet, and looks whether it does. See [`hub_web_address`].

mod direct;

use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_live::{Live, To};
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    AWAY,
    notices::{NOTICES, Notice, Thing, ThingKind, Weight},
    web_address::{AddressFrom, AddressState, ChooseAddress, WebAddressSetup},
};
use hub_vault::{KnownAddress, Vault};
use hub_web::{Administrator, ApiError};
use hub_web_address::{Funnel, FunnelState, WebAddress, name_for};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use reqwest::{Client, Url, redirect::Policy};
use tokio::{
    sync::{Notify, watch},
    task::JoinHandle,
    time::{sleep, timeout},
};
use url::Host;

use crate::{app::App, away::Away, front::Front};

/// How often to look whether the address leads to the hub, and how often while it does not. A name is new to the internet
/// for some minutes.
const LOOKS: Duration = Duration::from_secs(30 * 60);
const LOOKS_AGAIN: Duration = Duration::from_secs(60);
const LOOKS_AT_FIRST: Duration = Duration::from_secs(5);
/// How long it may take until everybody finds a new address.
const NEW: Duration = Duration::from_secs(12 * 60);
const PATIENCE: Duration = Duration::from_secs(15);
/// Computers and connections start anew now and then.
const WORTH_A_WORD: SignedDuration = SignedDuration::from_mins(30);
const SOON: SignedDuration = SignedDuration::from_hours(24 * 7);
/// How long people hear that the address is another one.
const NEWS: SignedDuration = SignedDuration::from_hours(24 * 14);

pub fn router() -> Router<App> {
    Router::new().route("/hub/web-address", get(show).put(choose)).route("/hub/web-address/look", post(look))
}

async fn show(State(address): State<AtAddress>, _: Administrator) -> Result<Json<WebAddressSetup>, ApiError> {
    let KnownAddress { from, .. } = address.0.vault.web_address().await?;
    let now = address.0.now.lock().clone();
    Ok(Json(WebAddressSetup {
        from,
        address: address.0.address.now(),
        state: now.state,
        expires: now.expires,
        has_tailscale: address.0.program.is_some(),
        listens_at: address.0.listens_at.clone(),
        listens_at_home: address.0.front.will_be_at(),
        public: address.0.public.lock().map(|public| public.to_string()),
    }))
}

/// Somebody has changed something, such as in the router, and doesn't want to wait until the hub looks again.
async fn look(State(address): State<AtAddress>, _: Administrator) -> StatusCode {
    let mut looked = address.0.looked.subscribe();
    address.0.look_again.notify_one();
    // Whatever takes longer than this comes later, like all news.
    _ = timeout(PATIENCE, looked.changed()).await;
    StatusCode::NO_CONTENT
}

async fn choose(
    State(address): State<AtAddress>,
    _: Administrator,
    Json(ChooseAddress { from }): Json<ChooseAddress>,
) -> Result<StatusCode, ApiError> {
    let from = from.map(|from| address.checked(from)).transpose()?;
    address.choose(from).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Cheap to clone.
#[derive(Clone)]
pub struct AtAddress(Arc<Inner>);

pub struct Setup {
    pub address: WebAddress,
    pub vault: Vault,
    pub live: Live,
    /// The program that uses Tailscale, and where it keeps what it needs.
    pub program: Option<PathBuf>,
    pub folder: PathBuf,
    /// Where the hub listens for what comes from the internet.
    pub listens_at: SocketAddr,
    /// The address that the hub was started with.
    pub given: Option<String>,
    /// Where the hub answers browsers itself.
    pub front: Front,
    /// Who makes the certificates for that.
    pub certificates_from: String,
    pub away: Away,
}

struct Inner {
    address: WebAddress,
    vault: Vault,
    live: Live,
    program: Option<PathBuf>,
    folder: PathBuf,
    listens_at: String,
    given: Option<String>,
    front: Front,
    certificates_from: String,
    away: Away,
    /// Which address the home has on the internet.
    public: Mutex<Option<IpAddr>>,
    look_again: Notify,
    /// Says so each time the hub has looked.
    looked: watch::Sender<()>,
    web: Client,
    /// Only this hub knows it, so it finds out with it whether an address leads here.
    mark: String,
    work: tokio::sync::Mutex<Work>,
    now: Mutex<Now>,
}

/// What keeps the address going.
#[derive(Default)]
struct Work {
    funnel: Option<Funnel>,
    follows: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Now {
    state: AddressState,
    since: Timestamp,
    expires: Option<Timestamp>,
}

impl AtAddress {
    pub fn new(setup: Setup) -> anyhow::Result<Self> {
        let Setup { address, vault, live, program, folder, listens_at, given, front, certificates_from, away } = setup;
        let web = Client::builder().redirect(Policy::none()).timeout(PATIENCE).pool_max_idle_per_host(0).build()?;
        let mut mark = [0; 16];
        hub_primitives::random(&mut mark);
        let now = Now { state: AddressState::Off, since: Timestamp::now(), expires: None };
        Ok(Self(Arc::new(Inner {
            address,
            vault,
            live,
            program,
            folder,
            listens_at: format!("http://127.0.0.1:{}", listens_at.port()),
            given,
            front,
            certificates_from,
            away,
            public: Mutex::default(),
            look_again: Notify::new(),
            looked: watch::Sender::default(),
            web,
            mark: data_encoding::HEXLOWER.encode(&mark),
            work: Default::default(),
            now: Mutex::new(now),
        })))
    }

    pub async fn start(&self) -> anyhow::Result<()> {
        let KnownAddress { from, now, .. } = self.0.vault.web_address().await?;
        // Whoever has it may still use it until the hub knows better.
        self.0.address.set(now.filter(|_| from.is_some()));
        self.begin(from).await;
        Ok(())
    }

    pub async fn stop(&self) {
        *self.0.work.lock().await = Work::default();
    }

    /// Anybody can ask this, and it tells them nothing.
    pub fn for_everybody(&self) -> Router {
        let is_here = async |State(this): State<Self>, Path(mark): Path<String>| {
            if mark == this.0.mark { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
        };
        Router::new().route("/.well-known/private-home-hub/{mark}", get(is_here)).with_state(self.clone())
    }

    fn checked(&self, from: AddressFrom) -> Result<AddressFrom, ApiError> {
        match from {
            AddressFrom::Tailscale { name } => {
                if self.0.program.is_none() {
                    return Err(ApiError::refused("This hub can't use Tailscale"));
                }
                let name = name_for(&name).ok_or_else(|| ApiError::refused("Choose a name with letters or digits"))?;
                Ok(AddressFrom::Tailscale { name })
            }
            AddressFrom::Own { address } => {
                let url = web_address(&address).filter(has_name);
                let url = url.ok_or_else(|| ApiError::refused("Enter an address like https://home.example.com"))?;
                Ok(AddressFrom::Own { address: url.origin().ascii_serialization() })
            }
            AddressFrom::Direct { host: None } => Ok(AddressFrom::Direct { host: None }),
            AddressFrom::Direct { host: Some(typed) } => {
                let is_public = |url: &Url| match url.host() {
                    Some(Host::Ipv4(ip)) => hub_entrance::is_public(ip.into()),
                    _ => has_name(url),
                };
                // Browsers go to port 443, and so does whoever makes the certificate.
                let url = web_address(&typed).filter(|url| is_public(url) && url.port().is_none());
                let host = url.as_ref().and_then(Url::host_str);
                let host = host.ok_or_else(|| ApiError::refused("Enter a domain like home.example.com"))?;
                Ok(AddressFrom::Direct { host: Some(host.to_owned()) })
            }
        }
    }

    async fn choose(&self, from: Option<AddressFrom>) -> Result<(), ApiError> {
        let before = self.0.vault.web_address().await?.from;
        if before == from {
            return Ok(());
        }
        self.0.vault.set_web_address(from.as_ref()).await?;
        let stays_at_tailscale = matches!(from, Some(AddressFrom::Tailscale { .. }));
        let is_direct = |from: &Option<AddressFrom>| matches!(from, Some(AddressFrom::Direct { .. }));
        let work = std::mem::take(&mut *self.0.work.lock().await);
        if let Some(follows) = work.follows {
            follows.abort();
        }
        if let Some(funnel) = work.funnel
            && !stays_at_tailscale
        {
            // The device would stay in the list of their Tailscale network for ever.
            funnel.forget().await;
        }
        self.0.front.entrance().close();
        if is_direct(&before) && !is_direct(&from) {
            // It takes some seconds until the router has answered.
            tokio::spawn(hub_entrance::close(self.0.front.port()));
        }
        if from.is_none() {
            self.0.front.for_address(false).await?;
        }
        self.0.address.set(None);
        self.begin(from).await;
        Ok(())
    }

    async fn begin(&self, from: Option<AddressFrom>) {
        let mut work = self.0.work.lock().await;
        match from {
            None => match self.0.given.clone() {
                Some(address) => work.follows = Some(tokio::spawn(self.clone().look_after(address))),
                None => self.say(AddressState::Off, None),
            },
            Some(AddressFrom::Own { address }) => {
                // What leads it here may be on another device at home.
                if let Err(error) = self.0.front.for_address(true).await {
                    tracing::warn!("Other devices at home can't lead the address to the hub: {error:#}");
                }
                work.follows = Some(tokio::spawn(self.clone().look_after(address)));
            }
            Some(AddressFrom::Direct { host }) => work.follows = Some(tokio::spawn(self.clone().go_direct(host))),
            Some(AddressFrom::Tailscale { name }) => {
                let Some(program) = self.0.program.clone() else {
                    let error = "This version of the hub can't use Tailscale".into();
                    return self.say(AddressState::Broken { error }, None);
                };
                self.say(AddressState::Starting, None);
                let funnel = Funnel::start(program, self.0.folder.clone(), name, self.0.listens_at.clone());
                work.follows = Some(tokio::spawn(self.clone().follow(funnel.state())));
                work.funnel = Some(funnel);
            }
        }
    }

    /// Does what Tailscale says.
    async fn follow(self, mut funnel: watch::Receiver<FunnelState>) {
        loop {
            let now = funnel.borrow_and_update().clone();
            let state = match now {
                FunnelState::Open { address, expires } => {
                    self.0.now.lock().expires = expires;
                    tokio::select! {
                        () = self.clone().look_after(address) => {}
                        changed = funnel.changed() => if changed.is_err() { return },
                    }
                    continue;
                }
                FunnelState::Starting => AddressState::Starting,
                FunnelState::SignIn { url } => AddressState::SignIn { url },
                FunnelState::Approve { url } => AddressState::Approve { url },
                FunnelState::Allow { url } => AddressState::Allow { url },
                FunnelState::Certificate { address } => {
                    self.0.address.set(Some(address));
                    AddressState::Checking
                }
                FunnelState::Failed { error } => AddressState::Broken { error },
            };
            self.say(state, None);
            if funnel.changed().await.is_err() {
                return;
            }
        }
    }

    /// Looks now and then whether the address leads to the hub.
    async fn look_after(self, address: String) {
        self.0.address.set(Some(address.clone()));
        let expires = self.0.now.lock().expires;
        let began = Instant::now();
        let mut has_worked = false;
        self.say(AddressState::Checking, expires);
        loop {
            let leads_here = self.leads_here(&address).await;
            if leads_here == Some(true) {
                if !has_worked && let Err(error) = self.0.vault.found_web_address(&address).await {
                    tracing::error!(%error, "the hub cannot note its address");
                }
                has_worked = true;
                self.say(AddressState::Works, expires);
            } else if has_worked || began.elapsed() > NEW || leads_here == Some(false) {
                self.say(AddressState::Fails { leads_elsewhere: leads_here == Some(false) }, expires);
            }
            let is_new = !has_worked && began.elapsed() < NEW;
            let pause = match leads_here {
                Some(true) => LOOKS,
                _ if is_new => LOOKS_AT_FIRST,
                _ => LOOKS_AGAIN,
            };
            self.0.looked.send_replace(());
            tokio::select! {
                () = sleep(pause) => {}
                () = self.0.look_again.notified() => {}
            }
        }
    }

    /// Goes there from this computer, the way everybody else would. Nothing if nobody answers.
    async fn leads_here(&self, address: &str) -> Option<bool> {
        let place = format!("{address}/.well-known/private-home-hub/{}", self.0.mark);
        let answer = self.0.web.get(place).send().await;
        let answer = answer.inspect_err(|error| tracing::debug!(%error, address, "nobody answers at the web address"));
        let status = answer.ok()?.status();
        // A tunnel answers with an error of its own while nothing is behind it.
        (!status.is_server_error()).then_some(status == StatusCode::NO_CONTENT)
    }

    fn say(&self, state: AddressState, expires: Option<Timestamp>) {
        {
            let mut now = self.0.now.lock();
            if now.state == state && now.expires == expires {
                return;
            }
            // Different ways of not working are one trouble, and it began with the first.
            let is_same = matches!(state, AddressState::Works) == matches!(now.state, AddressState::Works);
            let since = if is_same { now.since } else { Timestamp::now() };
            // Without the address, because people send the log to others.
            match &state {
                AddressState::Works => tracing::info!("The web address works"),
                AddressState::Fails { .. } => tracing::warn!("The web address doesn't lead to the hub"),
                _ if !is_same => tracing::warn!("The web address doesn't work at the moment"),
                _ => {}
            }
            *now = Now { state, since, expires };
        }
        self.0.live.tell(To::Everyone, AWAY);
        self.0.live.tell(To::Everyone, NOTICES);
    }

    async fn notices(&self, asked: &Asked) -> anyhow::Result<Vec<Notice>> {
        let known = self.0.vault.web_address().await?;
        if known.from.is_none() || !self.0.vault.in_charge().await?.iter().any(|(user, _)| *user == asked.user) {
            return Ok(vec![]);
        }
        let now = self.0.now.lock().clone();
        Ok(notices(&known, &now, asked))
    }
}

fn notices(known: &KnownAddress, now: &Now, asked: &Asked) -> Vec<Notice> {
    let mut all = Vec::new();
    // While somebody sets it up, they see for themselves.
    let Some(address) = known.now.as_deref().map(plain) else { return all };
    let lasts = now.since.duration_until(asked.now) > WORTH_A_WORD;
    match &now.state {
        AddressState::SignIn { .. } => all.push(notice(
            format!("sign-in@{}", now.since.as_second()),
            "Your home's web address has stopped working".into(),
            format!("Sign in to Tailscale again to use {address}."),
            Weight::Urgent,
        )),
        AddressState::Fails { .. }
        | AddressState::Broken { .. }
        | AddressState::Forward { .. }
        | AddressState::Firewall
        | AddressState::Point { .. }
        | AddressState::NoPublicAddress
        | AddressState::SharedAddress
            if lasts =>
        {
            all.push(notice(
                format!("fails@{}", now.since.as_second()),
                "Your home's web address isn't working".into(),
                format!(
                    "Your hub can't be reached at {address}, so links you share and signing in on the web don't work."
                ),
                Weight::Matters,
            ));
        }
        _ => {}
    }
    if let Some(expires) = now.expires.filter(|expires| asked.now.duration_until(*expires) < SOON)
        && now.state == AddressState::Works
    {
        let day = expires.to_zoned_datetime(asked.zone.clone()).strftime("%-d %B");
        all.push(notice(
            format!("expires@{}", expires.as_second()),
            "Sign in to Tailscale again".into(),
            format!("Your home's web address stops working on {day} if you don't."),
            Weight::Matters,
        ));
    }
    if let Some((before, changed_at)) = &known.before
        && changed_at.duration_until(asked.now) < NEWS
    {
        all.push(notice(
            format!("changed@{}", changed_at.as_second()),
            "Your home's web address has changed".into(),
            format!(
                "It's {address} now. Meeting links that you sent with {} no longer work, and apps that use it need the new \
                 address.",
                plain(before)
            ),
            Weight::Matters,
        ));
    }
    all
}

/// What somebody typed, if it is a whole website and not a page of one.
fn web_address(typed: &str) -> Option<Url> {
    let typed = typed.trim().trim_end_matches('/');
    let whole = if typed.contains("://") { typed.into() } else { format!("https://{typed}") };
    Url::parse(&whole).ok().filter(|url| {
        url.scheme() == "https" && url.path() == "/" && url.query().is_none() && url.username().is_empty()
    })
}

fn has_name(url: &Url) -> bool {
    url.domain().is_some_and(|name| name.contains('.'))
}

fn plain(address: &str) -> &str {
    address.trim_start_matches("https://")
}

fn notice(id: String, title: String, text: String, weight: Weight) -> Notice {
    Notice {
        id,
        kind: "address".into(),
        icon: "🌐".into(),
        title,
        text,
        weight,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: Some(Thing::new(ThingKind::SetUp, "web-address")),
        presses: vec![],
    }
}

impl Lookout for AtAddress {
    fn id(&self) -> &'static str {
        "web-address"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.notices(asked).await.map_err(|error| error.to_string()) })
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn administrators_hear_of_an_address_that_does_not_work() {
        let began: Timestamp = "2027-01-10T12:00:00Z".parse().unwrap();
        let expires = began + SignedDuration::from_hours(24 * 30);
        let known = KnownAddress { from: None, now: Some("https://home.tail1234.ts.net".into()), before: None };
        let said = |known: &KnownAddress, state: AddressState, minutes| {
            let now = Now { state, since: began, expires: Some(expires) };
            let at = began + SignedDuration::from_mins(minutes);
            let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now: at, zone: TimeZone::UTC, clock_24: true };
            notices(known, &now, &asked).into_iter().map(|notice| notice.title).collect::<Vec<_>>()
        };
        let (days, fails) = (24 * 60, || AddressState::Fails { leads_elsewhere: false });
        assert!(said(&known, AddressState::Works, 0).is_empty());
        // The computer with the hub may only be starting again.
        assert!(said(&known, fails(), 10).is_empty());
        assert_eq!(said(&known, fails(), 40), ["Your home's web address isn't working"]);
        assert_eq!(said(&known, AddressState::Works, 25 * days), ["Sign in to Tailscale again"]);
        let sign_in = AddressState::SignIn { url: "https://login.tailscale.com/a/1".into() };
        assert_eq!(said(&known, sign_in.clone(), 0), ["Your home's web address has stopped working"]);
        // Whoever sets one up for the first time sees that for themselves.
        assert!(said(&KnownAddress { now: None, ..known.clone() }, sign_in, 0).is_empty());

        let moved = KnownAddress { before: Some(("https://cottage.tail1234.ts.net".into(), began)), ..known };
        assert_eq!(said(&moved, AddressState::Works, days), ["Your home's web address has changed"]);
        assert!(said(&moved, AddressState::Works, 15 * days).is_empty());
    }
}
