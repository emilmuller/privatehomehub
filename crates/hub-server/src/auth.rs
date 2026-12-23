use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{ConnectInfo, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_crypto::{device::DevicePublicKey, password::PendingLogin, secret::hash_secret};
use hub_live::To;
use hub_protocol::{
    InspectLink, LinkDetails, LinkPurpose, LoginFinish, LoginStart, LoginStarted, Me, NewDevice, ProblemCode,
    RegisterFinish, RegisterStart, RegisterStarted, SignedIn as SignedInReply, clean_name, normalize_username,
};
use hub_vault::NewAccount;
use hub_web::{ApiError, SignedIn};
use uuid::Uuid;

use crate::{
    app::{App, LOGIN_TIMEOUT},
    away::endpoint,
    live::{ACCOUNTS, DEVICES},
    throttle::Throttle,
};

pub fn router() -> Router<App> {
    Router::new()
        .route("/links/inspect", post(inspect_link))
        .route("/auth/register/start", post(register_start))
        .route("/auth/register/finish", post(register_finish))
        .route("/auth/login/start", post(login_start))
        .route("/auth/login/finish", post(login_finish))
        .route("/auth/sign-out", post(sign_out))
        .route("/me", get(me))
}

/// Sign-ins between their two steps, and the brakes against guessing.
pub struct Logins {
    waiting: Mutex<HashMap<Uuid, Waiting>>,
    /// Someone trying many passwords for one account from one place.
    by_place: Throttle<(IpAddr, String)>,
    /// Someone trying from many places. More patient, so that nobody can easily lock out a family member.
    by_account: Throttle<String>,
}

struct Waiting {
    login: PendingLogin,
    user_id: Option<Uuid>,
    device: CheckedDevice,
    username: String,
    place: IpAddr,
    since: Instant,
}

impl Default for Logins {
    fn default() -> Self {
        Self {
            waiting: Mutex::default(),
            by_place: Throttle::new(6, Duration::from_secs(5 * 60)),
            by_account: Throttle::new(40, Duration::from_secs(30)),
        }
    }
}

impl Logins {
    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Waiting>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn add(&self, waiting: Waiting) -> Result<Uuid, ApiError> {
        let mut list = self.waiting();
        list.retain(|_, w| w.since.elapsed() < LOGIN_TIMEOUT);
        if list.len() >= 1_000 {
            return Err(slow_down());
        }
        let id = Uuid::new_v4();
        list.insert(id, waiting);
        Ok(id)
    }

    fn take(&self, id: Uuid) -> Option<Waiting> {
        self.waiting().remove(&id).filter(|w| w.since.elapsed() < LOGIN_TIMEOUT)
    }
}

struct CheckedDevice {
    name: String,
    platform: String,
    key: DevicePublicKey,
    away: Option<[u8; 32]>,
}

impl CheckedDevice {
    fn new(device: NewDevice) -> Result<Self, ApiError> {
        let key = DevicePublicKey::from_bytes(&device.public_key.0)
            .map_err(|_| ApiError::bad_request("The device key is not valid"))?;
        let away = device.away.as_ref().map(endpoint).transpose()?;
        Ok(Self { name: clean_name(&device.name)?, platform: clean_name(&device.platform)?, key, away })
    }

    fn as_new(&self) -> hub_vault::NewDevice<'_> {
        hub_vault::NewDevice { name: &self.name, platform: &self.platform, key: &self.key, away: self.away }
    }
}

fn slow_down() -> ApiError {
    ApiError::new(ProblemCode::SlowDown, "Too many attempts. Please wait a little and try again")
}

fn wrong_password() -> ApiError {
    ApiError::new(ProblemCode::WrongPassword, "Wrong username or password")
}

fn malformed() -> ApiError {
    ApiError::bad_request("The sign-in message is not valid")
}

async fn inspect_link(State(app): State<App>, Json(body): Json<InspectLink>) -> Result<Json<LinkDetails>, ApiError> {
    let link = app.vault.link(&body.secret).await?;
    Ok(Json(LinkDetails {
        purpose: link.purpose,
        hub_name: app.vault.hub().await?.name,
        person_name: app.home.person(link.person_id).await?.map(|person| person.name),
        username: app.vault.account_of(link.person_id).await?.map(|account| account.username),
    }))
}

async fn register_start(
    State(app): State<App>,
    Json(body): Json<RegisterStart>,
) -> Result<Json<RegisterStarted>, ApiError> {
    let link = app.vault.link(&body.secret).await?;
    let response = app.passwords.register(&body.request.0, link.user_id.as_bytes()).map_err(|_| malformed())?;
    Ok(Json(RegisterStarted { response: response.into() }))
}

async fn register_finish(
    State(app): State<App>,
    Json(body): Json<RegisterFinish>,
) -> Result<Json<SignedInReply>, ApiError> {
    let link = app.vault.link(&body.secret).await?;
    let device = CheckedDevice::new(body.device)?;
    let password_record = app.passwords.record(&body.upload.0).map_err(|_| malformed())?;
    let hub_name = body.hub_name.as_deref().map(clean_name).transpose()?;

    let username = if link.purpose == LinkPurpose::Recover {
        String::new() // The account keeps the one it has.
    } else {
        let username = normalize_username(&body.username)
            .map_err(|error| ApiError::bad_request(format!("The username {error}")))?;
        // Checked before the person is created. The database has the last word if two people pick it at once.
        if app.vault.credentials(&username).await?.is_some() {
            return Err(hub_vault::VaultError::UsernameTaken.into());
        }
        // First the person, then the account: if this is interrupted, using the link again picks up where it stopped.
        app.home.ensure_person(link.person_id, &clean_name(&body.person_name)?).await?;
        username
    };
    let account = NewAccount {
        username: &username,
        password_record: &password_record,
        wrapped_account_key: &body.wrapped_account_key.0,
        hub_name: hub_name.as_deref(),
    };
    let token = app.vault.redeem_link(&link, account, device.as_new()).await?;
    app.live.tell(To::Everyone, ACCOUNTS);
    if link.purpose == LinkPurpose::Claim {
        let _ = std::fs::remove_file(&app.about.setup_link_file);
        tracing::info!("The hub now belongs to {username}");
    }
    signed_in(&app, token).await
}

async fn login_start(
    State(app): State<App>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Json(body): Json<LoginStart>,
) -> Result<Json<LoginStarted>, ApiError> {
    // A name that cannot exist gets the same answer as one that does not.
    let username = normalize_username(&body.username).map_err(|_| wrong_password())?;
    let device = CheckedDevice::new(body.device)?;
    let place = from.ip();
    if !app.logins.by_place.attempt((place, username.clone())) || !app.logins.by_account.attempt(username.clone()) {
        return Err(slow_down());
    }
    let credentials = app.vault.credentials(&username).await?;
    let (user_id, record) = match &credentials {
        Some(found) => (Some(found.user_id), Some(found.password_record.as_slice())),
        None => (None, None),
    };
    // Always 16 bytes and always the same for the same name, so the answer does not give away which case it is.
    let account = user_id.map_or_else(|| hash_secret(&username)[..16].to_vec(), |id| id.as_bytes().to_vec());
    let (login, response) =
        app.passwords.login(&body.request.0, &account, record, &device.key).map_err(|_| malformed())?;
    let login_id = app.logins.add(Waiting { login, user_id, device, username, place, since: Instant::now() })?;
    Ok(Json(LoginStarted { login_id, response: response.into() }))
}

async fn login_finish(State(app): State<App>, Json(body): Json<LoginFinish>) -> Result<Json<SignedInReply>, ApiError> {
    let waiting = app.logins.take(body.login_id).ok_or_else(wrong_password)?;
    waiting.login.finish(&body.finalization.0).map_err(|_| wrong_password())?;
    let user_id = waiting.user_id.ok_or_else(wrong_password)?;
    app.logins.by_account.succeeded(&waiting.username);
    app.logins.by_place.succeeded(&(waiting.place, waiting.username));
    let token = app.vault.sign_in(user_id, waiting.device.as_new()).await?;
    signed_in(&app, token).await
}

async fn signed_in(app: &App, token: String) -> Result<Json<SignedInReply>, ApiError> {
    let device = app
        .vault
        .device_for_token(&token)
        .await?
        .ok_or_else(|| ApiError::internal("a device that just signed in is missing"))?;
    app.live.tell(To::User(device.user_id), DEVICES);
    Ok(Json(SignedInReply {
        token,
        wrapped_account_key: app.vault.wrapped_account_key(device.user_id).await?.into(),
        me: app.me(&device).await?,
    }))
}

async fn me(State(app): State<App>, device: SignedIn) -> Result<Json<Me>, ApiError> {
    app.me(&device).await.map(Json)
}

async fn sign_out(State(app): State<App>, device: SignedIn) -> Result<StatusCode, ApiError> {
    app.vault.sign_out(&device, device.device_id).await?;
    app.live.tell(To::User(device.user_id), DEVICES);
    Ok(StatusCode::NO_CONTENT)
}
