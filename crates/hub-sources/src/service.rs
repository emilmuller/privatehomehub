//! What the hub needs from another system.

use std::time::Duration;

use bytes::Bytes;
use futures::{future::BoxFuture, stream::BoxStream};
use hub_protocol::{History, sources::Service as Kind};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{SourcesError, immich::Immich};

/// Something there that should be here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Thing {
    pub theirs: String,
    pub name: String,
    /// What to ask for to get the content. If somebody edited it there, this is the edited one.
    pub file: String,
    /// The original of an edited photo, and how a live photo moves.
    pub parts: Vec<Part>,
    /// Without the albums, which can be heard of separately.
    pub history: History,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Part {
    pub name: String,
    pub file: String,
}

pub(crate) enum News {
    Things(Vec<Thing>),
    /// These are in the album of this name.
    Album(String, Vec<String>),
}

pub(crate) struct Content {
    pub mime: String,
    /// If it is known, less than this is not all of it.
    pub size: Option<u64>,
    pub bytes: BoxStream<'static, reqwest::Result<Bytes>>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum Trouble {
    /// It is off, or the network is. Trying again later helps.
    #[error("It does not answer. Is it switched on, and is the address right?")]
    Unreachable,
    #[error("It does not accept the key. Please make a new one there")]
    Key,
    #[error("The key is not allowed to do this. It needs the permission {0}")]
    Permission(String),
    /// Trying the others makes sense.
    #[error("{0}")]
    Other(String),
}

impl Trouble {
    pub fn for_people(self) -> SourcesError {
        SourcesError::Refused(self.to_string())
    }

    /// Whether everything else would fail in the same way.
    pub fn is_for_all(&self) -> bool {
        !matches!(self, Self::Other(_))
    }
}

impl From<reqwest::Error> for Trouble {
    fn from(error: reqwest::Error) -> Self {
        tracing::debug!("Another system does not answer: {error:?}");
        if error.is_decode() {
            Self::Other("It said something that the hub does not understand".into())
        } else {
            Self::Unreachable
        }
    }
}

pub(crate) type Answer<T> = Result<T, Trouble>;

pub(crate) trait Service: Send + Sync {
    /// Whose account this is.
    fn hello(&self) -> BoxFuture<'_, Answer<String>>;

    /// Says what is new since `cursor`, and everything if that is null. Returns where to go on the next time.
    fn look(&self, cursor: Value, news: mpsc::Sender<News>) -> BoxFuture<'_, Answer<Value>>;

    fn content<'a>(&'a self, file: &'a str) -> BoxFuture<'a, Answer<Content>>;
}

pub(crate) fn client() -> reqwest::Result<Client> {
    Client::builder()
        .user_agent("HomeHub")
        .connect_timeout(Duration::from_secs(10))
        // A long video takes its time, but not without anything arriving.
        .read_timeout(Duration::from_secs(60))
        // The key must not go anywhere else.
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

pub(crate) fn open(client: &Client, kind: Kind, address: &str, key: &str) -> Box<dyn Service> {
    match kind {
        Kind::Immich => Box::new(Immich::new(client.clone(), address, key)),
    }
}

/// Finds out what somebody meant by an address, and whose account the key is for. The key only goes to an address where
/// the right kind of system answers.
pub(crate) async fn find(
    client: &Client,
    kind: Kind,
    address: &str,
    key: &str,
) -> Result<(String, String), SourcesError> {
    let typed = address.trim().trim_end_matches('/');
    if typed.is_empty() || key.is_empty() {
        return Err(SourcesError::Refused("Please fill in the address and the key".into()));
    }
    let candidates: Vec<String> = if typed.contains("://") {
        vec![typed.into()]
    } else {
        let has_port = typed
            .split('/')
            .next()
            .is_some_and(|host| host.rsplit(':').next().is_some_and(|p| p.parse::<u16>().is_ok()));
        let mut all = vec![format!("https://{typed}"), format!("http://{typed}")];
        if !has_port {
            let port = match kind {
                Kind::Immich => Immich::PORT,
            };
            let (host, path) =
                typed.split_once('/').map_or((typed, String::new()), |(host, path)| (host, format!("/{path}")));
            all.push(format!("http://{host}:{port}{path}"));
        }
        all
    };
    for candidate in candidates {
        let found = match kind {
            Kind::Immich => Immich::is_at(client, &candidate).await,
        };
        if let Some(address) = found {
            let account = open(client, kind, &address, key).hello().await.map_err(Trouble::for_people)?;
            return Ok((address, account));
        }
    }
    Err(SourcesError::Refused(format!("{} does not answer at this address. Is it switched on?", kind.name())))
}

/// The same everywhere: what the number of an answer means.
pub(crate) fn check(status: StatusCode, permission: &str) -> Answer<()> {
    match status {
        status if status.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED => Err(Trouble::Key),
        StatusCode::FORBIDDEN => Err(Trouble::Permission(permission.into())),
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT => {
            Err(Trouble::Unreachable)
        }
        status => Err(Trouble::Other(format!("It answered with {status}"))),
    }
}
