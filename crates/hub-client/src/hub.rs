use std::{
    pin::pin,
    sync::{Arc, OnceLock, PoisonError, RwLock},
    time::Duration,
};

use futures::{
    FutureExt,
    future::{Either, select, select_ok},
};
use hub_crypto::{
    account::AccountKey,
    device::DeviceKey,
    password::{Login, PasswordError, Registration},
};
use hub_protocol::{
    DEFAULT_PORT, HubInfo, HubKey, HubLink, InspectLink, LinkDetails, LoginFinish, LoginStart, LoginStarted, NewDevice,
    Problem, RegisterFinish, RegisterStart, RegisterStarted, SignedIn,
};
use hub_tls::{LearnedKey, Trust, client_config};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Error, SavedSession, Session, nearby};

/// How long a hub that is not where it used to be gets to say where it is now.
const PATIENCE: Duration = Duration::from_secs(2);

/// How many addresses of a hub are worth remembering.
const MOST: usize = 12;

/// A hub that was reached, before signing in.
#[derive(Clone)]
pub struct Hub {
    pub(crate) http: Client,
    /// `host:port` that worked last, followed by the others that are known. The same for every copy of this.
    addresses: Arc<RwLock<Vec<String>>>,
    pub(crate) key: HubKey,
    pub(crate) info: HubInfo,
}

/// Where to find a hub again. Contains nothing secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownHub {
    pub name: String,
    pub addresses: Vec<String>,
    pub key: HubKey,
}

/// What a new user fills in.
pub struct SignUp {
    pub username: String,
    /// The user's own name.
    pub name: String,
    pub password: String,
    /// Name for the hub, when setting it up.
    pub hub_name: Option<String>,
}

impl Hub {
    /// Reaches the hub at an address someone typed, such as `192.168.1.20` or `hub.example.com:443`.
    ///
    /// Nothing proves yet that this is the right hub. Signing in does.
    pub async fn find(address: &str) -> Result<Self, Error> {
        let address = complete(address);
        let learned = LearnedKey::default();
        let client = client(Trust::Learn(learned.clone()))?;
        read::<HubInfo>(client.get(url(&address, "/hub")).send().await?).await?;
        let key = learned.get().ok_or(Error::Protocol)?;
        Self::reach(vec![address], key).await
    }

    pub async fn from_link(link: &HubLink) -> Result<Self, Error> {
        Self::reach(link.addresses.clone(), link.hub_key).await
    }

    /// Reaches a hub this device has met before, and nothing else that may answer in its place.
    pub async fn find_again(known: &KnownHub) -> Result<Self, Error> {
        Self::reach(known.addresses.clone(), known.key).await
    }

    /// A hub this device has met before, without asking whether it is there. The first request shows that.
    pub(crate) fn assume(known: &KnownHub) -> Result<Self, Error> {
        let http = client(Trust::Only(known.key))?;
        let info = HubInfo { name: known.name.clone(), version: String::new(), claimed: true };
        if known.addresses.is_empty() {
            return Err(Error::Unreachable);
        }
        Ok(Self { http, addresses: Arc::new(RwLock::new(known.addresses.clone())), key: known.key, info })
    }

    pub fn known(&self) -> KnownHub {
        KnownHub { name: self.info.name.clone(), addresses: self.addresses(), key: self.key }
    }

    /// Finds the hub with this key at one of the addresses, or wherever else on this network it is now.
    pub(crate) async fn reach(addresses: Vec<String>, key: HubKey) -> Result<Self, Error> {
        let http = client(Trust::Only(key))?;
        let (address, info) = look_for(&http, &addresses, key).await?;
        Ok(Self::new(http, addresses, address, key, info))
    }

    /// Finds the hub with this key at one of the addresses and nowhere else.
    pub(crate) async fn reach_at(addresses: Vec<String>, key: HubKey) -> Result<Self, Error> {
        let http = client(Trust::Only(key))?;
        let (address, info) = ask(&http, &addresses).await?;
        Ok(Self::new(http, addresses, address, key, info))
    }

    fn new(http: Client, addresses: Vec<String>, working: String, key: HubKey, info: HubInfo) -> Self {
        let hub = Self { http, addresses: Arc::new(RwLock::new(addresses)), key, info };
        hub.goes_by(working);
        hub
    }

    /// Finds the hub again after it stopped answering. This device may have moved to another network, or the hub got
    /// another address.
    pub(crate) async fn look_again(&self) -> Result<(), Error> {
        let (address, _) = look_for(&self.http, &self.addresses(), self.key).await?;
        self.goes_by(address);
        Ok(())
    }

    pub(crate) fn addresses(&self) -> Vec<String> {
        self.addresses.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// From now on this address comes first.
    fn goes_by(&self, address: String) {
        let mut addresses = self.addresses.write().unwrap_or_else(PoisonError::into_inner);
        addresses.retain(|other| *other != address);
        addresses.insert(0, address);
    }

    /// Remembers what the hub itself says about where it is, for when it does not answer where it does now.
    pub(crate) fn learn(&self, more: &[String]) {
        let mut addresses = self.addresses.write().unwrap_or_else(PoisonError::into_inner);
        let working = addresses[0].clone();
        // The hub may not know every way that leads to it, so the others stay too.
        let others: Vec<_> = addresses.drain(1..).filter(|address| !more.contains(address)).collect();
        addresses.extend(more.iter().filter(|address| **address != working).cloned());
        addresses.extend(others);
        addresses.truncate(MOST);
    }

    pub fn info(&self) -> &HubInfo {
        &self.info
    }

    pub fn key(&self) -> HubKey {
        self.key
    }

    /// The address that worked last.
    pub fn address(&self) -> String {
        self.addresses.read().unwrap_or_else(PoisonError::into_inner)[0].clone()
    }

    pub async fn inspect(&self, link: &HubLink) -> Result<LinkDetails, Error> {
        self.post("/links/inspect", &InspectLink { secret: link.secret.clone() }).await
    }

    /// Creates an account with a link, or chooses a new password with a recovery link.
    pub async fn sign_up(&self, link: &HubLink, form: SignUp) -> Result<Session, Error> {
        let password = form.password;
        let (registration, request) = Registration::start(&password).map_err(|_| Error::Protocol)?;
        let started: RegisterStarted = self
            .post("/auth/register/start", &RegisterStart { secret: link.secret.clone(), request: request.into() })
            .await?;
        let result = slow(move || registration.finish(&started.response.0)).await?;

        let account_key = AccountKey::generate();
        let device_key = DeviceKey::generate();
        let request = RegisterFinish {
            secret: link.secret.clone(),
            username: form.username,
            person_name: form.name,
            hub_name: form.hub_name,
            upload: result.upload.into(),
            wrapped_account_key: account_key.wrap(&result.export_key).into(),
            device: this_device(&device_key),
        };
        let signed_in: SignedIn = self.post("/auth/register/finish", &request).await?;
        Ok(Session::new(self.clone(), signed_in, device_key, account_key))
    }

    pub async fn sign_in(&self, username: &str, password: &str) -> Result<Session, Error> {
        self.sign_in_with(DeviceKey::generate(), username, password).await
    }

    /// For somebody who used this device before. The hub then knows that it is the same device.
    pub async fn sign_in_again(&self, saved: &SavedSession, password: &str) -> Result<Session, Error> {
        self.sign_in_with(saved.device_key()?, saved.username(), password).await
    }

    async fn sign_in_with(&self, device_key: DeviceKey, username: &str, password: &str) -> Result<Session, Error> {
        let (login, request) = Login::start(password).map_err(|_| Error::Protocol)?;
        let request =
            LoginStart { username: username.into(), request: request.into(), device: this_device(&device_key) };
        let started: LoginStarted = self.post("/auth/login/start", &request).await?;

        let (hub, device) = (self.key, device_key.public_key());
        let result = slow(move || login.finish(&started.response.0, &hub, &device)).await?;
        let finish = LoginFinish { login_id: started.login_id, finalization: result.finalization.into() };
        let signed_in: SignedIn = self.post("/auth/login/finish", &finish).await?;
        let account_key =
            AccountKey::unwrap(&signed_in.wrapped_account_key.0, &result.export_key).map_err(|_| Error::Protocol)?;
        Ok(Session::new(self.clone(), signed_in, device_key, account_key))
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        read(self.http.post(url(&self.address(), path)).json(body).send().await?).await
    }
}

/// Asks at all addresses at once, and takes the first where the hub answers.
async fn ask(http: &Client, addresses: &[String]) -> Result<(String, HubInfo), Error> {
    let attempts = addresses.iter().map(|address| {
        let request = http.get(url(address, "/hub"));
        async move { Ok((address.clone(), read::<HubInfo>(request.send().await?).await?)) }.boxed()
    });
    if addresses.is_empty() {
        return Err(Error::Unreachable);
    }
    select_ok(attempts).await.map(|(answer, _)| answer)
}

/// The same, and if that takes a while or fails, the hub may have a new address on this network.
async fn look_for(http: &Client, addresses: &[String], key: HubKey) -> Result<(String, HubInfo), Error> {
    let around = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let addresses = nearby::whereabouts(key, PATIENCE).await.ok_or(Error::Unreachable)?;
        ask(http, &addresses).await
    };
    // What went wrong where the hub should be says more than that nobody else saw it.
    match select(pin!(ask(http, addresses)), pin!(around)).await {
        Either::Left((Ok(answer), _)) | Either::Right((Ok(answer), _)) => Ok(answer),
        Either::Left((Err(error), around)) => around.await.map_err(|_| error),
        Either::Right((Err(_), asked)) => asked.await,
    }
}

/// Stretching a password takes a good part of a second on purpose, so it gets a thread of its own.
async fn slow<T: Send + 'static>(work: impl FnOnce() -> Result<T, PasswordError> + Send + 'static) -> Result<T, Error> {
    let result = tokio::task::spawn_blocking(work).await.map_err(|_| Error::Protocol)?;
    result.map_err(|error| match error {
        PasswordError::WrongPassword => Error::WrongPassword,
        PasswordError::Malformed => Error::Protocol,
    })
}

static NAME: OnceLock<String> = OnceLock::new();

/// What this device is called, for systems that do not tell every program, such as those of phones. Call it once,
/// before anybody signs in.
pub fn call_this_device(name: &str) {
    if !name.trim().is_empty() {
        let _ = NAME.set(name.trim().into());
    }
}

fn this_device(key: &DeviceKey) -> NewDevice {
    let from_system = || gethostname::gethostname().into_string().ok().filter(|name| !name.is_empty());
    NewDevice {
        name: NAME.get().cloned().or_else(from_system).unwrap_or("Computer".into()),
        platform: std::env::consts::OS.into(),
        public_key: key.public_key().as_bytes().to_vec().into(),
    }
}

fn client(trust: Trust) -> Result<Client, Error> {
    let tls = client_config(trust).map_err(|_| Error::Protocol)?;
    let builder = Client::builder();
    // A phone that leaves the house takes its connections with it. Without this, they look alive for minutes.
    #[cfg(any(target_os = "android", target_os = "linux"))]
    let builder = builder.tcp_user_timeout(Duration::from_secs(10));
    builder
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .no_proxy() // The hub is at home. A proxy would only be in the way, or in the middle.
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .build()
        .map_err(|_| Error::Protocol)
}

pub(crate) fn url(address: &str, path: &str) -> String {
    format!("https://{address}/v1{path}")
}

pub(crate) async fn read<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    if response.status().is_success() { Ok(response.json().await?) } else { Err(problem(response).await) }
}

pub(crate) async fn problem(response: Response) -> Error {
    match response.json::<Problem>().await {
        Ok(problem) => problem.into(),
        Err(_) => Error::Protocol,
    }
}

/// Turns what people type into `host:port`.
fn complete(address: &str) -> String {
    let address = address.trim().trim_start_matches("https://").trim_end_matches('/');
    let has_port = address
        .rsplit_once(':')
        .is_some_and(|(host, port)| port.parse::<u16>().is_ok() && (!host.contains(':') || host.ends_with(']')));
    if has_port {
        address.into()
    } else if address.contains(':') && !address.starts_with('[') {
        format!("[{address}]:{DEFAULT_PORT}")
    } else {
        format!("{address}:{DEFAULT_PORT}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_addresses_are_completed() {
        assert_eq!(complete(" 192.168.1.20 "), "192.168.1.20:7443");
        assert_eq!(complete("https://hub.example.com:443/"), "hub.example.com:443");
        assert_eq!(complete("fd00::1"), "[fd00::1]:7443");
        assert_eq!(complete("[fd00::1]:99"), "[fd00::1]:99");
    }
}
