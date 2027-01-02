use std::{
    collections::HashMap,
    ops::Deref,
    sync::Arc,
    time::{Duration, Instant},
};

use aws_lc_rs::hmac;
use axum::{
    extract::{FromRef, FromRequestParts, OriginalUri, Request, State},
    http::{
        HeaderName, HeaderValue, Method, Uri,
        header::{AUTHORIZATION, HOST},
        request::Parts,
    },
    middleware::Next,
    response::Response,
};
use data_encoding::BASE64URL_NOPAD;
use hub_crypto::{device::Proof, secret::random_bytes};
use hub_home::{Asking, Doer, Reading, Readings};
use hub_protocol::{
    DeviceKind, ProblemCode, Role,
    children::{ChildArea, Lasts},
    emergency::EMERGENCY_HEADER,
};
use hub_vault::{SignedInDevice, Vault, Wish};
use parking_lot::Mutex;
use uuid::Uuid;

use crate::ApiError;

const PROOF: HeaderName = HeaderName::from_static("dpop");
const NONCE: HeaderName = HeaderName::from_static("dpop-nonce");
const EMERGENCY: HeaderName = HeaderName::from_static(EMERGENCY_HEADER);

/// A nonce is accepted for at least this long and at most twice as long.
const NONCE_PERIOD: Duration = Duration::from_secs(5 * 60);

/// Decides who a request comes from.
///
/// A request needs both a session token and a signature by the device the token was given to. The signature covers the
/// method, the address, the token and a nonce from this server, and works only once.
#[derive(Clone)]
pub struct Gate(Arc<Inner>);

struct Inner {
    vault: Vault,
    started: Instant,
    nonce_key: hmac::Key,
    seen: Mutex<HashMap<String, Instant>>,
    readings: Readings,
}

impl Gate {
    pub fn new(vault: Vault) -> Self {
        let nonce_key = hmac::Key::new(hmac::HMAC_SHA256, &random_bytes::<32>());
        let (seen, readings) = Default::default();
        Self(Arc::new(Inner { vault, started: Instant::now(), nonce_key, seen, readings }))
    }

    pub(crate) fn vault(&self) -> &Vault {
        &self.0.vault
    }

    /// Returns once the device behind a request is signed out, for whoever tells it something all the time.
    pub fn signed_out(&self, who: &SignedIn) -> impl Future<Output = ()> + Send + use<> {
        self.0.vault.signed_out(who.user_id, who.device_id)
    }

    /// The people who can sign in to this hub.
    pub async fn household(&self) -> Result<Vec<Uuid>, ApiError> {
        Ok(self.0.vault.owners().await?.into_iter().map(|(_, person)| person).collect())
    }

    fn nonce(&self, periods_ago: u64) -> Option<String> {
        let period = (self.0.started.elapsed().as_secs() / NONCE_PERIOD.as_secs()).checked_sub(periods_ago)?;
        Some(BASE64URL_NOPAD.encode(hmac::sign(&self.0.nonce_key, &period.to_be_bytes()).as_ref()))
    }

    async fn check(&self, parts: &Parts) -> Result<SignedIn, ApiError> {
        // Nothing that comes over the network can carry this.
        if let Some(FromWithin(who)) = parts.extensions.get() {
            Doer::is(Some(who.person_id), true);
            return Ok(SignedIn { device: who.clone(), is_assistant: true });
        }
        let signed_out = || ApiError::new(ProblemCode::SignedOut, "Please sign in");
        let token =
            header(parts, &AUTHORIZATION).and_then(|value| value.strip_prefix("DPoP ")).ok_or_else(signed_out)?;
        let proof = header(parts, &PROOF).ok_or_else(signed_out)?;
        let proof = Proof::verify(proof).map_err(|_| signed_out())?;

        if ![self.nonce(0), self.nonce(1)].contains(&Some(proof.nonce.clone())) {
            return Err(ApiError::new(ProblemCode::NewNonce, "Please sign the request again"));
        }
        if proof.method != parts.method.as_str()
            || Some(&proof.url) != url(parts).as_ref()
            || !proof.is_for_token(token)
        {
            return Err(signed_out());
        }
        let device = self.0.vault.device_for_token(token).await?.ok_or_else(signed_out)?;
        if device.key_thumbprint != proof.key.thumbprint() || !self.first_use(proof.id) {
            return Err(signed_out());
        }
        if device.kind == DeviceKind::Helper && !is_for_helpers(uri(parts).path()) {
            return Err(ApiError::new(ProblemCode::NotAllowed, "This computer can only work for the assistant"));
        }
        if device.kind == DeviceKind::Browser && is_lasting(parts.method.as_str(), uri(parts).path()) {
            return Err(only_on_own_devices());
        }
        let device = match header(parts, &EMERGENCY) {
            Some(person) => self.in_an_emergency(&device, person, parts).await?,
            None => device,
        };
        Doer::is(Some(device.person_id), false);
        Ok(SignedIn { device, is_assistant: false })
    }

    /// A contact who has emergency access reads what is private to somebody else. That is only for a copy of their things,
    /// so nothing else can be asked this way, and nothing changed.
    async fn in_an_emergency(
        &self,
        contact: &SignedInDevice,
        person: &str,
        parts: &Parts,
    ) -> Result<SignedInDevice, ApiError> {
        let not_allowed = || ApiError::new(ProblemCode::NotAllowed, "You don't have emergency access");
        let person = person.parse().map_err(|_| not_allowed())?;
        let is_for_copy = parts.method == Method::GET && is_in_copy(uri(parts).path());
        let who = match is_for_copy {
            true => self.0.vault.in_an_emergency(contact.user_id, person).await?,
            false => None,
        };
        who.ok_or_else(not_allowed)
    }

    /// Children need permission for some of it. See [`wish`].
    async fn is_allowed(&self, who: &SignedIn, parts: &Parts) -> Result<(), ApiError> {
        match wish(parts.method.as_str(), uri(parts).path()).filter(|_| who.role == Role::Child) {
            Some(wish) => Ok(self.0.vault.child_may(who.user_id, wish).await?),
            None => Ok(()),
        }
    }

    /// For what only shows in the request itself, such as which device it is about.
    pub async fn child_may(&self, who: &SignedIn, wish: Wish<'_>) -> Result<(), ApiError> {
        if who.role == Role::Child { Ok(self.0.vault.child_may(who.user_id, wish).await?) } else { Ok(()) }
    }

    /// What somebody was allowed to do once is done.
    pub async fn child_did(&self, who: &SignedIn, wish: Wish<'_>) -> Result<(), ApiError> {
        if who.role == Role::Child {
            self.0.vault.wish_is_over(who.user_id, wish.area, wish.key).await?;
        }
        Ok(())
    }

    /// Only called for valid signatures of signed-in devices, so strangers cannot fill the list.
    fn first_use(&self, proof_id: String) -> bool {
        let now = Instant::now();
        let mut seen = self.0.seen.lock();
        if seen.len() > 10_000 {
            seen.retain(|_, used| now - *used < 2 * NONCE_PERIOD);
        }
        seen.insert(proof_id, now).is_none()
    }
}

fn header<'a>(parts: &'a Parts, name: &HeaderName) -> Option<&'a str> {
    parts.headers.get(name)?.to_str().ok()
}

/// Routers for a part of the site see a shortened address. This is the full one.
fn uri(parts: &Parts) -> &Uri {
    parts.extensions.get::<OriginalUri>().map_or(&parts.uri, |uri| &uri.0)
}

/// The address the app asked for, without the query.
fn url(parts: &Parts) -> Option<String> {
    let uri = uri(parts);
    let host = uri.authority().map(|host| host.as_str()).or_else(|| header(parts, &HOST))?;
    Some(format!("https://{host}{}", uri.path()))
}

/// The helper gets work and says what came of it, finds the hub from elsewhere, and signs itself out. Somebody who gets
/// into the computer it runs on gets no further.
fn is_for_helpers(path: &str) -> bool {
    path.starts_with("/v1/ai/computer/") || matches!(path, "/v1/hub/way" | "/v1/auth/sign-out")
}

/// What would let somebody in for longer than a browser stays signed in, or a program, an AI model or another home. A
/// browser may be on a computer that others use too, so nothing that is done there may outlive it. Nobody could make up
/// for the end of the backups or of an account either. The same goes for what somebody lets the assistant do from there,
/// see [`SignedIn::may_allow`]. A test in `hub-agent` asks about everything new whether it belongs here.
pub fn is_lasting(method: &str, path: &str) -> bool {
    let parts: Vec<_> = path.split('/').skip(2).collect();
    match parts[..] {
        // Whoever has read a link once can always open it, just as with the key of the backups.
        ["backups", "recovery-key"] => true,
        ["shares", _, _, "link"] | ["house", _, "phone-remote"] => method != "DELETE",
        ["apps" | "connectors" | "packages" | "passkeys" | "plugins", ..]
        | ["accounts", "services", _]
        | ["ai", "settings"]
        | ["ai", "own", "settings"]
        | ["ai", "computers", _, "open-to"]
        | ["auth", "browsers" | "code" | "password", ..]
        | ["backups"]
        | ["backups", "home"]
        | ["computers", "arriving", _, "allow"]
        | ["emergency-access", "contacts", _]
        | ["homes", ..]
        | ["house", _, "invite"]
        | ["house", "other-apps"]
        | ["hub", "away" | "relay" | "web-address"]
        | ["notices", "kinds"]
        | ["people", _, "carers" | "invite" | "password-link" | "role"]
        | ["people", _, "permissions" | "requests", _]
        | ["recovery", ..]
        | ["search", "models"] => ["POST", "PUT", "PATCH"].contains(&method),
        ["backups", _] | ["people", _, "account", "permanently"] => method == "DELETE",
        _ => false,
    }
}

/// What a child needs permission for, as far as the request alone says what it is about. It takes several requests to
/// connect something, so a yes is for all of its kind for some hours. The parts of the hub that know more about what
/// somebody wants ask with [`Vault::child_may`] themselves, such as for chats and for what goes to other homes.
pub fn wish(method: &str, path: &str) -> Option<Wish<'static>> {
    use ChildArea::{Connections, Sharing, Websites};
    let parts: Vec<_> = path.split('/').skip(2).collect();
    let (area, key, what, details) = match parts[..] {
        ["accounts"] | ["accounts", "begin" | "find" | "finish"] | ["accounts", _, "parts", _] => {
            let details = "With a mailbox, they can exchange emails with anyone";
            (Connections, "accounts", "connect a mailbox or another account", details)
        }
        ["connectors"] | ["connectors", "look" | "finish"] | ["connectors", _, "begin"] => {
            (Connections, "connectors", "add a connector", "Their assistant can then use another service")
        }
        ["apps"] | ["apps", "request", "answer"] => {
            (Connections, "apps", "connect another app to your hub", "The app can then see what they allow it to")
        }
        ["packages", "look" | "open"] | ["packages", _, "add"] => {
            let details = "A skill tells the assistant how to do something";
            (Connections, "skills", "add a skill from the internet", details)
        }
        ["sources"] => (Connections, "sources", "connect a photo library", ""),
        ["ai", "own", "models"] => {
            (Connections, "models", "add an AI model", "Not every model is suitable for children")
        }
        ["ai", "websites"] | ["ai", "websites", _] => (
            Websites,
            "websites",
            "sign in to a website for the assistant",
            "The assistant can then use their account there",
        ),
        ["features", _, "issue"] => {
            (Sharing, "github", "publish a feature request on GitHub", "Anyone on the internet can read it")
        }
        _ => return None,
    };
    let is_change = ["POST", "PUT", "PATCH"].contains(&method);
    is_change.then_some(Wish { area, key, what, details, lasts: Lasts::Hours })
}

fn only_on_own_devices() -> ApiError {
    ApiError::new(ProblemCode::NotAllowed, "Use the app on one of your own devices for this")
}

/// What `hub-export` asks for in an emergency: files, calendars, contacts and the wiki. Emails, messages and chats with
/// the assistant stay private.
fn is_in_copy(path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    matches!(
        parts[..],
        ["", "v1", "files", "tree"]
            | ["", "v1", "files", _, "content"]
            | ["", "v1", "calendars"]
            | ["", "v1", "calendars", _, "export"]
            | ["", "v1", "contacts", "export", _]
            | ["", "v1", "wiki"]
            | ["", "v1", "wiki", _, "pages", _]
            | ["", "v1", "wiki", _, "pages", _, "skill"]
    )
}

/// Goes along with a request that the assistant makes for somebody who has an account. There is no device behind it, so
/// only for what does not depend on one.
#[derive(Clone)]
pub struct FromWithin(pub SignedInDevice);

/// The signed-in user and device behind a request.
#[derive(Clone)]
pub struct SignedIn {
    pub device: SignedInDevice,
    /// The assistant asks for them. It may do what they can, except where they have allowed it less.
    pub is_assistant: bool,
}

impl SignedIn {
    /// Whether it is somebody on a device of their own: not in a browser, which may be anybody's, and not the assistant,
    /// which does what somebody in a browser says too.
    pub fn is_on_own_device(&self) -> bool {
        self.device.kind != DeviceKind::Browser && !self.device.device_id.is_nil()
    }

    /// Refuses a yes to something that they couldn't do themselves with this device.
    pub fn may_allow(&self, is_lasting: bool) -> Result<(), ApiError> {
        if is_lasting && self.device.kind == DeviceKind::Browser { Err(only_on_own_devices()) } else { Ok(()) }
    }
}

impl Deref for SignedIn {
    type Target = SignedInDevice;

    fn deref(&self) -> &SignedInDevice {
        &self.device
    }
}

impl From<&SignedIn> for Asking {
    fn from(who: &SignedIn) -> Self {
        Self { user: who.user_id, person: who.person_id }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for SignedIn
where
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        // A handler may ask for this more than once, such as for an administrator and for what is theirs, but the proof
        // that comes with a request counts only once.
        if let Some(who) = parts.extensions.get::<Self>() {
            return Ok(who.clone());
        }
        let gate = Gate::from_ref(state);
        let who = gate.check(parts).await?;
        gate.is_allowed(&who, parts).await?;
        gate.0.readings.join(gate.0.vault.live(), who.user_id, who.person_id);
        parts.extensions.insert(who.clone());
        Ok(who)
    }
}

/// Like [`SignedIn`], but only lets through who has shown a moment ago that it is still them. It is for whatever lets
/// somebody sign in as this person later, because anybody can find a computer open. The assistant never gets through.
pub struct Confirmed(pub SignedInDevice);

impl Deref for Confirmed {
    type Target = SignedInDevice;

    fn deref(&self) -> &SignedInDevice {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Confirmed
where
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let SignedIn { device, is_assistant } = SignedIn::from_request_parts(parts, state).await?;
        if is_assistant {
            return Err(ApiError::new(ProblemCode::NotAllowed, "This can only be changed in the app"));
        }
        if !device.is_confirmed {
            return Err(ApiError::new(ProblemCode::ConfirmFirst, "Confirm that it's you first"));
        }
        Ok(Self(device))
    }
}

/// Like [`SignedIn`], but only lets through who takes care of the hub.
pub struct Administrator(pub SignedInDevice);

impl Deref for Administrator {
    type Target = SignedInDevice;

    fn deref(&self) -> &SignedInDevice {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Administrator
where
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let SignedIn { device, .. } = SignedIn::from_request_parts(parts, state).await?;
        if device.role.is_in_charge() {
            Ok(Self(device))
        } else {
            Err(ApiError::new(ProblemCode::NotAllowed, "Only administrators can do this"))
        }
    }
}

/// Only lets the owner of the hub through, for the few things that not even administrators should do.
pub struct Owner(pub SignedInDevice);

impl Deref for Owner {
    type Target = SignedInDevice;

    fn deref(&self) -> &SignedInDevice {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Owner
where
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let SignedIn { device, .. } = SignedIn::from_request_parts(parts, state).await?;
        if device.role == Role::Owner {
            Ok(Self(device))
        } else {
            Err(ApiError::new(ProblemCode::NotAllowed, "Only the hub's owner can do this"))
        }
    }
}

/// Middleware that lets the databases write down who changes something, as soon as the request says who it is from. A
/// request that only looks reads everything once, see [`Reading`]. Until there is an answer, the work that nobody waits for
/// rests.
pub async fn remember_who(State(gate): State<Gate>, request: Request, next: Next) -> Response {
    let _waits = gate.0.vault.live().somebody_waits();
    if request.method().is_safe() {
        return only_looks(request, next).await;
    }
    let response = Doer::turns_out(next.run(request)).await;
    if response.extensions().get::<OnlyLooked>().is_none() {
        gate.0.readings.end();
    }
    response
}

/// On the answer to a request that has changed nothing.
#[derive(Clone)]
struct OnlyLooked;

/// Middleware for a route that only looks, although its method doesn't say so, because what it is asked is too long for an
/// address.
pub async fn only_looks(request: Request, next: Next) -> Response {
    let mut response = Reading::once(next.run(request)).await;
    response.extensions_mut().insert(OnlyLooked);
    response
}

/// Middleware that puts the current nonce on every reply, so apps rarely have to sign twice.
pub async fn add_nonce(State(gate): State<Gate>, request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if let Some(nonce) = gate.nonce(0).and_then(|nonce| HeaderValue::from_str(&nonce).ok()) {
        response.headers_mut().insert(NONCE, nonce);
    }
    response
}
