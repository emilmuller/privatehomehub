//! Accounts that people have at other services, such as iCloud, and how the hub gets into them.
//!
//! Somebody signs in once, and says what the hub should do with the account: mail, calendars or both. Each part of the hub
//! that does something with accounts is a [`PartOfHub`], and [`Connections`] asks all of them. So nobody signs in twice,
//! and every account has one place where it says what it is used for.
//!
//! Everything about an account is in the safe of the hub and in no database: the password, and also what it is used
//! for. So neither the AI nor a restore point can point somebody's account at something it was not meant for.

mod connections;
mod noticing;
mod routes;
mod services;
mod typed;
mod web;

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
};

use data_encoding::BASE64;
use hub_internet::{Internet, reqwest::header::HeaderValue};
use hub_protocol::accounts::{Part, Service};
use hub_safe::Safe;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;
use zeroize::Zeroizing;

pub use connections::{Answer, Connections, Kept, Knows, PartOfHub, Refused, Who, tell};
pub use routes::router;
pub use services::{OTHER, places_for_calendars, servers_for_mail, service_for_mail};
pub use typed::{typed_name, typed_passwords};

/// What proves to a service who asks, for protocols other than the one of the web.
pub enum Proof {
    Password(Zeroizing<String>),
    Token(Zeroizing<String>),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("there is no such account")]
    NotFound,
    /// Only the person themselves can change that, by signing in again.
    #[error("{0}")]
    SignIn(String),
    /// It may work later.
    #[error("{0}")]
    Later(String),
    #[error("{0}")]
    Invalid(String),
    /// Something in the hub itself, which nobody can do anything about.
    #[error("a part of the hub failed: {0}")]
    Here(String),
    #[error(transparent)]
    Safe(#[from] hub_safe::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: Uuid,
    /// The person's account here.
    pub user: Uuid,
    pub service: String,
    pub username: String,
    login: Login,
    /// What each part of the hub does with it, by the name of the part.
    #[serde(default)]
    uses: BTreeMap<String, Value>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Login {
    Password {
        password: String,
    },
    /// Somebody signed in on a page of the service, which gave the hub a key of its own.
    Tokens(web::Tokens),
}

impl Account {
    pub fn new(user: Uuid, service: &str, username: &str, password: &str) -> Self {
        let login = Login::Password { password: password.into() };
        Self {
            id: Uuid::now_v7(),
            user,
            service: service.into(),
            username: username.into(),
            login,
            uses: BTreeMap::new(),
        }
    }

    /// Lets the hub in again after the password there has changed.
    pub fn set_password(&mut self, password: &str) {
        self.login = Login::Password { password: password.into() };
    }

    /// Lets the hub in again the way it gets into another one.
    pub fn sign_in_like(&mut self, other: &Account) {
        self.login = other.login.clone();
    }

    pub fn used_for<T: for<'a> Deserialize<'a> + Default>(&self, part: &str) -> T {
        self.uses.get(part).and_then(|uses| serde_json::from_value(uses.clone()).ok()).unwrap_or_default()
    }

    pub fn use_for<T: Serialize>(&mut self, part: &str, uses: &T) {
        self.uses.insert(part.into(), serde_json::to_value(uses).unwrap_or_default());
    }

    pub fn use_no_more_for(&mut self, part: &str) {
        self.uses.remove(part);
    }

    /// Whether the hub has a password, and not a key that the service gave it.
    pub fn has_password(&self) -> bool {
        matches!(self.login, Login::Password { .. })
    }

    /// Whether the service lets the hub into this part, as far as anybody can know without asking it. Whoever signs in on
    /// a page says so there, and a password is good for whatever it is good for.
    pub fn allows(&self, part: Part) -> bool {
        match &self.login {
            Login::Password { .. } => true,
            Login::Tokens(tokens) => tokens.allow(&self.service, part),
        }
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self.service == other.service && self.username.to_lowercase() == other.username.to_lowercase()
    }
}

/// Cheap to clone. Whoever holds this can get into the accounts of everyone.
#[derive(Clone)]
pub struct Accounts {
    safe: Safe,
    internet: Internet,
    /// Only in tests: stands in for the services that have a page to sign in.
    pretend: Option<String>,
    changing: Arc<Mutex<()>>,
    waiting: web::Waiting,
    /// Only one at a time gets a new key.
    renewing: Arc<tokio::sync::Mutex<()>>,
    resting: Arc<Mutex<HashSet<Uuid>>>,
}

impl Accounts {
    pub fn new(safe: Safe, internet: Internet, pretend: Option<String>) -> Self {
        let (changing, waiting, renewing, resting) = Default::default();
        Self { safe, internet, pretend, changing, waiting, renewing, resting }
    }

    /// Whether the hub leaves everything of this person alone, because their account here was removed.
    pub fn set_resting(&self, user: Uuid, rests: bool) {
        let mut resting = self.resting.lock().unwrap_or_else(PoisonError::into_inner);
        if rests {
            resting.insert(user)
        } else {
            resting.remove(&user)
        };
    }

    /// The services that people can choose from.
    pub fn services(&self) -> Vec<Service> {
        services::all(&self.registered())
    }

    pub fn service(&self, id: &str) -> Option<Service> {
        self.services().into_iter().find(|service| service.id == id)
    }

    /// Where an email address belongs. `None` if it is not one.
    pub fn service_of(&self, email: &str) -> Option<Service> {
        services::of(email, &self.registered())
    }

    /// Where an account is.
    pub fn service_with(&self, account: &Account) -> Service {
        self.service(&account.service).or_else(|| self.service(OTHER)).expect("there are always others")
    }

    /// What proves to the service who asks.
    pub async fn key(&self, account: &Account) -> Result<HeaderValue> {
        let text = match &account.login {
            Login::Password { password } => {
                let both = Zeroizing::new(format!("{}:{password}", account.username));
                format!("Basic {}", BASE64.encode(both.as_bytes()))
            }
            Login::Tokens(tokens) => format!("Bearer {}", *self.access(account, tokens).await?),
        };
        let mut key = HeaderValue::from_str(&Zeroizing::new(text))
            .map_err(|_| Error::SignIn("The hub needs to sign in to this account again".into()))?;
        key.set_sensitive(true);
        Ok(key)
    }

    /// The same for a service that does not speak the language of the web.
    pub async fn proof(&self, account: &Account) -> Result<Proof> {
        Ok(match &account.login {
            Login::Password { password } => Proof::Password(Zeroizing::new(password.clone())),
            Login::Tokens(tokens) => Proof::Token(self.access(account, tokens).await?),
        })
    }

    fn read(&self, name: &str) -> Result<Option<Account>> {
        let Some(text) = self.safe.get(name)? else { return Ok(None) };
        Ok(serde_json::from_str(&text).inspect_err(|error| tracing::error!("An account cannot be read: {error}")).ok())
    }

    fn write(&self, account: &Account) -> Result<()> {
        let text = Zeroizing::new(serde_json::to_string(account).expect("an account can always be written"));
        Ok(self.safe.put(&name(account.user, account.id), &text)?)
    }

    fn named(&self, beginning: &str) -> Result<Vec<Account>> {
        let names = self.safe.names(beginning);
        names.iter().filter_map(|name| self.read(name).transpose()).collect()
    }

    /// The ones of everybody whose account here is in use.
    pub fn all(&self) -> Result<Vec<Account>> {
        let mut accounts = self.named("account/")?;
        let resting = self.resting.lock().unwrap_or_else(PoisonError::into_inner);
        accounts.retain(|account| !resting.contains(&account.user));
        Ok(accounts)
    }

    pub fn of(&self, user: Uuid) -> Result<Vec<Account>> {
        self.named(&format!("account/{user}/"))
    }

    pub fn get(&self, user: Uuid, id: Uuid) -> Result<Account> {
        self.read(&name(user, id))?.ok_or(Error::NotFound)
    }

    pub fn add(&self, account: &Account) -> Result<()> {
        self.write(account)
    }

    /// Changes an account as it is now, whoever else is changing it.
    pub fn change<T>(&self, user: Uuid, id: Uuid, change: impl FnOnce(&mut Account) -> T) -> Result<T> {
        let _one = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut account = self.get(user, id)?;
        let result = change(&mut account);
        self.write(&account)?;
        Ok(result)
    }

    pub fn remove(&self, user: Uuid, id: Uuid) -> Result<()> {
        let _one = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(self.safe.remove(&name(user, id))?)
    }

    /// Forgets all the accounts that somebody has elsewhere, with their passwords.
    pub fn forget(&self, user: Uuid) -> Result<()> {
        self.of(user)?.iter().try_for_each(|account| self.remove(user, account.id))
    }
}

fn name(user: Uuid, id: Uuid) -> String {
    format!("account/{user}/{id}")
}
