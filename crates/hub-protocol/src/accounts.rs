//! Accounts that a person has at other services, such as iCloud or Google.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A service the hub can get into for somebody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub sign_in: SignIn,
}

/// How people let the hub into their account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignIn {
    /// With a password.
    Password {
        /// What to know about it, if the usual one does not work there.
        about: Option<String>,
        /// Where to get one.
        link: Option<String>,
    },
    /// Not at all. There is only a link that shows what is in there.
    OnlyLink {
        about: String,
        /// Where to find it.
        link: Option<String>,
    },
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

/// An account that the hub gets into for the person who added it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: Uuid,
    pub service: Service,
    pub username: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct NewAccount {
    /// The id of the service.
    pub service: String,
    /// Where it is, if the service is not one the hub knows.
    #[serde(default)]
    pub address: Option<String>,
    pub username: String,
    pub password: String,
}
