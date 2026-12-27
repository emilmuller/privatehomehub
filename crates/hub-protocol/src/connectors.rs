//! Connectors: MCP servers that people let their assistant use, such as the one of GitHub or Notion.
//!
//! Somebody pastes an address or the lines from the instructions of a server ([`LookFor`]), sees what it is and where it
//! goes ([`Offer`]), and adds it ([`NewConnector`]). It is private unless they share it, and everybody it is shared with
//! signs in as themselves.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::Audience;

/// The topic that changes whenever a connector does.
pub const CONNECTORS: &str = "connectors";

/// What somebody typed, by the name of the [`Blank`].
pub type Answers = BTreeMap<String, String>;

/// What somebody pasted: an address, a configuration for another program, a command or a whole text about a server. Or the
/// name of a service, to search for. Nothing for the best known ones.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LookFor {
    pub text: String,
}

/// A server that somebody could add.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub name: String,
    #[serde(default)]
    pub about: Option<String>,
    pub place: ConnectorPlace,
    /// What to fill in first.
    #[serde(default)]
    pub blanks: Vec<Blank>,
    /// What was filled in already in the text that somebody pasted. Of keys only that there is one, see `source`.
    #[serde(default)]
    pub given: Vec<String>,
    /// Why it can't be added.
    #[serde(default)]
    pub refused: Option<String>,
    /// The page of whoever made it.
    #[serde(default)]
    pub website: Option<String>,
    /// Who published it, as far as that was checked: a domain, or an account at GitHub.
    #[serde(default)]
    pub publisher: Option<String>,
    /// Goes back to the hub as it is.
    pub source: Value,
}

/// Where a server is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectorPlace {
    Internet {
        address: String,
        /// Whose site that is, such as `github.com`.
        site: String,
    },
    /// On another device at home. Only administrators can add those.
    AtHome { address: String },
    /// A program that runs on a computer.
    Program { command: String },
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

/// Something to fill in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blank {
    pub name: String,
    /// For people, such as `API key`.
    pub label: String,
    #[serde(default)]
    pub about: Option<String>,
    #[serde(default)]
    pub is_secret: bool,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub is_needed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewConnector {
    /// From the [`Offer`].
    pub source: Value,
    pub name: String,
    #[serde(default)]
    pub answers: Answers,
    #[serde(default = "private")]
    pub audience: Audience,
}

fn private() -> Audience {
    Audience::Private
}

/// A server that somebody's assistant can use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Connector {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub about: Option<String>,
    /// Whether whoever asks has added it. Only they can change it for everybody.
    pub is_mine: bool,
    /// The person who added it.
    pub added_by: Uuid,
    pub audience: Audience,
    /// Everybody uses it as the person who added it, without signing in themselves.
    #[serde(default)]
    pub is_access_shared: bool,
    pub place: ConnectorPlace,
    pub blanks: Vec<Blank>,
    /// The names of what is filled in, and what is filled in unless it is a key.
    pub given: BTreeMap<String, Option<String>>,
    pub sign_in: ConnectorSignIn,
    pub state: ConnectorState,
    /// Whoever asks has turned it off for their assistant.
    #[serde(default)]
    pub is_off: bool,
    pub tools: Vec<ConnectorTool>,
    /// The version of MCP that the server speaks.
    #[serde(default)]
    pub protocol: Option<String>,
    pub added_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorSignIn {
    /// The server lets everybody in, or everybody with the right key.
    NotNeeded,
    SignedOut,
    SignedIn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum ConnectorState {
    /// The hub is finding out what the server can do.
    Connecting,
    Ready,
    /// Something has to be filled in.
    Unfinished,
    SignIn {
        /// If they were signed in before.
        #[serde(default)]
        reason: Option<String>,
    },
    /// The hub tries again by itself.
    Trouble {
        reason: String,
        /// What the server or the connection said itself. It can be anything.
        #[serde(default)]
        details: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorTool {
    /// The way the server calls it.
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub about: Option<String>,
    pub does: Does,
    pub right: Right,
    /// The server has changed what it says about the tool since somebody allowed it, so it asks again.
    #[serde(default)]
    pub has_changed: bool,
}

/// What a tool does, in the words of its server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    /// Only looks something up.
    Reads,
    /// Adds something, and leaves everything else as it is.
    Adds,
    /// Can change or delete something.
    #[serde(other)]
    Changes,
}

/// What the assistant does before it uses a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Right {
    /// Uses it whenever it helps.
    Allow,
    /// Never uses it.
    Block,
    /// Asks every time.
    #[serde(other)]
    Ask,
}

/// Changes a connector. What is `None` stays.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeConnector {
    pub name: Option<String>,
    pub audience: Option<Audience>,
    pub is_access_shared: Option<bool>,
    /// Only for whoever asks.
    pub is_off: Option<bool>,
    pub answers: Option<Answers>,
    /// Rights by the names of the tools. The ones that are not in it stay.
    pub rights: Option<BTreeMap<String, Right>>,
}

/// Somebody wants to sign in on the page of a server. Their app waits for the answer on their own device.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BeginConnectorSignIn {
    /// Where the app waits.
    pub port: u16,
    /// What the hub is called there, if the service wants somebody to register it by hand.
    #[serde(default)]
    pub client: Option<HubThere>,
}

/// What a hub is called at a service.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubThere {
    pub id: String,
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectorSignInStep {
    /// The page to open in a browser.
    Page(crate::accounts::SignInPage),
    /// The service only lets programs in that it knows. Somebody registers the hub there first.
    Register {
        /// The site of the service.
        site: String,
        /// What to enter there as the address to go back to.
        go_back_to: String,
        /// The page of the service where somebody does that, if the hub knows it.
        #[serde(default)]
        page: Option<String>,
    },
}

/// Questions of a server while it does something, for the person whose assistant asked it to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Form {
    /// The name of the connector.
    pub connector: String,
    pub questions: Vec<Question>,
}

impl Form {
    /// The label of the first field that needs an answer and has none.
    pub fn missing(&self, answers: &FormAnswers) -> Option<&str> {
        let is_missing = |question: &Question, field: &Field| {
            let given = answers.get(&question.key).and_then(|given| given.get(&field.name)).or(field.default.as_ref());
            field.is_needed && given.is_none_or(|given| given.is_null() || given.as_str().is_some_and(str::is_empty))
        };
        let fields = self.questions.iter().flat_map(|one| one.fields.iter().map(move |field| (one, field)));
        fields.into_iter().find(|(question, field)| is_missing(question, field)).map(|(_, field)| &*field.label)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    /// The key with which the answer goes back.
    pub key: String,
    /// In the words of the server.
    pub message: String,
    /// A page to open, instead of something to fill in here.
    #[serde(default)]
    pub page: Option<Page>,
    #[serde(default)]
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub address: String,
    /// Whose site that is.
    pub site: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub about: Option<String>,
    pub kind: FieldKind,
    #[serde(default)]
    pub is_needed: bool,
    #[serde(default)]
    pub default: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldKind {
    Text {
        /// How many characters it may have.
        #[serde(default)]
        most: Option<u32>,
        /// How it has to look, such as `name@example.com`.
        #[serde(default)]
        example: Option<String>,
    },
    Number {
        #[serde(default)]
        least: Option<f64>,
        #[serde(default)]
        most: Option<f64>,
        is_whole: bool,
    },
    YesNo,
    Choice {
        choices: Vec<FieldChoice>,
        /// Any number of them.
        #[serde(default)]
        is_many: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChoice {
    pub value: String,
    pub label: String,
}

/// What somebody answered to a [`Form`]: the fields of each question by its key.
pub type FormAnswers = BTreeMap<String, BTreeMap<String, Value>>;
