//! A connection to one server for one person.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use http::{HeaderName, HeaderValue};
use rmcp::{
    ClientHandler, ErrorData, RoleClient,
    model::{
        ClientCapabilities, ClientConfig, ElicitRequestParams, ElicitResult, ElicitationCapability,
        FormElicitationCapability, Implementation, ProtocolVersion, ServerPeerInfo, UrlElicitationCapability,
    },
    service::{
        ClientInitializeError, ClientLifecycleMode, NotificationContext, Peer, RequestContext, RunningService,
        serve_client_with_lifecycle,
    },
    transport::{
        AuthorizationManager, StreamableHttpClientTransport, auth::AuthClient,
        streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use tokio::sync::{mpsc::UnboundedSender, oneshot};
use url::Url;

use crate::{
    old::{self, Along},
    outside::Reach,
};

/// So long a server may take until it says hello.
const PATIENCE: Duration = Duration::from_secs(45);

/// Where a server is and what goes along with every request, with everything filled in.
pub struct Way {
    pub address: String,
    pub headers: std::collections::BTreeMap<String, String>,
    /// It is known to speak only the first way over HTTP.
    pub is_old: bool,
}

/// Why there is no connection.
#[derive(Debug, Clone)]
pub enum NoLine {
    /// Somebody has to sign in, or again. This is what the server said about it.
    SignIn(Option<String>),
    Trouble(Trouble),
}

/// What is wrong with a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    /// In words for people.
    pub why: String,
    /// What the server or the connection said itself, for whoever wants to find out more.
    pub said: Option<String>,
}

impl<T: Into<String>> From<T> for Trouble {
    fn from(why: T) -> Self {
        Self { why: why.into(), said: None }
    }
}

pub struct Line {
    service: RunningService<RoleClient, Ear>,
    /// It speaks the first way over HTTP.
    pub is_old: bool,
}

/// A question that a server asks in the middle of something.
pub struct Asked {
    pub question: ElicitRequestParams,
    pub answer: oneshot::Sender<ElicitResult>,
}

/// Hears what a server says without having been asked. Servers of the newest version never do.
#[derive(Clone, Default)]
pub struct Ear(Arc<Heard>);

#[derive(Default)]
struct Heard {
    tools_changed: AtomicBool,
    /// Whoever is waiting for the server to do something. A question does not say which of them it is about.
    waiting: Mutex<Vec<(usize, UnboundedSender<Asked>)>>,
}

impl Ear {
    /// Hears the questions from now on, until what this returns is dropped.
    pub fn listen(&self, to: UnboundedSender<Asked>) -> Listening {
        let mut waiting = self.0.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let number = waiting.last().map_or(0, |(number, _)| number + 1);
        waiting.push((number, to));
        Listening { ear: self.clone(), number }
    }
}

pub struct Listening {
    ear: Ear,
    number: usize,
}

impl Drop for Listening {
    fn drop(&mut self) {
        let mut waiting = self.ear.0.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.retain(|(number, _)| *number != self.number);
    }
}

impl ClientHandler for Ear {
    fn get_info(&self) -> ClientConfig {
        let asks = ElicitationCapability::new()
            .with_form(FormElicitationCapability::default())
            .with_url(UrlElicitationCapability::default());
        let mut can = ClientCapabilities::builder().enable_tasks().build();
        can.elicitation = Some(asks);
        let us = Implementation::new("private-home-hub", env!("CARGO_PKG_VERSION")).with_title("Private Home Hub");
        ClientConfig::new(can, us)
    }

    async fn create_elicitation(
        &self,
        question: ElicitRequestParams,
        _: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        let nobody = || ErrorData::invalid_request("nobody is there to answer", None);
        let to = {
            let waiting = self.0.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            waiting.last().map(|(_, to)| to.clone())
        };
        let (answer, answered) = oneshot::channel();
        to.and_then(|to| to.send(Asked { question, answer }).ok()).ok_or_else(nobody)?;
        answered.await.map_err(|_| nobody())
    }

    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.0.tools_changed.store(true, Ordering::Relaxed);
    }
}

impl Line {
    /// Connects in the newest way that the server speaks.
    pub async fn connect(way: &Way, reach: &Reach, key: Option<AuthorizationManager>) -> Result<Self, NoLine> {
        let address = reach.check(&way.address).map_err(|why| NoLine::Trouble(why.into()))?;
        let headers = headers(way).map_err(|why| NoLine::Trouble(why.into()))?;
        let key = key.map(|manager| AuthClient::new(reach.client.clone(), manager));
        let old = Along { headers: headers.clone(), key: key.clone() };
        if way.is_old
            && let Some(line) = Self::connect_old(reach, &address, old.clone()).await?
        {
            return Ok(line);
        }
        let config = StreamableHttpClientTransportConfig::with_uri(way.address.as_str()).custom_headers(headers);
        let mode = ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::LATEST],
            legacy_version: Some(ProtocolVersion::LATEST_WITH_INITIALIZE),
        };
        let connecting = async {
            match key {
                Some(key) => {
                    let transport = StreamableHttpClientTransport::with_client(key, config);
                    serve_client_with_lifecycle(Ear::default(), transport, mode).await
                }
                None => {
                    let transport = StreamableHttpClientTransport::with_client(reach.client.clone(), config);
                    serve_client_with_lifecycle(Ear::default(), transport, mode).await
                }
            }
        };
        let error = match tokio::time::timeout(PATIENCE, connecting).await {
            Ok(Ok(service)) => return Ok(Self { service, is_old: false }),
            Ok(Err(error)) => error,
            Err(_) => return Err(NoLine::Trouble("The server doesn't respond".into())),
        };
        if error.is_authorization_required() || error.auth_challenge().is_some() {
            return Err(NoLine::SignIn(error.auth_challenge().map(str::to_owned)));
        }
        if !way.is_old
            && let Some(line) = Self::connect_old(reach, &address, old).await?
        {
            return Ok(line);
        }
        tracing::info!("No connection to a server: {error}");
        Err(NoLine::Trouble(why(&error)))
    }

    async fn connect_old(reach: &Reach, address: &Url, along: Along) -> Result<Option<Self>, NoLine> {
        let Some(transport) = old::connect(reach, address, along).await else { return Ok(None) };
        let mode = ClientLifecycleMode::Initialize;
        let connecting = serve_client_with_lifecycle(Ear::default(), transport, mode);
        match tokio::time::timeout(PATIENCE, connecting).await {
            Ok(Ok(service)) => Ok(Some(Self { service, is_old: true })),
            Ok(Err(error)) => Err(NoLine::Trouble(why(&error))),
            Err(_) => Err(NoLine::Trouble("The server doesn't respond".into())),
        }
    }

    pub fn peer(&self) -> &Peer<RoleClient> {
        self.service.peer()
    }

    pub fn server(&self) -> Option<Arc<ServerPeerInfo>> {
        self.service.peer_info()
    }

    pub fn ear(&self) -> &Ear {
        self.service.service()
    }

    pub fn is_closed(&self) -> bool {
        self.service.is_closed() || self.service.is_transport_closed()
    }

    /// Whether the server has said that it has other tools now, since the last time somebody asked.
    pub fn has_other_tools(&self) -> bool {
        self.ear().0.tools_changed.swap(false, Ordering::Relaxed)
    }
}

fn headers(way: &Way) -> Result<HashMap<HeaderName, HeaderValue>, String> {
    let one = |(name, value): (&String, &String)| {
        let name = HeaderName::try_from(name.as_str()).map_err(|_| format!("“{name}” can't be used as a header"))?;
        let mut value = HeaderValue::try_from(value.trim())
            .map_err(|_| "A key contains characters that can't be sent. Copy it again".to_owned())?;
        value.set_sensitive(true);
        Ok((name, value))
    };
    // The connection says these itself.
    let is_ours = |name: &str| {
        ["accept", "content-type", "mcp-session-id", "mcp-protocol-version", "last-event-id", "host"]
            .iter()
            .any(|ours| name.eq_ignore_ascii_case(ours))
    };
    way.headers.iter().filter(|(name, _)| !is_ours(name)).map(one).collect()
}

/// More of what a server says is of no use to anybody.
const LONGEST_SAID: usize = 600;

fn why(error: &ClientInitializeError) -> Trouble {
    let error = match error {
        ClientInitializeError::LegacyFallbackFailed { fallback, .. } => fallback,
        other => other,
    };
    if let ClientInitializeError::TransportError { error, .. } = error {
        let mut cause: &(dyn std::error::Error + 'static) = error.error.as_ref();
        // The last cause says the most.
        while let Some(next) = cause.source() {
            cause = next;
        }
        return unreachable(&cause.to_string());
    }
    Trouble { said: said(&error.to_string()), ..Trouble::from("The server doesn't respond like an MCP server") }
}

fn said(text: &str) -> Option<String> {
    let text = text.trim_start_matches("unexpected server response: ").trim_end_matches([':', ' ']);
    (!text.is_empty()).then(|| text.chars().take(LONGEST_SAID).collect())
}

/// Many servers answer with a whole page or with something for programs, which nobody can read who just wants to know why.
fn unreachable(cause: &str) -> Trouble {
    let status = cause.split_once("HTTP ").and_then(|(_, rest)| rest.get(..3)?.parse::<u16>().ok());
    let why = match status {
        None => "The server can't be reached".to_owned(),
        Some(status @ (404 | 405 | 410)) => format!("There's no MCP server at this address (error {status})"),
        Some(403) => "The server doesn't allow access (error 403)".into(),
        Some(429) => "The server is getting too many requests right now (error 429)".into(),
        Some(status @ 500..) => format!("The server has a problem of its own right now (error {status})"),
        Some(status) => format!("The server answered with an error ({status})"),
    };
    Trouble { why, said: said(cause) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_in_words_for_people() {
        let not_found = unreachable(r#"unexpected server response: HTTP 404 Not Found: {"code":"not_found"}"#);
        assert_eq!(not_found.why, "There's no MCP server at this address (error 404)");
        assert_eq!(not_found.said.unwrap(), r#"HTTP 404 Not Found: {"code":"not_found"}"#);
        let busy = unreachable("HTTP 503 Service Unavailable: ");
        assert!(busy.why.ends_with("right now (error 503)"));
        assert_eq!(busy.said.as_deref(), Some("HTTP 503 Service Unavailable"));
        let refused = unreachable("tcp connect error: Connection refused (os error 111)");
        assert_eq!(refused.why, "The server can't be reached");
        assert!(refused.said.unwrap().contains("refused"));
    }
}
