use std::{
    collections::HashMap,
    convert::Infallible,
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{ConnectInfo, FromRequestParts, State},
    http::{StatusCode, request::Parts},
    routing::{delete, get, post},
};
use hub_crypto::{device::DevicePublicKey, password::PendingLogin, secret::hash_secret};
use hub_live::To;
use hub_protocol::{
    CodeFinish, CodeLoginStarted, CodeStart, CodeStarted, DeviceKind, InspectLink, LinkDetails, LinkPurpose,
    LoginFinish, LoginStart, LoginStarted, Me, NewDevice, NewPasswordFinish, NewPasswordStart, NewPasswordStarted,
    PasswordState, ProblemCode, Proof, RegisterFinish, RegisterStart, RegisterStarted, Role,
    SignedIn as SignedInReply, clean_name, normalize_username,
};
use hub_vault::{NewAccount, NewPassword};
use hub_web::{ApiError, SignedIn};
use parking_lot::Mutex;
use uuid::Uuid;

use crate::{
    app::{App, LOGIN_TIMEOUT},
    away::endpoint,
    live::ACCOUNTS,
    manage::say,
    passkeys,
    throttle::Throttle,
};

pub fn router() -> Router<App> {
    Router::new()
        .route("/links/inspect", post(inspect_link))
        .route("/auth/register/start", post(register_start))
        .route("/auth/register/finish", post(register_finish))
        .route("/auth/login/start", post(login_start))
        .route("/auth/login/code", post(login_with_code))
        .route("/auth/login/finish", post(login_finish))
        .route("/auth/code", delete(forget_code))
        .route("/auth/code/start", post(choose_code))
        .route("/auth/code/finish", post(code_chosen))
        .route("/auth/password", get(password))
        .route("/auth/password/start", post(choose_password))
        .route("/auth/password/finish", post(password_chosen))
        .route("/auth/lock", post(lock))
        .route("/auth/sign-out", post(sign_out))
        .route("/me", get(me))
}

/// All of the above that a page can use before somebody has signed in there.
pub fn for_strangers() -> Router<App> {
    Router::new().route("/auth/login/start", post(login_start)).route("/auth/login/finish", post(login_finish))
}

/// In the extensions of whatever a page asks.
#[derive(Clone, Copy)]
pub struct InBrowser;

/// What somebody signs in with now.
pub struct With(pub DeviceKind);

impl<S: Sync> FromRequestParts<S> for With {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(Self(if parts.extensions.get::<InBrowser>().is_some() { DeviceKind::Browser } else { DeviceKind::App }))
    }
}

/// Sign-ins between their two steps, and the brakes against guessing.
pub struct Logins {
    waiting: Mutex<HashMap<Uuid, Waiting>>,
    /// Someone trying many passwords for one account from one place.
    by_place: Throttle<(IpAddr, String)>,
    /// Someone trying from many places. More patient, so that nobody can easily lock out a family member.
    by_account: Throttle<String>,
    /// The same for everybody on the internet. There are more of them, so somebody who tries many names from one place is
    /// slowed down too. At home nobody notices anything of them.
    from_there: Throttle<IpAddr>,
    on_the_web: Throttle<String>,
}

/// After so many tries for one account from the internet, somebody is guessing.
const IS_GUESSING: u32 = 20;

struct Waiting {
    login: PendingLogin,
    /// Whether it is about a code. That gets in, but says less about who somebody is than the password.
    is_code: bool,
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
            from_there: Throttle::new(10, Duration::from_secs(5 * 60)),
            on_the_web: Throttle::new(100, Duration::from_secs(30)),
        }
    }
}

impl Logins {
    /// Whether somebody may try to sign in now.
    fn may_try(&self, kind: DeviceKind, place: IpAddr, username: &str) -> bool {
        if kind == DeviceKind::Browser {
            return self.from_there.attempt(place) && self.on_the_web.attempt(username.into());
        }
        self.by_place.attempt((place, username.into())) && self.by_account.attempt(username.into())
    }

    fn succeeded(&self, kind: DeviceKind, place: IpAddr, username: String) {
        if kind == DeviceKind::Browser {
            self.from_there.succeeded(&place);
            return self.on_the_web.succeeded(&username);
        }
        self.by_account.succeeded(&username);
        self.by_place.succeeded(&(place, username));
    }

    /// How often somebody on the internet has tried to guess the password of this account within the last hour, if that
    /// is more than anybody mistypes theirs.
    pub fn guesses(&self, username: &str) -> Option<u32> {
        Some(self.on_the_web.count(&username.to_owned())).filter(|count| *count >= IS_GUESSING)
    }

    fn waiting(&self) -> parking_lot::MutexGuard<'_, HashMap<Uuid, Waiting>> {
        self.waiting.lock()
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

pub(crate) struct CheckedDevice {
    pub name: String,
    pub platform: String,
    pub kind: DeviceKind,
    key: DevicePublicKey,
    away: Option<[u8; 32]>,
}

impl CheckedDevice {
    pub(crate) fn new(device: NewDevice, kind: DeviceKind) -> Result<Self, ApiError> {
        let key = DevicePublicKey::from_bytes(&device.public_key.0)
            .map_err(|_| ApiError::bad_request("The device key is not valid"))?;
        let away = device.away.as_ref().map(endpoint).transpose()?;
        Ok(Self { name: clean_name(&device.name)?, platform: clean_name(&device.platform)?, kind, key, away })
    }

    pub(crate) fn as_new(&self) -> hub_vault::NewDevice<'_> {
        let (name, platform) = (&self.name, &self.platform);
        hub_vault::NewDevice { name, platform, key: &self.key, away: self.away, kind: self.kind }
    }

    pub(crate) fn key(&self) -> &DevicePublicKey {
        &self.key
    }
}

pub(crate) fn slow_down() -> ApiError {
    ApiError::new(ProblemCode::SlowDown, "Too many attempts. Please wait a moment and try again")
}

fn wrong_password() -> ApiError {
    ApiError::new(ProblemCode::WrongPassword, "Wrong username or password")
}

fn malformed() -> ApiError {
    ApiError::bad_request("The sign-in message is not valid")
}

async fn inspect_link(State(app): State<App>, Json(body): Json<InspectLink>) -> Result<Json<LinkDetails>, ApiError> {
    let link = app.vault.link(&body.secret).await?;
    let carers = match link.role {
        Role::Child => app.vault.carers().await?.remove(&link.person_id).unwrap_or_default(),
        _ => vec![],
    };
    let people = app.home.people().await?;
    let name = |id: Uuid| people.iter().find(|person| person.id == id).map(|person| person.name.clone());
    Ok(Json(LinkDetails {
        purpose: link.purpose,
        hub_name: app.vault.hub().await?.name,
        person_name: name(link.person_id),
        managed_by: carers.into_iter().filter_map(name).collect(),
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
    With(kind): With,
    Json(body): Json<RegisterFinish>,
) -> Result<Json<SignedInReply>, ApiError> {
    let link = app.vault.link(&body.secret).await?;
    let device = CheckedDevice::new(body.device, kind)?;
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
        password: NewPassword {
            record: &password_record,
            wrapped_account_key: &body.wrapped_account_key.0,
            is_strong: body.is_strong,
        },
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
    With(kind): With,
    Json(body): Json<LoginStart>,
) -> Result<Json<LoginStarted>, ApiError> {
    // A name that cannot exist gets the same answer as one that does not.
    let username = normalize_username(&body.username).map_err(|_| wrong_password())?;
    let device = CheckedDevice::new(body.device, kind)?;
    let place = from.ip();
    if !app.logins.may_try(kind, place, &username) {
        return Err(slow_down());
    }
    // Everybody on the internet can try, so a password that is easy to guess gets the same answer as a wrong one.
    // Nobody on the internet should get in with a password that is easy to guess, even while somebody tries things out.
    let any_password = app.about.any_password_in_browsers && app.apps.public_address().is_none();
    let may_come = |is_strong: Option<bool>| kind != DeviceKind::Browser || is_strong == Some(true) || any_password;
    let credentials = app.vault.credentials(&username).await?.filter(|found| may_come(found.is_strong));
    let (user_id, record) = match &credentials {
        Some(found) => (Some(found.user_id), Some(found.password_record.as_slice())),
        None => (None, None),
    };
    // Always 16 bytes and always the same for the same name, so the answer does not give away which case it is.
    let account = user_id.map_or_else(|| hash_secret(&username)[..16].to_vec(), |id| id.as_bytes().to_vec());
    let (login, response) =
        app.passwords.login(&body.request.0, &account, record, &device.key).map_err(|_| malformed())?;
    let login_id =
        app.logins.add(Waiting { login, is_code: false, user_id, device, username, place, since: Instant::now() })?;
    Ok(Json(LoginStarted { login_id, response: response.into() }))
}

/// The same as with a password, only that the device has to be the one the code was chosen on. It is limited to a few
/// tries, however long somebody waits between them.
async fn login_with_code(
    State(app): State<App>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    With(kind): With,
    Json(body): Json<LoginStart>,
) -> Result<Json<CodeLoginStarted>, ApiError> {
    let no_code = || ApiError::new(ProblemCode::NoCode, "Please sign in with your password");
    let username = normalize_username(&body.username).map_err(|_| no_code())?;
    let device = CheckedDevice::new(body.device, kind)?;
    let key = device.key.thumbprint();
    let code = app.vault.try_code(&username, &key).await?.ok_or_else(no_code)?;
    let (login, response) = app
        .passwords
        .login(&body.request.0, &place_of_code(code.user_id, &key), Some(&code.record), &device.key)
        .map_err(|_| malformed())?;
    let user_id = Some(code.user_id);
    let (place, since) = (from.ip(), Instant::now());
    let waiting = Waiting { login, is_code: true, user_id, device, username, place, since };
    let login = LoginStarted { login_id: app.logins.add(waiting)?, response: response.into() };
    Ok(Json(CodeLoginStarted { login, left: code.left }))
}

/// What the record of a code belongs to. It stays the same when somebody signs in again on this device.
fn place_of_code(user: Uuid, key_thumbprint: &[u8; 32]) -> Vec<u8> {
    [b"code".as_slice(), user.as_bytes(), key_thumbprint].concat()
}

async fn choose_code(
    State(app): State<App>,
    device: SignedIn,
    Json(body): Json<CodeStart>,
) -> Result<Json<CodeStarted>, ApiError> {
    let place = place_of_code(device.user_id, &device.key_thumbprint);
    let response = app.passwords.register(&body.request.0, &place).map_err(|_| malformed())?;
    Ok(Json(CodeStarted { response: response.into() }))
}

async fn code_chosen(
    State(app): State<App>,
    device: SignedIn,
    Json(body): Json<CodeFinish>,
) -> Result<StatusCode, ApiError> {
    let record = app.passwords.record(&body.upload.0).map_err(|_| malformed())?;
    app.vault.choose_code(&device, &record).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn forget_code(State(app): State<App>, device: SignedIn) -> Result<StatusCode, ApiError> {
    app.vault.forget_code(&device).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn choose_password(
    State(app): State<App>,
    device: SignedIn,
    Json(body): Json<NewPasswordStart>,
) -> Result<Json<NewPasswordStarted>, ApiError> {
    let response = app.passwords.register(&body.request.0, device.user_id.as_bytes()).map_err(|_| malformed())?;
    Ok(Json(NewPasswordStarted { response: response.into() }))
}

/// Being signed in is not enough for that, because somebody else may only have found the device open.
async fn password_chosen(
    State(app): State<App>,
    device: SignedIn,
    Json(body): Json<NewPasswordFinish>,
) -> Result<StatusCode, ApiError> {
    if device.is_assistant {
        return Err(ApiError::refused("Only you can change your password"));
    }
    let record = app.passwords.record(&body.upload.0).map_err(|_| malformed())?;
    match body.proof {
        Proof::Password(finish) => {
            let (user_id, _) = prove(&app, finish, |waiting| !waiting.is_code).await?;
            if user_id != device.user_id {
                return Err(wrong_password());
            }
        }
        Proof::Passkey(shown) => passkeys::is_theirs(&app, &device, shown).await?,
    }
    let wrapped_account_key = &body.wrapped_account_key.0;
    let password = NewPassword { record: &record, wrapped_account_key, is_strong: body.is_strong };
    app.vault.change_password(&device, password, body.sign_out_others).await?;
    app.devices_changed(device.user_id).await?;
    let words = "If this wasn't you, sign out the devices you don't recognize under “Settings”, “Sign-in and security”, \
                 and ask an administrator for help.";
    say(&app, device.user_id, device.person_id, "Your password was changed", words).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn login_finish(State(app): State<App>, Json(body): Json<LoginFinish>) -> Result<Json<SignedInReply>, ApiError> {
    let (user_id, device) = prove(&app, body, |_| true).await?;
    let token = app.vault.sign_in(user_id, device.as_new()).await?;
    signed_in(&app, token).await
}

/// Who it is, if they know the password or the code, and where they are.
async fn prove(
    app: &App,
    body: LoginFinish,
    counts: fn(&Waiting) -> bool,
) -> Result<(Uuid, CheckedDevice), ApiError> {
    let waiting = app.logins.take(body.login_id).filter(counts).ok_or_else(wrong_password)?;
    waiting.login.finish(&body.finalization.0).map_err(|_| wrong_password())?;
    let user_id = waiting.user_id.ok_or_else(wrong_password)?;
    app.logins.succeeded(waiting.device.kind, waiting.place, waiting.username);
    if let Some(is_strong) = body.is_strong.filter(|_| waiting.device.kind != DeviceKind::Browser) {
        app.vault.password_is_strong(user_id, is_strong).await?;
    }
    Ok((user_id, waiting.device))
}

async fn password(State(app): State<App>, me: SignedIn) -> Result<Json<PasswordState>, ApiError> {
    Ok(Json(app.vault.password_state(me.user_id).await?))
}

pub(crate) async fn signed_in(app: &App, token: String) -> Result<Json<SignedInReply>, ApiError> {
    let device = app
        .vault
        .device_for_token(&token)
        .await?
        .ok_or_else(|| ApiError::internal("a device that just signed in is missing"))?;
    app.devices_changed(device.user_id).await?;
    Ok(Json(SignedInReply {
        token,
        wrapped_account_key: app.vault.wrapped_account_key(device.user_id).await?.into(),
        has_code: app.vault.has_code(&device).await?,
        me: app.me(&device).await?,
    }))
}

async fn me(State(app): State<App>, device: SignedIn) -> Result<Json<Me>, ApiError> {
    app.me(&device).await.map(Json)
}

/// Somebody else uses this device now, until the code or a passkey comes.
async fn lock(State(app): State<App>, device: SignedIn) -> Result<StatusCode, ApiError> {
    app.vault.lock(&device).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn sign_out(State(app): State<App>, device: SignedIn) -> Result<StatusCode, ApiError> {
    app.vault.sign_out(&device, device.device_id).await?;
    app.devices_changed(device.user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn somebody_who_guesses_from_many_places_is_noticed_and_never_shuts_out_the_app() {
        let logins = Logins::default();
        let place = |number: u8| IpAddr::from([203, 0, 113, number]);
        let tried = (0..15).filter(|_| logins.may_try(DeviceKind::Browser, place(1), "anna")).count();
        assert_eq!((tried, logins.guesses("anna")), (10, None));
        for number in 2..5 {
            assert!((0..10).all(|_| logins.may_try(DeviceKind::Browser, place(number), "anna")));
        }
        assert_eq!((logins.guesses("anna"), logins.guesses("emil")), (Some(40), None));
        assert!(logins.may_try(DeviceKind::App, place(1), "anna"));
        logins.succeeded(DeviceKind::Browser, place(2), "anna".into());
        assert_eq!(logins.guesses("anna"), None);
    }
}
