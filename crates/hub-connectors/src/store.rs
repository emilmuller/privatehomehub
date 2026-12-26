//! Keeps the connectors in the safe of the hub.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use hub_agent_files::servers::Server;
use hub_protocol::{
    Audience,
    connectors::{Answers, Right},
};
use hub_safe::Safe;
use jiff::Timestamp;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{Result, Use, lock, sign_in::Keeper};

/// A server that somebody added.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Added {
    pub id: Uuid,
    /// The account and the person of whoever added it.
    pub owner: Uuid,
    pub person: Uuid,
    pub name: String,
    /// Has a blank wherever a key belongs.
    pub server: Server,
    pub audience: Audience,
    /// Everybody uses it with the keys of the owner.
    #[serde(default)]
    pub is_access_shared: bool,
    #[serde(default)]
    pub is_at_home: bool,
    /// Nobody has chosen the name, so what the server calls itself is better. Devices at home often have only an address.
    #[serde(default)]
    pub has_no_name: bool,
    pub added_at: Timestamp,
}

impl Added {
    /// Whose keys the assistant of a person uses.
    pub fn used_by(&self, user: Uuid) -> Use {
        Use { connector: self.id, user: if self.is_access_shared { self.owner } else { user } }
    }
}

/// What one person has said about a server.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mine {
    pub answers: Answers,
    pub is_off: bool,
    /// By the names of the tools.
    pub rights: BTreeMap<String, Allowed>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Allowed {
    pub right: Right,
    /// What the server said about the tool then, see [`crate::catalog::Listed::mark`].
    pub mark: String,
}

pub struct Store {
    safe: Safe,
    changing: Arc<Mutex<()>>,
}

const ADDED: &str = "connector/";

fn mine(user: Uuid, id: Uuid) -> String {
    format!("connector-of/{user}/{id}")
}

fn key(user: Uuid, id: Uuid) -> String {
    format!("connector-key/{user}/{id}")
}

impl Store {
    pub fn new(safe: Safe) -> Self {
        Self { safe, changing: Arc::default() }
    }

    fn read<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let Some(text) = self.safe.get(name)? else { return Ok(None) };
        Ok(serde_json::from_str(&text).inspect_err(|error| tracing::error!("A connector can't be read: {error}")).ok())
    }

    fn write(&self, name: &str, what: &impl Serialize) -> Result<()> {
        let text = Zeroizing::new(serde_json::to_string(what).expect("a connector can always be written"));
        Ok(self.safe.put(name, &text)?)
    }

    pub fn all(&self) -> Result<Vec<Added>> {
        self.safe.names(ADDED).iter().filter_map(|name| self.read(name).transpose()).collect()
    }

    pub fn get(&self, id: Uuid) -> Result<Option<Added>> {
        self.read(&format!("{ADDED}{id}"))
    }

    pub fn put(&self, added: &Added) -> Result<()> {
        self.write(&format!("{ADDED}{}", added.id), added)
    }

    pub fn remove(&self, id: Uuid) -> Result<()> {
        Ok(self.safe.remove(&format!("{ADDED}{id}"))?)
    }

    pub fn mine(&self, user: Uuid, id: Uuid) -> Result<Mine> {
        Ok(self.read(&mine(user, id))?.unwrap_or_default())
    }

    /// Changes it as it is now, whoever else is changing it.
    pub fn change_mine(&self, user: Uuid, id: Uuid, change: impl FnOnce(&mut Mine)) -> Result<()> {
        let _one = lock(&self.changing);
        let mut now = self.mine(user, id)?;
        change(&mut now);
        self.write(&mine(user, id), &now)
    }

    pub fn forget_mine(&self, user: Uuid, id: Uuid) -> Result<()> {
        Ok(self.safe.remove(&mine(user, id))?)
    }

    pub fn keeper(&self, user: Uuid, id: Uuid) -> Keeper {
        Keeper::new(&self.safe, key(user, id))
    }

    /// Everybody who has said something about a server or signed in to it.
    pub fn users_of(&self, id: Uuid) -> Vec<Uuid> {
        let end = format!("/{id}");
        let names = ["connector-of/", "connector-key/"].into_iter().flat_map(|beginning| {
            let names = self.safe.names(beginning).into_iter();
            names.map(move |name| (beginning, name)).collect::<Vec<_>>()
        });
        let mut users: Vec<Uuid> = names
            .filter_map(|(beginning, name)| name.strip_prefix(beginning)?.strip_suffix(&end)?.parse().ok())
            .collect();
        users.sort();
        users.dedup();
        users
    }
}
