//! Apps that somebody else made and that a person uses with their hub.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How much an app may do with one part of the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    /// Includes reading.
    Write,
}

/// A part of the hub that other apps can use, such as calendars. Every feature describes its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaInfo {
    pub id: String,
    pub name: String,
    /// What an app can do there, in one sentence.
    pub about: String,
    /// Whether apps can change something there, or only look.
    pub can_write: bool,
    /// What to add to the address of the hub in programs that want a complete one, such as `/calendar.ics`.
    pub path: Option<String>,
}

/// What an app may do. Always on behalf of one person, and never more than this person may do.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Allowed {
    /// By the id of the area. What is missing is closed.
    pub areas: BTreeMap<String, Access>,
    /// Also what only this person can see. Without it, the app sees what everybody at home sees.
    #[serde(default)]
    pub private: bool,
}

impl Allowed {
    pub fn includes(&self, area: &str, access: Access) -> bool {
        self.areas.get(area).is_some_and(|allowed| *allowed >= access)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedApp {
    pub id: Uuid,
    pub name: String,
    /// The website that vouches for the app. Empty for apps that use a password, where the person chose the name.
    pub website: Option<String>,
    pub allowed: Allowed,
    pub connected_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
}

/// Everything the screen for connected apps shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedApps {
    pub apps: Vec<ConnectedApp>,
    pub areas: Vec<AreaInfo>,
    /// Where other apps reach the hub, best first.
    pub addresses: Vec<String>,
}

/// Connects an app that can only sign in with a username and a password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewAppPassword {
    pub name: String,
    pub allowed: Allowed,
}

/// Shown once. The hub only keeps a fingerprint of the password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppPassword {
    pub app: ConnectedApp,
    pub username: String,
    pub password: String,
}

/// The code on the page of an app that wants to connect.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectCode {
    pub code: String,
}

/// An app that waits for somebody to let it in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRequest {
    /// What the app calls itself. Only the website is certain.
    pub name: String,
    pub website: String,
    /// Where access is handed over. Empty if that is a program on the computer that shows the code.
    pub goes_to: Option<String>,
    /// What the app would like to do.
    pub wants: Allowed,
    pub expires_at: Timestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnswerApp {
    pub code: String,
    /// Empty to turn the app away.
    pub allowed: Option<Allowed>,
}
