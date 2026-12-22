use std::time::Duration;

use futures::future::select_ok;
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

use crate::{Error, SavedSession, Session};

/// A hub that was reached, before signing in.
#[derive(Clone)]
pub struct Hub {
    pub(crate) http: Client,
    /// `host:port` that worked, followed by the others that are known.
    pub(crate) addresses: Vec<String>,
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

    pub fn known(&self) -> KnownHub {
        KnownHub { name: self.info.name.clone(), addresses: self.addresses.clone(), key: self.key }
    }

    /// Tries all addresses at once and keeps the first where the hub with this key answers.
    pub(crate) async fn reach(addresses: Vec<String>, key: HubKey) -> Result<Self, Error> {
        let http = client(Trust::Only(key))?;
        let attempts = addresses.iter().map(|address| {
            let request = http.get(url(address, "/hub"));
            Box::pin(async move { Ok::<_, Error>((address.clone(), read::<HubInfo>(request.send().await?).await?)) })
        });
        if addresses.is_empty() {
            return Err(Error::Unreachable);
        }
        let ((address, info), _) = select_ok(attempts).await?;
        let mut sorted = vec![address];
        sorted.extend(addresses.into_iter().filter(|other| *other != sorted[0]).collect::<Vec<_>>());
        Ok(Self { http, addresses: sorted, key, info })
    }

    pub fn info(&self) -> &HubInfo {
        &self.info
    }

    pub fn key(&self) -> HubKey {
        self.key
    }

    pub fn address(&self) -> &str {
        &self.addresses[0]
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
        read(self.http.post(url(self.address(), path)).json(body).send().await?).await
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

fn this_device(key: &DeviceKey) -> NewDevice {
    NewDevice {
        name: gethostname::gethostname()
            .into_string()
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or("Computer".into()),
        platform: std::env::consts::OS.into(),
        public_key: key.public_key().as_bytes().to_vec().into(),
    }
}

fn client(trust: Trust) -> Result<Client, Error> {
    let tls = client_config(trust).map_err(|_| Error::Protocol)?;
    Client::builder()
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
