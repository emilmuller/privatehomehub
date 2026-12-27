//! Signing in with a passkey. See [`hub_protocol::passkeys`] for how a hub without a name on the internet does that, and
//! how somebody gets in with a browser that nobody here knows.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::Context;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{get, patch, post},
};
use hub_crypto::{device::DevicePublicKey, passkey::challenge};
use hub_live::To;
use hub_protocol::{
    Bytes, HubKey, ProblemCode, SignedIn as SignedInReply, clean_name,
    passkeys::{
        BrowserLogin, CLOCKS_AGREE_WITHIN, NewPasskeyFinish, NewPasskeyStarted, PAGE_ORIGIN, Passkey, PasskeyAnswer,
        PasskeyLoginFinish, PasskeyLoginStarted, RP_ID, RP_NAME, RenamePasskey, Whose, origin,
    },
};
use hub_vault::{FoundPasskey, NewPasskey};
use hub_web::{ApiError, SignedIn};
use jiff::Timestamp;
use parking_lot::Mutex;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use uuid::Uuid;
use webauthn_rs::{
    Webauthn, WebauthnBuilder,
    prelude::{DiscoverableAuthentication, PasskeyRegistration, Url},
};

use crate::{
    app::App,
    auth::{CheckedDevice, signed_in, slow_down},
    live::PASSKEYS,
};

/// How long somebody may look for their phone.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// More than anybody needs, but not so many that they fill the disk.
const MOST: usize = 30;

pub fn router() -> Router<App> {
    Router::new()
        .route("/passkeys", get(list).post(start_new))
        .route("/passkeys/finish", post(finish_new))
        .route("/passkeys/{id}", patch(rename).delete(remove))
        .route("/auth/passkey/start", post(login_start))
        .route("/auth/passkey/finish", post(login_finish))
}

/// All that a browser can ask for that nobody knows.
pub fn for_browsers(app: &App) -> Router {
    Router::new()
        .nest("/v1", Router::new().route("/browser/passkey", post(browser_login)))
        .fallback(async || ApiError::not_found())
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(app.clone())
}

/// Checks passkeys, and remembers what they were asked until they answer.
pub struct Passkeys {
    checks: Webauthn,
    /// Browsers sign for the page that they got, and not for this hub.
    in_browsers: Webauthn,
    browsers: Browsers,
    new: Waiting<(Uuid, PasskeyRegistration)>,
    logins: Waiting<DiscoverableAuthentication>,
}

impl Passkeys {
    pub fn new(hub: &HubKey) -> anyhow::Result<Self> {
        let checks = |origin: &str| -> anyhow::Result<_> {
            Ok(WebauthnBuilder::new(RP_ID, &Url::parse(origin)?)?.rp_name(RP_NAME).timeout(PATIENCE).build()?)
        };
        Ok(Self {
            checks: checks(&origin(hub))?,
            in_browsers: checks(PAGE_ORIGIN)?,
            browsers: Browsers::default(),
            new: Waiting::default(),
            logins: Waiting::default(),
        })
    }
}

/// What waits for its second half, for a while.
struct Waiting<T>(Mutex<HashMap<Uuid, (Instant, T)>>);

impl<T> Default for Waiting<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Waiting<T> {
    fn add(&self, one: T) -> Result<Uuid, ApiError> {
        let mut all = self.0.lock();
        all.retain(|_, (since, _)| since.elapsed() < PATIENCE);
        if all.len() >= 1_000 {
            return Err(slow_down());
        }
        let id = Uuid::new_v4();
        all.insert(id, (Instant::now(), one));
        Ok(id)
    }

    fn take(&self, id: Uuid) -> Option<T> {
        let one = self.0.lock().remove(&id);
        one.filter(|(since, _)| since.elapsed() < PATIENCE).map(|(_, one)| one)
    }
}

/// Those that signed in with a [`BrowserLogin`], for as long as it could be used again.
#[derive(Default)]
struct Browsers(Mutex<HashMap<[u8; 32], Timestamp>>);

impl Browsers {
    fn is_new(&self, device: &DevicePublicKey, at: Timestamp) -> bool {
        let mut all = self.0.lock();
        all.retain(|_, at| fits(*at));
        all.insert(device.thumbprint(), at).is_none()
    }
}

/// Whether the clock of a browser may be right.
fn fits(at: Timestamp) -> bool {
    Timestamp::now().duration_since(at).abs() < CLOCKS_AGREE_WITHIN
}

fn no_passkey() -> ApiError {
    ApiError::new(ProblemCode::NoPasskey, "Your hub doesn't recognize this passkey. Sign in with your password")
}

fn too_late() -> ApiError {
    ApiError::refused("That took too long. Try again")
}

/// What the library reads is in the words of browsers.
fn in_its_words<T: DeserializeOwned>(answer: impl Serialize) -> Result<T, ApiError> {
    let read = serde_json::to_value(answer).and_then(serde_json::from_value);
    read.map_err(|_| ApiError::bad_request("The passkey is not valid"))
}

async fn list(State(app): State<App>, me: SignedIn) -> Result<Json<Vec<Passkey>>, ApiError> {
    Ok(Json(app.vault.passkeys(me.user_id).await?))
}

async fn start_new(State(app): State<App>, me: SignedIn) -> Result<Json<NewPasskeyStarted>, ApiError> {
    let known = app.vault.passkeys(me.user_id).await?;
    if known.len() >= MOST {
        return Err(ApiError::refused("You have too many passkeys. Remove one that you don't use any more"));
    }
    let name = app.home.person(me.person_id).await?.map_or_else(|| me.username.clone(), |person| person.name);
    let username = format!("{} ({})", me.username, app.vault.hub().await?.name);
    let (asked, state) = app
        .passkeys
        .checks
        .start_passkey_registration(me.person_id, &username, &name, None)
        .map_err(ApiError::internal)?;
    Ok(Json(NewPasskeyStarted {
        id: app.passkeys.new.add((me.user_id, state))?,
        challenge: asked.public_key.challenge.into(),
        user: Whose { person: me.person_id, hub: Some(app.away.name()) }.to_bytes(),
        username,
        name,
        known: known.into_iter().map(|known| known.credential_id).collect(),
    }))
}

async fn finish_new(
    State(app): State<App>,
    me: SignedIn,
    Json(body): Json<NewPasskeyFinish>,
) -> Result<Json<Passkey>, ApiError> {
    let (_, state) = app.passkeys.new.take(body.id).filter(|(user, _)| *user == me.user_id).ok_or_else(too_late)?;
    let answer = in_its_words(json!({
        "id": body.credential_id,
        "rawId": body.credential_id,
        "type": "public-key",
        "response": { "attestationObject": body.attestation, "clientDataJSON": body.client_data },
    }))?;
    let checked = app.passkeys.checks.finish_passkey_registration(&answer, &state).map_err(|error| {
        tracing::warn!("A new passkey is not valid: {error}");
        ApiError::bad_request("The passkey is not valid")
    })?;
    let new = NewPasskey {
        credential_id: checked.cred_id(),
        credential: &serde_json::to_value(&checked).map_err(ApiError::internal)?,
        name: &clean_name(&body.name)?,
        wrapped_account_key: &body.wrapped_account_key.0,
    };
    let passkey = app.vault.add_passkey(&me, new).await?;
    app.live.tell(To::User(me.user_id), PASSKEYS);
    Ok(Json(passkey))
}

async fn rename(
    State(app): State<App>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Json(body): Json<RenamePasskey>,
) -> Result<StatusCode, ApiError> {
    app.vault.rename_passkey(me.user_id, id, &clean_name(&body.name)?).await?;
    app.live.tell(To::User(me.user_id), PASSKEYS);
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(State(app): State<App>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    app.vault.remove_passkey(me.user_id, id).await?;
    app.live.tell(To::User(me.user_id), PASSKEYS);
    Ok(StatusCode::NO_CONTENT)
}

async fn login_start(State(app): State<App>) -> Result<Json<PasskeyLoginStarted>, ApiError> {
    let (asked, state) = app.passkeys.checks.start_discoverable_authentication().map_err(ApiError::internal)?;
    Ok(Json(PasskeyLoginStarted {
        login_id: app.passkeys.logins.add(state)?,
        challenge: asked.public_key.challenge.into(),
    }))
}

async fn login_finish(
    State(app): State<App>,
    Json(body): Json<PasskeyLoginFinish>,
) -> Result<Json<SignedInReply>, ApiError> {
    let state = app.passkeys.logins.take(body.login_id).ok_or_else(too_late)?;
    let device = CheckedDevice::new(body.answer.device.clone())?;
    let owner = check(&app, &app.passkeys.checks, state, body.answer).await?;
    come_in(&app, owner, device.as_new()).await
}

/// Whether somebody who is signed in has a passkey of theirs at hand.
pub(crate) async fn is_theirs(app: &App, me: &SignedIn, shown: PasskeyLoginFinish) -> Result<(), ApiError> {
    let state = app.passkeys.logins.take(shown.login_id).ok_or_else(too_late)?;
    let owner = check(app, &app.passkeys.checks, state, shown.answer).await?;
    app.live.tell(To::User(owner.user_id), PASSKEYS);
    if owner.user_id == me.user_id { Ok(()) } else { Err(no_passkey()) }
}

/// The browser has made up the challenge itself, because it did not know yet which hub to ask for one.
async fn browser_login(
    State(app): State<App>,
    Json(BrowserLogin { at, answer }): Json<BrowserLogin>,
) -> Result<Json<SignedInReply>, ApiError> {
    if !fits(at) {
        return Err(ApiError::refused("The clock on this computer is wrong. Set the right time and try again"));
    }
    let device = CheckedDevice::new(answer.device.clone())?;
    let checks = &app.passkeys.in_browsers;
    let state = asked_itself(checks, challenge(device.key(), at)).map_err(ApiError::internal)?;
    let owner = check(&app, checks, state, answer).await?;
    if !app.passkeys.browsers.is_new(device.key(), at) {
        return Err(no_passkey());
    }
    come_in(&app, owner, device.as_browser()).await
}

/// What the library would remember if it had asked for this challenge. It always makes up its own.
fn asked_itself(checks: &Webauthn, challenge: [u8; 32]) -> anyhow::Result<DiscoverableAuthentication> {
    let (_, state) = checks.start_discoverable_authentication()?;
    let mut state = serde_json::to_value(state)?;
    let asked = state.pointer_mut("/ast/challenge").context("the library remembers the challenge somewhere else")?;
    *asked = serde_json::to_value(Bytes(challenge.to_vec()))?;
    Ok(serde_json::from_value(state)?)
}

/// Who has proven to have one of their passkeys here.
struct Owner {
    user_id: Uuid,
    /// Locked with the secret of this passkey, and not with the password.
    wrapped_account_key: Vec<u8>,
}

async fn check(
    app: &App,
    checks: &Webauthn,
    state: DiscoverableAuthentication,
    body: PasskeyAnswer,
) -> Result<Owner, ApiError> {
    let FoundPasskey { id, user_id, credential, wrapped_account_key } =
        app.vault.passkey(body.person, &body.credential_id.0).await?.ok_or_else(|| {
            tracing::info!("Somebody holds up a passkey that was removed or is for another home");
            no_passkey()
        })?;
    let mut credential: webauthn_rs::prelude::Passkey =
        serde_json::from_value(credential).map_err(ApiError::internal)?;
    let answer = in_its_words(json!({
        "id": body.credential_id,
        "rawId": body.credential_id,
        "type": "public-key",
        "response": {
            "authenticatorData": body.authenticator_data,
            "clientDataJSON": body.client_data,
            "signature": body.signature,
        },
    }))?;
    let result = checks.finish_discoverable_authentication_v2(&answer, state, &credential).map_err(|error| {
        tracing::warn!("Somebody holds up a passkey that is not right: {error}");
        no_passkey()
    })?;
    credential.update_credential(&result);
    app.vault.passkey_used(id, &serde_json::to_value(&credential).map_err(ApiError::internal)?).await?;
    Ok(Owner { user_id, wrapped_account_key })
}

async fn come_in(
    app: &App,
    Owner { user_id, wrapped_account_key }: Owner,
    device: hub_vault::NewDevice<'_>,
) -> Result<Json<SignedInReply>, ApiError> {
    let token = app.vault.sign_in(user_id, device).await?;
    app.live.tell(To::User(user_id), PASSKEYS);
    let Json(reply) = signed_in(app, token).await?;
    Ok(Json(SignedInReply { wrapped_account_key: wrapped_account_key.into(), ..reply }))
}
