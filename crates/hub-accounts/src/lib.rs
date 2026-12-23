//! Accounts that people have at other services, such as iCloud, and how the hub gets into them.
//!
//! Everything about an account is in the safe of the hub and in no database: the password, and also what it is used
//! for. So neither the AI nor a restore point can point somebody's account at something it was not meant for.

mod services;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use data_encoding::BASE64;
use hub_internet::reqwest::header::HeaderValue;
use hub_protocol::accounts::{self, Service};
use hub_safe::Safe;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;
use zeroize::Zeroizing;

pub use services::{OTHER, all as services, get as service, of as service_of, places_for_calendars};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("there is no such account")]
    NotFound,
    #[error(transparent)]
    Safe(#[from] hub_safe::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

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
    Password { password: String },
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

    /// What proves to the service who asks.
    pub fn key(&self) -> HeaderValue {
        let Login::Password { password } = &self.login;
        let both = Zeroizing::new(format!("{}:{password}", self.username));
        let text = Zeroizing::new(format!("Basic {}", BASE64.encode(both.as_bytes())));
        let mut key = HeaderValue::from_str(&text).expect("only letters and digits");
        key.set_sensitive(true);
        key
    }

    /// Lets the hub in again after the password there has changed.
    pub fn set_password(&mut self, password: &str) {
        self.login = Login::Password { password: password.into() };
    }

    pub fn service(&self) -> Service {
        services::get(&self.service).or_else(|| services::get(OTHER)).expect("there are always others")
    }

    /// For the person it belongs to.
    pub fn about(&self) -> accounts::Account {
        accounts::Account { id: self.id, service: self.service(), username: self.username.clone() }
    }

    pub fn used_for<T: for<'a> Deserialize<'a> + Default>(&self, part: &str) -> T {
        self.uses.get(part).and_then(|uses| serde_json::from_value(uses.clone()).ok()).unwrap_or_default()
    }

    pub fn use_for<T: Serialize>(&mut self, part: &str, uses: &T) {
        self.uses.insert(part.into(), serde_json::to_value(uses).unwrap_or_default());
    }
}

/// Cheap to clone. Whoever holds this can get into the accounts of everyone.
#[derive(Clone)]
pub struct Accounts {
    safe: Safe,
    changing: Arc<Mutex<()>>,
}

impl Accounts {
    pub fn new(safe: Safe) -> Self {
        Self { safe, changing: Arc::default() }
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

    /// The ones of everybody.
    pub fn all(&self) -> Result<Vec<Account>> {
        self.named("account/")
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
}

fn name(user: Uuid, id: Uuid) -> String {
    format!("account/{user}/{id}")
}
