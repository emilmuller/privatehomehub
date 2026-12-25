//! Accounts that a person has at other services, such as iCloud or Google.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A service the hub can get into for somebody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub sign_in: SignIn,
    /// What the owner of the hub has to do once, before anybody can sign in on a page of the service.
    #[serde(default)]
    pub setup: Option<Setup>,
    /// Where people see how much of their subscription they have used.
    #[serde(default)]
    pub usage: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    pub about: String,
    /// What to do there, one after the other.
    pub steps: Vec<String>,
    pub link: String,
    pub is_done: bool,
}

/// The name of this hub at a service.
#[derive(Clone, Serialize, Deserialize)]
pub struct Registration {
    pub id: String,
    /// Some services give one to programs, although it is not much of a secret there.
    #[serde(default)]
    pub secret: Option<String>,
}

/// Somebody wants to sign in on a page of the service. Their app waits for the answer on their own device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeginSignIn {
    /// The id of the service.
    pub service: String,
    /// Where the app waits.
    pub port: u16,
    /// Who they are there, if they said so already.
    #[serde(default)]
    pub username: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignInPage {
    pub id: Uuid,
    /// The page to open in a browser.
    pub address: String,
    /// The answer that belongs to it contains this.
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinishSignIn {
    pub id: Uuid,
    /// What came after the question mark.
    pub answer: String,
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
    /// On a page of the service, in a browser.
    Page {
        /// What to expect there.
        about: Option<String>,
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
