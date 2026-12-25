//! Signing in on a page of the service itself (OAuth 2.0 with PKCE, RFC 7636 and RFC 8252).
//!
//! Some services let nobody else ask for the password. The app of the person opens the page in a browser and waits on
//! their device for the answer. The hub swaps that answer for a key of its own, so neither the app nor anybody who
//! reads along on the way ever has one.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use aws_lc_rs::{digest, rand};
use data_encoding::BASE64URL_NOPAD;
use hub_internet::{
    Method, Request,
    reqwest::{
        StatusCode,
        header::{CONTENT_TYPE, HeaderMap, HeaderValue},
    },
};
use hub_protocol::accounts::{BeginSignIn, FinishSignIn, Part, Registration, SignInPage};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Url, form_urlencoded};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{Account, Accounts, Error, Login, Result, services};

/// How a service lets people sign in on a page of its own.
pub struct Web {
    pub authorize: &'static str,
    pub token: &'static str,
    pub revoke: Option<&'static str>,
    /// What the service wants the device of the person to be called when it sends them back there.
    pub this_device: &'static str,
    /// Lets the hub know who signed in.
    pub who: &'static str,
    /// Lets the hub see and change calendars, if there is a way.
    pub calendars: Option<Scopes>,
    /// Lets the hub read and send mail.
    pub mail: Scopes,
    /// Where the calendars of `{email}` are.
    pub place: &'static str,
    /// What to expect on the page.
    pub notice: &'static str,
    /// How the owner of the hub makes it known there, and where.
    pub about: &'static str,
    pub steps: &'static [&'static str],
    pub link: &'static str,
}

#[derive(Clone, Copy)]
pub struct Scopes {
    pub wanted: &'static str,
    /// The one without which the rest is of no use.
    pub needed: &'static str,
}

impl Web {
    pub fn scopes(&self, part: Part) -> Option<Scopes> {
        match part {
            Part::Calendars => self.calendars,
            Part::Mail => Some(self.mail),
            Part::Unknown => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Tokens {
    /// Lets the hub in for a while.
    access: String,
    until: Timestamp,
    /// Gets the next one.
    refresh: String,
    /// What the hub may do, in the words of the service. Empty if somebody signed in before the hub remembered that.
    #[serde(default)]
    scopes: Vec<String>,
}

impl Tokens {
    pub fn allow(&self, service: &str, part: Part) -> bool {
        let scopes = services::web(service).and_then(|web| web.scopes(part));
        scopes.is_some_and(|scopes| self.scopes.iter().any(|scope| scope.eq_ignore_ascii_case(scopes.needed)))
    }
}

/// Somebody who is on the page right now.
pub(crate) struct Visit {
    user: Uuid,
    service: String,
    parts: Vec<Part>,
    /// The name of the account that they want to sign in to again.
    again: Option<String>,
    state: String,
    verifier: Zeroizing<String>,
    redirect: String,
    since: Instant,
}

pub(crate) type Waiting = Arc<Mutex<HashMap<Uuid, Visit>>>;

/// Somebody signed in on a page. The account is not kept yet, because nobody knows whether it is of any use.
pub(crate) struct SignedInTo {
    pub account: Account,
    /// What they wanted it for.
    pub parts: Vec<Part>,
}

/// Nobody needs longer to sign in.
const PATIENCE: Duration = Duration::from_secs(20 * 60);

/// How long before its end a key is not used any more.
const MARGIN: i64 = 90;

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
}

fn random() -> String {
    let mut bytes = [0; 32];
    rand::fill(&mut bytes).expect("the system has random numbers");
    BASE64URL_NOPAD.encode(&bytes)
}

fn again() -> Error {
    Error::SignIn("The hub needs to sign in to this account again".into())
}

/// Who signed in. The answer came from the service itself over an encrypted connection, so its signature says nothing
/// new (OpenID Connect Core, 3.1.3.7).
fn email_in(id_token: &str) -> Option<String> {
    let claims = BASE64URL_NOPAD.decode(id_token.split('.').nth(1)?.as_bytes()).ok()?;
    let claims: Value = serde_json::from_slice(&claims).ok()?;
    let name = claims.get("email").or_else(|| claims.get("preferred_username"))?.as_str()?;
    name.contains('@').then(|| name.to_owned())
}

impl Accounts {
    /// Which services know this hub.
    pub(crate) fn registered(&self) -> Vec<String> {
        self.safe.names("service/").iter().filter_map(|name| Some(name.strip_prefix("service/")?.to_owned())).collect()
    }

    fn registration(&self, service: &str) -> Result<Registration> {
        let text = self.safe.get(&format!("service/{service}"))?.ok_or(Error::NotFound)?;
        serde_json::from_str(&text).map_err(|_| Error::NotFound)
    }

    /// Lets everybody sign in on the page of a service, or nobody any more.
    pub fn register(&self, service: &str, registration: Option<&Registration>) -> Result<()> {
        services::web(service).ok_or(Error::NotFound)?;
        let name = format!("service/{service}");
        let Some(registration) = registration else { return Ok(self.safe.remove(&name)?) };
        let text = serde_json::to_string(registration).expect("a registration can always be written");
        Ok(self.safe.put(&name, &Zeroizing::new(text))?)
    }

    /// The address of a service, or the same place at the one that stands in for it.
    fn really(&self, address: &str) -> String {
        match (&self.pretend, Url::parse(address)) {
            (Some(pretend), Ok(url)) => format!("{pretend}{}", url.path()),
            _ => address.to_owned(),
        }
    }

    /// Where to find the calendars of an account, the most likely place first. `typed` is what its person said.
    pub fn places_for_calendars(&self, account: &Account, typed: Option<&str>) -> Vec<String> {
        if account.has_password() {
            return services::places_for_calendars(&account.service, typed, &account.username);
        }
        let web = services::web(&account.service).filter(|web| web.calendars.is_some());
        web.map(|web| self.really(&services::with_email(web.place, &account.username))).into_iter().collect()
    }

    /// Prepares the page on which somebody signs in. `parts` is all they want the account for, and `again` the name of the
    /// account that it has to be, if there is one.
    pub(crate) fn begin(
        &self,
        user: Uuid,
        wanted: &BeginSignIn,
        parts: Vec<Part>,
        again: Option<String>,
    ) -> Result<SignInPage> {
        let web = services::web(&wanted.service).ok_or(Error::NotFound)?;
        let scopes: Vec<_> = parts.iter().filter_map(|part| web.scopes(*part)).map(|scopes| scopes.wanted).collect();
        if scopes.is_empty() {
            return Err(Error::NotFound);
        }
        let registration = self.registration(&wanted.service)?;
        let username = again.as_ref().or(wanted.username.as_ref());
        let (state, verifier) = (random(), Zeroizing::new(random()));
        let redirect = format!("http://{}:{}", web.this_device, wanted.port);
        let challenge = BASE64URL_NOPAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()).as_ref());
        let mut address = Url::parse(&self.really(web.authorize)).expect("addresses of services are right");
        address
            .query_pairs_mut()
            .append_pair("client_id", &registration.id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("response_type", "code")
            .append_pair("scope", &format!("{} {}", web.who, scopes.join(" ")))
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            // Many people have more than one, and the browser would pick for them.
            .append_pair("prompt", "select_account")
            .extend_pairs(username.map(|name| ("login_hint", name)));
        let (id, service) = (Uuid::now_v7(), wanted.service.clone());
        let since = Instant::now();
        let visit = Visit { user, service, parts, again, state: state.clone(), verifier, redirect, since };
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.retain(|_, visit| visit.since.elapsed() < PATIENCE);
        waiting.insert(id, visit);
        Ok(SignInPage { id, address: address.into(), state })
    }

    /// Takes what the page answered.
    pub(crate) async fn finish(&self, user: Uuid, finish: &FinishSignIn) -> Result<SignedInTo> {
        let visit = {
            let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            let is_theirs = waiting.get(&finish.id).is_some_and(|visit| visit.user == user);
            waiting.remove(&finish.id).filter(|visit| is_theirs && visit.since.elapsed() < PATIENCE)
        };
        let visit = visit.ok_or_else(|| Error::SignIn("The sign-in timed out. Please try again".into()))?;
        let said: HashMap<String, String> = form_urlencoded::parse(finish.answer.as_bytes()).into_owned().collect();
        if said.get("state") != Some(&visit.state) {
            return Err(Error::SignIn("This response belongs to another sign-in. Please try again".into()));
        }
        let Some(code) = said.get("code") else {
            tracing::info!("Nobody was let in: {:?}", said.get("error"));
            return Err(Error::SignIn("Access was denied".into()));
        };
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", &visit.verifier),
            ("redirect_uri", &visit.redirect),
        ];
        let granted = self.ask(&visit.service, &form).await?;
        let web = services::web(&visit.service).ok_or(Error::NotFound)?;
        // People can untick what a program wants. A service that says nothing gave all of it.
        let scopes: Vec<String> = match &granted.scope {
            Some(scopes) => scopes.split(' ').map(str::to_owned).collect(),
            None => visit.parts.iter().filter_map(|part| Some(web.scopes(*part)?.needed.to_owned())).collect(),
        };
        let (Some(refresh), Some(username)) = (granted.refresh_token, granted.id_token.as_deref().and_then(email_in))
        else {
            return Err(Error::SignIn("The provider didn't say who signed in. Please try again".into()));
        };
        if let Some(again) = visit.again.filter(|again| again.to_lowercase() != username.to_lowercase()) {
            return Err(Error::SignIn(format!(
                "You signed in as {username}, but this is the account {again}. Please try again, or add {username} as an \
                 account of its own"
            )));
        }
        let until = until(granted.expires_in);
        let mut account = Account::new(user, &visit.service, &username, "");
        account.login = Login::Tokens(Tokens { access: granted.access_token, until, refresh, scopes });
        Ok(SignedInTo { account, parts: visit.parts })
    }

    /// The key for right now.
    pub(crate) async fn access(&self, account: &Account, tokens: &Tokens) -> Result<Zeroizing<String>> {
        let usable = |tokens: &Tokens| {
            let left = tokens.until.as_second() - Timestamp::now().as_second();
            (left > MARGIN).then(|| Zeroizing::new(tokens.access.clone()))
        };
        if let Some(access) = usable(tokens) {
            return Ok(access);
        }
        let _one = self.renewing.lock().await;
        // Whoever was here before can have done it.
        let now = self.get(account.user, account.id)?;
        let Login::Tokens(tokens) = &now.login else { return Err(again()) };
        if let Some(access) = usable(tokens) {
            return Ok(access);
        }
        let form = [("grant_type", "refresh_token"), ("refresh_token", tokens.refresh.as_str())];
        let granted = self.ask(&account.service, &form).await?;
        let access = Zeroizing::new(granted.access_token.clone());
        let new = Tokens {
            access: granted.access_token,
            until: until(granted.expires_in),
            // Some give out a new one every time.
            refresh: granted.refresh_token.unwrap_or_else(|| tokens.refresh.clone()),
            scopes: tokens.scopes.clone(),
        };
        self.change(account.user, account.id, |account| account.login = Login::Tokens(new))?;
        Ok(access)
    }

    /// The service did not take the key of an account. Returns whether another one may help.
    pub fn was_refused(&self, account: &Account) -> Result<bool> {
        let Login::Tokens(used) = &account.login else { return Ok(false) };
        self.change(account.user, account.id, |now| {
            if let Login::Tokens(tokens) = &mut now.login
                && tokens.access == used.access
            {
                tokens.until = Timestamp::UNIX_EPOCH;
            }
        })?;
        Ok(true)
    }

    /// Tells the service that the hub does not need its key any more. It does not matter much if that fails.
    pub async fn give_back(&self, account: &Account) {
        let Some(revoke) = services::web(&account.service).and_then(|web| web.revoke) else { return };
        let Login::Tokens(tokens) = &account.login else { return };
        if let Err(error) = self.post(&self.really(revoke), &[("token", &tokens.refresh)]).await {
            tracing::info!("A service was not told that an account is not used any more: {error}");
        }
    }

    async fn post(&self, address: &str, form: &[(&str, &str)]) -> Result<(StatusCode, Vec<u8>)> {
        let later = |problem: hub_internet::Problem| {
            tracing::debug!("A service does not answer: {problem}");
            Error::Later("It can't be reached right now".into())
        };
        let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/x-www-form-urlencoded"));
        let request = Request { method: Method::POST, address, headers, body: body.into(), key: None };
        let response = self.internet.send(request).await.map_err(later)?;
        let status = response.status();
        Ok((status, hub_internet::read(response, 1024 * 1024).await.map_err(later)?))
    }

    async fn ask(&self, service: &str, form: &[(&str, &str)]) -> Result<Granted> {
        let web = services::web(service).ok_or(Error::NotFound)?;
        let registration = self.registration(service).map_err(|_| again())?;
        let mut form = form.to_vec();
        form.push(("client_id", &registration.id));
        form.extend(registration.secret.as_deref().map(|secret| ("client_secret", secret)));
        let (status, body) = self.post(&self.really(web.token), &form).await?;
        if status.is_success() {
            return serde_json::from_slice(&body).map_err(|_| Error::Later("It sent an invalid response".into()));
        }
        let error: Value = serde_json::from_slice(&body).unwrap_or_default();
        let error = error.get("error").and_then(Value::as_str).unwrap_or_default();
        tracing::info!("A service gave no key ({status}): {error}");
        Err(match error {
            "invalid_client" | "unauthorized_client" => Error::SignIn(
                "The provider doesn't recognize this hub. An administrator needs to register it again".into(),
            ),
            "invalid_grant" | "interaction_required" | "consent_required" | "login_required" => again(),
            _ => Error::Later(format!("The provider has a problem right now ({status})")),
        })
    }
}

fn until(seconds: Option<i64>) -> Timestamp {
    Timestamp::from_second(Timestamp::now().as_second() + seconds.unwrap_or(3600).clamp(0, 86400)).unwrap_or_default()
}
