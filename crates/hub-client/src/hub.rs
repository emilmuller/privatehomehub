use std::{net::IpAddr, sync::Arc, time::Duration};

#[cfg(not(target_family = "wasm"))]
use hub_away::Flow;
use hub_crypto::{
    account::AccountKey,
    away::AwayKey,
    device::DeviceKey,
    password::{ExportKey, Login, PasswordError, Registration},
};
use hub_protocol::{
    Bytes, CodeLoginStarted, DEFAULT_PORT, FoundBackup, HubInfo, HubKey, HubLink, InspectLink, LinkDetails,
    LoginFinish, LoginStart, LoginStarted, NewDevice, PlaceConfig, Problem, RegisterFinish, RegisterStart,
    RegisterStarted, RestoreHome, Restored, RestoredHome, Secret, SignedIn, clean_name, prepared,
};
use reqwest::Response;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::watch;

use crate::{
    Error, SavedSession, Session,
    password::is_strong,
    phone::device_name,
    road::{Road, Whereabouts, key_at},
};

/// How long a small computer may take to start again with the databases of a large home.
const STARTS_WITHIN: Duration = Duration::from_secs(10 * 60);

/// A hub that was reached, before signing in.
#[derive(Clone)]
pub struct Hub {
    /// The same for every copy of this.
    pub(crate) road: Arc<Road>,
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

/// What somebody already has when they choose a password with a link.
pub(crate) struct Registering {
    pub device_key: DeviceKey,
    /// The one that a recovery code has opened.
    pub account_key: Option<AccountKey>,
    /// See [`Session::choose_code`].
    pub code: Option<Bytes>,
    pub sign_out_others: bool,
}

impl Registering {
    pub fn new(device_key: DeviceKey) -> Self {
        Self { device_key, account_key: None, code: None, sign_out_others: false }
    }
}

impl Hub {
    /// Reaches the hub at an address someone typed, such as `192.168.1.20` or `hub.example.com:443`.
    ///
    /// Nothing proves yet that this is the right hub. Signing in does.
    pub async fn find(address: &str) -> Result<Self, Error> {
        let address = complete(address);
        let key = key_at(&address).await?;
        Self::reach(Whereabouts { addresses: vec![address], ..Default::default() }, key).await
    }

    pub async fn from_link(link: &HubLink) -> Result<Self, Error> {
        let (addresses, place) = (link.addresses.clone(), link.place.clone());
        Self::reach(Whereabouts { addresses, place, name: Some(AwayKey::of_link(&link.secret)) }, link.hub_key).await
    }

    /// Reaches a hub this device has met before, and nothing else that may answer in its place. From elsewhere that takes
    /// what this device kept of somebody who used it there.
    pub async fn find_again(known: &KnownHub, saved: Option<&SavedSession>) -> Result<Self, Error> {
        let saved = saved.filter(|saved| saved.hub_key() == known.key);
        let mut whereabouts = saved.map(SavedSession::whereabouts).transpose()?.unwrap_or_default();
        whereabouts.addresses.extend(known.addresses.iter().cloned());
        whereabouts.addresses.sort();
        whereabouts.addresses.dedup();
        Self::reach(whereabouts, known.key).await
    }

    pub fn known(&self) -> KnownHub {
        KnownHub { name: self.info.name.clone(), addresses: self.road.addresses(), key: self.key() }
    }

    pub(crate) async fn reach(whereabouts: Whereabouts, key: HubKey) -> Result<Self, Error> {
        let (road, info) = Road::find(whereabouts, key).await?;
        Ok(Self { road, info })
    }

    /// One that cannot be reached now, with what it said about itself before.
    pub(crate) fn remembered(whereabouts: Whereabouts, key: HubKey, info: HubInfo) -> Result<Self, Error> {
        Ok(Self { road: Road::to(whereabouts, key)?, info })
    }

    /// Finds the hub with this key at one of the addresses and nowhere else.
    pub(crate) async fn reach_at(addresses: Vec<String>, key: HubKey) -> Result<Self, Error> {
        let (road, info) = Road::find_at(addresses, key).await?;
        Ok(Self { road, info })
    }

    pub fn info(&self) -> &HubInfo {
        &self.info
    }

    /// Packets that may get lost, to the hub and back, while this device is not at home.
    #[cfg(not(target_family = "wasm"))]
    pub fn flow(&self, number: u64) -> Option<Flow> {
        self.road.flow(number)
    }

    /// Rings when the hub is reached another way than before, at home or from elsewhere.
    pub fn turned(&self) -> watch::Receiver<()> {
        self.road.turned()
    }

    /// Whether this device is not at home.
    pub fn is_away(&self) -> bool {
        self.road.is_away()
    }

    pub fn key(&self) -> HubKey {
        self.road.key()
    }

    /// Whether the hub runs on this very computer, as far as its address tells.
    pub fn is_here(&self) -> bool {
        let Some(address) = self.address() else { return false };
        let host = address.rsplit_once(':').map_or(address.as_str(), |(host, _)| host).trim_matches(['[', ']']);
        // Nobody can listen at the address of another computer.
        host == "localhost" || host.parse().is_ok_and(|ip: IpAddr| std::net::UdpSocket::bind((ip, 0)).is_ok())
    }

    /// The link to set up this hub, if it is the one that was prepared with this secret, see [`hub_protocol::prepared`].
    pub fn prepared_link(&self, secret: &str) -> Option<HubLink> {
        let is_it = !self.info.claimed && self.info.proof.as_deref() == Some(&*prepared::proof(secret, &self.key()));
        is_it.then(|| HubLink {
            addresses: self.road.addresses(),
            hub_key: self.key(),
            secret: secret.to_owned(),
            place: None,
            recovery_code: None,
        })
    }

    /// The address that the hub answers at. Nothing while this device is not at home and goes through the internet.
    pub fn address(&self) -> Option<String> {
        self.road.addresses().into_iter().next().filter(|_| !self.road.is_away())
    }

    pub async fn inspect(&self, link: &HubLink) -> Result<LinkDetails, Error> {
        self.post("/links/inspect", &InspectLink { secret: link.secret.clone() }).await
    }

    /// Backups on the disks of the hub's computer, the newest first. Only for whoever sets up a new hub.
    pub async fn found_backups(&self, link: &HubLink) -> Result<Vec<FoundBackup>, Error> {
        self.post("/setup/backups", &InspectLink { secret: link.secret.clone() }).await
    }

    /// Restores a home from a backup onto this new hub. It starts again as the hub it was, and everyone can sign in
    /// there with the password they had.
    pub async fn restore(
        &self,
        link: &HubLink,
        place: PlaceConfig,
        recovery_key: Secret,
    ) -> Result<(Self, Restored), Error> {
        let asked = RestoreHome { secret: link.secret.clone(), place, recovery_key };
        let RestoredHome { restored, hub_key } = self.post("/setup/restore", &asked).await?;
        let started = async {
            loop {
                match Self::reach_at(self.road.addresses(), hub_key).await {
                    Ok(hub) => return hub,
                    Err(_) => hub_tasks::sleep(Duration::from_secs(1)).await,
                }
            }
        };
        let hub = hub_tasks::timeout(STARTS_WITHIN, started).await.map_err(|_| Error::Unreachable)?;
        Ok((hub, restored))
    }

    /// Creates an account with a link, or chooses a new password with a recovery link.
    pub async fn sign_up(&self, link: &HubLink, form: SignUp) -> Result<Session, Error> {
        self.register(link, form, Registering::new(DeviceKey::generate())).await
    }

    pub(crate) async fn register(&self, link: &HubLink, form: SignUp, with: Registering) -> Result<Session, Error> {
        let password = form.password;
        let is_strong = is_strong(&password, &[&form.username, &form.name]);
        let (registration, request) = Registration::start(&password).map_err(|_| Error::Protocol)?;
        let started: RegisterStarted = self
            .post("/auth/register/start", &RegisterStart { secret: link.secret.clone(), request: request.into() })
            .await?;
        let result = slow(move || registration.finish(&started.response.0)).await?;

        let keeps_account_key = with.account_key.is_some();
        let account_key = with.account_key.unwrap_or_else(AccountKey::generate);
        let device_key = with.device_key;
        let away_key = AwayKey::of_device(&device_key);
        let hub_name = form.hub_name.as_deref().and_then(|name| clean_name(name).ok());
        let request = RegisterFinish {
            secret: link.secret.clone(),
            username: form.username,
            person_name: form.name,
            hub_name: form.hub_name,
            upload: result.upload.into(),
            wrapped_account_key: account_key.wrap(&result.export_key).into(),
            is_strong,
            device: this_device(&device_key, &away_key),
            keeps_account_key,
            sign_out_others: with.sign_out_others,
        };
        let signed_in: SignedIn = self.post("/auth/register/finish", &request).await?;
        let mut hub = self.known_as(away_key).await?;
        // Whoever sets the hub up is the one who names it.
        if let Some(name) = hub_name {
            (hub.info.name, hub.info.claimed) = (name, true);
        }
        Ok(Session::new(hub, signed_in, device_key, account_key, with.code))
    }

    pub async fn sign_in(&self, username: &str, password: &str) -> Result<Session, Error> {
        self.sign_in_with(DeviceKey::generate(), username, password, None).await
    }

    /// For somebody who used this device before. The hub then knows that it is the same device.
    pub async fn sign_in_again(&self, saved: &SavedSession, password: &str) -> Result<Session, Error> {
        let code = saved.code().cloned();
        let session = self.sign_in_with(saved.device_key()?, saved.username(), password, code).await?;
        session.uses_passkey_of(saved);
        Ok(session)
    }

    async fn sign_in_with(
        &self,
        device_key: DeviceKey,
        username: &str,
        password: &str,
        code: Option<Bytes>,
    ) -> Result<Session, Error> {
        let is_strong = is_strong(password, &[username]);
        let (login, request) = Login::start(password).map_err(|_| Error::Protocol)?;
        let request = login_start(username, request, &device_key);
        let started: LoginStarted = self.post("/auth/login/start", &request).await?;
        let (signed_in, export_key) = self.finish(login, started, &device_key, Some(is_strong)).await?;
        let account_key =
            AccountKey::unwrap(&signed_in.wrapped_account_key.0, &export_key).map_err(|_| Error::Protocol)?;
        self.come_in(signed_in, device_key, account_key, code).await
    }

    /// For somebody who [chose a code](Session::choose_code) on this device.
    pub async fn sign_in_with_code(&self, saved: &SavedSession, code: &str) -> Result<Session, Error> {
        let (device_key, sealed) = (saved.device_key()?, saved.code().ok_or(Error::NoCode)?);
        let (login, request) = Login::start(code).map_err(|_| Error::Protocol)?;
        let request = login_start(saved.username(), request, &device_key);
        let CodeLoginStarted { login: started, left } = self.post("/auth/login/code", &request).await?;
        let (signed_in, export_key) =
            self.finish(login, started, &device_key, None).await.map_err(|error| match error {
                Error::WrongPassword => Error::WrongCode { left },
                other => other,
            })?;
        let account_key = AccountKey::unwrap(&sealed.0, &export_key).map_err(|_| Error::NoCode)?;
        let session = self.come_in(signed_in, device_key, account_key, Some(sealed.clone())).await?;
        session.uses_passkey_of(saved);
        Ok(session)
    }

    async fn finish(
        &self,
        login: Login,
        started: LoginStarted,
        device_key: &DeviceKey,
        is_strong: Option<bool>,
    ) -> Result<(SignedIn, ExportKey), Error> {
        let (finish, export_key) = self.prove(login, started, device_key, is_strong).await?;
        Ok((self.post("/auth/login/finish", &finish).await?, export_key))
    }

    /// Only somebody who knows the password can say this.
    async fn prove(
        &self,
        login: Login,
        started: LoginStarted,
        device_key: &DeviceKey,
        is_strong: Option<bool>,
    ) -> Result<(LoginFinish, ExportKey), Error> {
        let (hub, device) = (self.key(), device_key.public_key());
        let result = slow(move || login.finish(&started.response.0, &hub, &device)).await?;
        let finish = LoginFinish { login_id: started.login_id, finalization: result.finalization.into(), is_strong };
        Ok((finish, result.export_key))
    }

    /// The same for somebody who is signed in already.
    pub(crate) async fn prove_password(
        &self,
        username: &str,
        password: &str,
        device_key: &DeviceKey,
    ) -> Result<LoginFinish, Error> {
        let (login, request) = Login::start(password).map_err(|_| Error::Protocol)?;
        let started: LoginStarted = self.post("/auth/login/start", &login_start(username, request, device_key)).await?;
        Ok(self.prove(login, started, device_key, None).await?.0)
    }

    pub(crate) async fn come_in(
        &self,
        signed_in: SignedIn,
        device_key: DeviceKey,
        account_key: AccountKey,
        code: Option<Bytes>,
    ) -> Result<Session, Error> {
        let mut hub = self.known_as(AwayKey::of_device(&device_key)).await?;
        hub.info = signed_in.me.hub.clone();
        Ok(Session::new(hub, signed_in, device_key, account_key, code))
    }

    pub(crate) async fn known_as(&self, key: AwayKey) -> Result<Self, Error> {
        Ok(Self { road: self.road.clone().known_as(key).await?, info: self.info.clone() })
    }

    pub(crate) async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        let (http, address) = self.road.now(false);
        read(http.post(url(&address, path)).json(body).send().await?).await
    }
}

/// Stretching a password takes a good part of a second on purpose, so it gets a thread of its own.
pub(crate) async fn slow<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, PasswordError> + Send + 'static,
) -> Result<T, Error> {
    let result = hub_tasks::spawn_blocking(work).await.map_err(|_| Error::Protocol)?;
    result.map_err(|error| match error {
        PasswordError::WrongPassword => Error::WrongPassword,
        PasswordError::Malformed => Error::Protocol,
    })
}

fn login_start(username: &str, request: Vec<u8>, device: &DeviceKey) -> LoginStart {
    let device = this_device(device, &AwayKey::of_device(device));
    LoginStart { username: username.into(), request: request.into(), device }
}

pub(crate) fn this_device(key: &DeviceKey, away_key: &AwayKey) -> NewDevice {
    NewDevice {
        name: device_name(),
        platform: if cfg!(target_family = "wasm") { "browser" } else { std::env::consts::OS }.into(),
        public_key: key.public_key().as_bytes().to_vec().into(),
        away: Some(away_key.name().to_vec().into()),
    }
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
