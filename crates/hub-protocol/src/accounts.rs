//! Accounts that a person has at other services, such as iCloud or Google.
//!
//! The hub gets into each of them once, and then does as much with it as the person wants: a [`Part`] is mail or
//! calendars, and each can be turned on and off at any time.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The topic of the live connection that tells somebody's apps that something about their accounts changed.
pub const ACCOUNTS: &str = "accounts";

/// What the hub does with an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Mail,
    Calendars,
    /// The AI of a person answers with a subscription that they have there.
    Models,
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

impl Part {
    /// In a sentence, such as "Google didn't give the hub access to your calendars".
    pub fn yours(self) -> &'static str {
        match self {
            Self::Mail => "your email",
            Self::Calendars => "your calendars",
            Self::Models => "your plan",
            Self::Unknown => "this",
        }
    }
}

/// A service the hub can get into for somebody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub sign_in: SignIn,
    /// What the hub can do with an account there.
    #[serde(default)]
    pub parts: Vec<Part>,
    /// How to get a link that shows a calendar there, if the hub cannot always get into them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_link: Option<GetLink>,
    /// What the owner of the hub has to do once, before anybody can sign in on a page of the service.
    #[serde(default)]
    pub setup: Option<Setup>,
    /// Where people see how much of their subscription they have used.
    #[serde(default)]
    pub usage: Option<String>,
}

/// Where somebody finds the link of a calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetLink {
    pub about: String,
    pub link: String,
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
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

/// What an email address or another name says about the account it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundService {
    pub service: Service,
    /// Somebody has to say where these are, because the hub could not find out.
    #[serde(default)]
    pub needs_places: Vec<Part>,
    /// The account, if the hub gets into it already.
    #[serde(default)]
    pub account: Option<Uuid>,
}

/// Where things are at a service that the hub does not know. It finds most of them by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Places {
    /// The CalDAV address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendars: Option<String>,
    /// The server that has the mail, and the one that sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends: Option<String>,
}

/// Lets the hub into an account with a password.
#[derive(Clone, Serialize, Deserialize)]
pub struct NewAccount {
    /// The id of the service.
    pub service: String,
    pub username: String,
    pub password: String,
    /// What the hub should do with it.
    pub parts: Vec<Part>,
    #[serde(default)]
    pub places: Places,
}

impl NewAccount {
    /// The mail of an address at a service that the hub does not know.
    pub fn mailbox(address: &str, password: &str) -> Self {
        Self {
            service: "other".into(),
            username: address.into(),
            password: password.into(),
            parts: vec![Part::Mail],
            places: Places::default(),
        }
    }
}

/// Somebody wants to sign in on a page of the service. Their app waits for the answer on their own device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeginSignIn {
    /// The id of the service.
    pub service: String,
    /// What the hub should do with the account. The page asks for all of that at once.
    pub parts: Vec<Part>,
    /// Where the app waits.
    pub port: u16,
    /// Who they are there, if they said so already.
    #[serde(default)]
    pub username: Option<String>,
    /// The account they want to sign in to again, if it has to be that one.
    #[serde(default)]
    pub account: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// The hub got into an account, or tried to do something more with one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedAccount {
    pub account: ConnectedAccount,
    /// What did not work, although the rest did.
    #[serde(default)]
    pub problems: Vec<PartProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartProblem {
    pub part: Part,
    pub reason: String,
    pub helps: Helps,
}

/// What may help if the hub does not get into a part of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Helps {
    /// To sign in again, with a password that is good for this too, or with one permission more on the page.
    SignIn,
    /// To say where it is.
    Place,
    /// To wait and try again.
    #[serde(other)]
    Later,
}

/// An account that the hub gets into for the person who added it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedAccount {
    pub id: Uuid,
    pub service: Service,
    pub username: String,
    /// Whether the hub has a password. Otherwise the service gave it a key of its own.
    pub has_password: bool,
    pub since: Timestamp,
    pub uses: Vec<PartInUse>,
}

impl ConnectedAccount {
    pub fn used_for(&self, part: Part) -> Option<&PartInUse> {
        self.uses.iter().find(|used| used.part == part)
    }
}

/// What the hub does with an account, and how that goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartInUse {
    pub part: Part,
    /// The servers it asks, such as `imap.gmail.com`.
    #[serde(default)]
    pub servers: Vec<String>,
    /// The names of the calendars that are here.
    #[serde(default)]
    pub names: Vec<String>,
    pub state: PartState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PartState {
    /// `synced` is when the hub last looked, unless the service says by itself when something is new.
    Current { synced: Option<Timestamp> },
    /// The hub gets what it does not have yet.
    Syncing { done: u32, all: u32 },
    /// The service does not let the hub in any more.
    SignIn { reason: String },
    /// The hub tries again by itself.
    Trouble { reason: String },
}

/// Does something more with an account that is here already.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TurnOn {
    #[serde(default)]
    pub places: Places,
}
