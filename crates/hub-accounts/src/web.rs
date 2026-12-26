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
    /// The address of the device of the person, as the service wants it, for when it sends them back there.
    pub this_device: &'static str,
    /// Lets the hub know who signed in.
    pub who: &'static str,
    /// Lets the hub see and change calendars, if there is a way.
    pub calendars: Option<Scopes>,
    /// Lets the hub read and send mail.
    pub mail: Option<Scopes>,
    /// Lets the hub ask the models that belong to a subscription.
    pub models: Option<Scopes>,
    /// What else the page wants to know.
    pub also: &'static [(&'static str, &'static str)],
    /// What the service wants to know with everything it is asked.
    pub everywhere: &'static [(&'static str, &'static str)],
    /// Where the calendars of `{email}` are, or the models.
    pub place: &'static str,
    /// What to expect on the page.
    pub notice: &'static str,
    /// How the owner of the hub makes it known there. Without it the hub introduces itself when somebody signs in, and
    /// gets a name for each account.
    pub registration: Option<ByHand>,
}

pub struct ByHand {
    pub about: &'static str,
    pub steps: &'static [&'static str],
    /// Where to do that.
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
            Part::Mail => self.mail,
            Part::Models => self.models,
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
    /// What the hub is called there for this account, if it introduced itself.
    #[serde(default)]
    client: Option<String>,
    /// What the service said about the person, which it wants to see when they sign in again.
    #[serde(default)]
    id_token: Option<String>,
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
    nonce: String,
    /// What the hub is called there, unless the answer says so.
    client: Option<String>,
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

/// What a hub calls itself where nobody knows it yet.
/// https://developers.openai.com/siwc/token-sharing-open-source/sign-in
const NEWCOMER: &str = "dynamic_agent_client";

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

pub fn again() -> Error {
    Error::SignIn("The hub needs to sign in to this account again".into())
}

/// What the service says about who signed in. The answer came from the service itself over an encrypted connection, so
/// its signature says nothing new (OpenID Connect Core, 3.1.3.7).
fn claims_in(id_token: &str) -> Option<Value> {
    let claims = BASE64URL_NOPAD.decode(id_token.split('.').nth(1)?.as_bytes()).ok()?;
    serde_json::from_slice(&claims).ok()
}

/// Who that is, if the answer is for this hub and for this visit.
fn email_in(id_token: &str, client: &str, nonce: &str) -> Option<String> {
    let claims = claims_in(id_token)?;
    let is_for_us = match &claims["aud"] {
        Value::Array(all) => all.iter().any(|one| one == client),
        one => one == client,
    };
    // Not every service repeats it, but none may say something else.
    let is_from_now = claims.get("nonce").is_none_or(|said| said == nonce);
    let name = claims.get("email").or_else(|| claims.get("preferred_username"))?.as_str()?;
    (is_for_us && is_from_now && name.contains('@')).then(|| name.to_owned())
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

    /// Where the models are that somebody gets into with this account.
    pub fn place_for_models(&self, account: &Account) -> Option<String> {
        let web = services::web(&account.service)?;
        web.models?;
        Some(self.really(web.place))
    }

    /// What this hub is called where services want to tell apart the computers that use an account. It says nothing about
    /// the family.
    fn host(&self) -> Result<String> {
        const NAME: &str = "host";
        let _one = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = self.safe.get(NAME)? {
            return Ok(known.to_string());
        }
        let new = format!("urn:uuid:{}", Uuid::new_v4());
        self.safe.put(NAME, &new)?;
        Ok(new)
    }

    /// The keys of an account in which somebody has signed in before.
    fn signed_in(&self, user: Uuid, service: &str, name: &str) -> Option<Tokens> {
        let known = self.of(user).ok()?.into_iter().find(|one| one.service == service && one.username == name)?;
        if let Login::Tokens(tokens) = known.login { Some(tokens) } else { None }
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
        let username = again.as_ref().or(wanted.username.as_ref());
        // Whoever signs in again keeps the name that the hub got there for this account.
        let known = username.and_then(|name| self.signed_in(user, &wanted.service, name));
        let client = match web.registration {
            Some(_) => Some(self.registration(&wanted.service)?.id),
            None => known.as_ref().and_then(|tokens| tokens.client.clone()),
        };
        let (state, nonce, verifier) = (random(), random(), Zeroizing::new(random()));
        let redirect = web.this_device.replace("{port}", &wanted.port.to_string());
        let challenge = BASE64URL_NOPAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()).as_ref());
        let mut address = Url::parse(&self.really(web.authorize)).expect("addresses of services are right");
        let mut query = address.query_pairs_mut();
        query
            .append_pair("client_id", client.as_deref().unwrap_or(NEWCOMER))
            .append_pair("redirect_uri", &redirect)
            .append_pair("response_type", "code")
            .append_pair("scope", &format!("{} {}", web.who, scopes.join(" ")))
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .extend_pairs(web.also.iter().chain(web.everywhere))
            .extend_pairs(username.map(|name| ("login_hint", name)));
        if web.registration.is_none() {
            query.append_pair("ext_agent_host_id", &self.host()?);
            if client.is_none() {
                query.append_pair("agent_name_hint", "Private Home Hub");
            }
            query.extend_pairs(known.iter().filter_map(|tokens| Some(("id_token_hint", tokens.id_token.as_ref()?))));
        }
        drop(query);
        let (id, service) = (Uuid::now_v7(), wanted.service.clone());
        let since = Instant::now();
        let visit =
            Visit { user, service, parts, again, state: state.clone(), nonce, client, verifier, redirect, since };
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
        // A service that didn't know the hub says now what it is called there from now on.
        let client = match (visit.client, said.get("client_id")) {
            (Some(known), Some(said)) if known != *said => {
                return Err(Error::SignIn("This response belongs to another sign-in. Please try again".into()));
            }
            (Some(known), _) => known,
            (None, Some(said)) if said != NEWCOMER => said.clone(),
            (None, _) => return Err(Error::SignIn("The provider didn't register the hub. Please try again".into())),
        };
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", &visit.verifier),
            ("redirect_uri", &visit.redirect),
        ];
        let granted = self.ask(&visit.service, &client, &form).await?;
        let web = services::web(&visit.service).ok_or(Error::NotFound)?;
        // People can untick what a program wants. A service that says nothing gave all of it.
        let scopes: Vec<String> = match &granted.scope {
            Some(scopes) => scopes.split(' ').map(str::to_owned).collect(),
            None => visit.parts.iter().filter_map(|part| Some(web.scopes(*part)?.needed.to_owned())).collect(),
        };
        let username = granted.id_token.as_deref().and_then(|said| email_in(said, &client, &visit.nonce));
        let (Some(refresh), Some(username)) = (granted.refresh_token, username) else {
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
        let introduced = web.registration.is_none();
        let (client, id_token) = (Some(client).filter(|_| introduced), granted.id_token.filter(|_| introduced));
        account.login =
            Login::Tokens(Tokens { access: granted.access_token, until, refresh, scopes, client, id_token });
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
        let client = match &tokens.client {
            Some(client) => client.clone(),
            None => self.registration(&account.service).map_err(|_| again())?.id,
        };
        let granted = self.ask(&account.service, &client, &form).await?;
        let access = Zeroizing::new(granted.access_token.clone());
        let new = Tokens {
            access: granted.access_token,
            until: until(granted.expires_in),
            // Some give out a new one every time.
            refresh: granted.refresh_token.unwrap_or_else(|| tokens.refresh.clone()),
            scopes: tokens.scopes.clone(),
            client: tokens.client.clone(),
            id_token: granted.id_token.filter(|_| tokens.client.is_some()).or_else(|| tokens.id_token.clone()),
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
        let mut form = vec![("token", tokens.refresh.as_str())];
        if let Some(client) = &tokens.client {
            form.extend([("token_type_hint", "refresh_token"), ("client_id", client)]);
        }
        if let Err(error) = self.post(&account.service, revoke, &form).await {
            tracing::info!("A service was not told that an account is not used any more: {error}");
        }
    }

    async fn post(&self, service: &str, address: &str, form: &[(&str, &str)]) -> Result<(StatusCode, Vec<u8>)> {
        let later = |problem: hub_internet::Problem| {
            tracing::debug!("A service does not answer: {problem}");
            Error::Later(format!("{} can't be reached right now", services::name(service)))
        };
        let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/x-www-form-urlencoded"));
        let address = &self.really(address);
        let request = Request { method: Method::POST, address, headers, body: body.into(), key: None };
        let response = self.internet.send(request).await.map_err(later)?;
        let status = response.status();
        Ok((status, hub_internet::read(response, 1024 * 1024).await.map_err(later)?))
    }

    async fn ask(&self, service: &str, client: &str, form: &[(&str, &str)]) -> Result<Granted> {
        let web = services::web(service).ok_or(Error::NotFound)?;
        let secret = match web.registration {
            Some(_) => self.registration(service).map_err(|_| again())?.secret,
            None => None,
        };
        let mut form = form.to_vec();
        form.push(("client_id", client));
        form.extend(secret.as_deref().map(|secret| ("client_secret", secret)));
        form.extend(web.everywhere);
        let (status, body) = self.post(service, web.token, &form).await?;
        if status.is_success() {
            return serde_json::from_slice(&body)
                .map_err(|_| Error::Later(format!("{} sent an invalid response", services::name(service))));
        }
        let error: Value = serde_json::from_slice(&body).unwrap_or_default();
        // Usually it is only a word, and at OpenAI sometimes an object with a code.
        let error = error.get("error").map(|error| error.get("code").unwrap_or(error));
        let error = error.and_then(Value::as_str).unwrap_or_default();
        tracing::info!("A service gave no key ({status}): {error}");
        Err(match error {
            "invalid_client" | "unauthorized_client" => Error::SignIn(
                "The provider doesn't recognize this hub. An administrator needs to register it again".into(),
            ),
            "invalid_grant" | "interaction_required" | "consent_required" | "login_required" => again(),
            // What OpenAI says about a key that is too old, or was used or given back before.
            "invalid_refresh_token" | "token_expired" => again(),
            error if error.starts_with("refresh_token_") => again(),
            _ => Error::Later(format!("The provider has a problem right now ({status})")),
        })
    }
}

fn until(seconds: Option<i64>) -> Timestamp {
    Timestamp::from_second(Timestamp::now().as_second() + seconds.unwrap_or(3600).clamp(0, 86400)).unwrap_or_default()
}
