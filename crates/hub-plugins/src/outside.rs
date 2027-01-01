//! The way out for plugins, which leads only where somebody has allowed it to lead.
//!
//! - An address that a person entered in the settings may be anywhere, also at home: that is what they want.
//! - What the program itself names (`reaches`) has to be on the public internet, and the owner sees it before the plugin
//!   is added. So a program cannot look around in the network at home.
//!
//! The program never sees a password or a key. It gets a mark in the place of each, and only here, on the way out, the
//! mark becomes the secret. What a program writes down or complains about can therefore not contain one.

use std::{collections::BTreeMap, io, sync::Arc, time::Duration};

use data_encoding::BASE64URL_NOPAD;
use futures::{SinkExt, StreamExt};
use hub_internet::{check_public, find_public, only_public_internet, read};
use reqwest::{
    Client, Method,
    header::{HeaderMap, HeaderName, HeaderValue, LOCATION, SET_COOKIE},
};
use rustls::pki_types::ServerName;
use rustls_platform_verifier::BuilderVerifierExt;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    time::{Instant, timeout, timeout_at},
};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

const LARGEST: usize = 32 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(20);
const LONGEST: Duration = Duration::from_secs(120);
/// A line that says nothing gets a question this often, and is taken for dead when there is no answer to two.
const ASK_EVERY: Duration = Duration::from_secs(25);

/// Why something did not work, in words for people.
pub type Result<T> = std::result::Result<T, String>;

/// Passwords and keys by the names of their settings.
#[derive(Clone, Default)]
pub struct Secrets(BTreeMap<String, Zeroizing<String>>);

impl Secrets {
    pub fn put(&mut self, name: &str, secret: Zeroizing<String>) {
        self.0.insert(name.into(), secret);
    }

    pub fn remove(&mut self, name: &str) {
        self.0.remove(name);
    }

    pub fn all(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(name, secret)| (name.as_str(), secret.as_str()))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// What the program gets instead.
    pub fn mark(name: &str) -> String {
        format!("‹secret {name}›")
    }

    fn fill(&self, text: &str) -> String {
        if !text.contains("‹secret ") {
            return text.into();
        }
        self.0.iter().fold(text.into(), |text, (name, secret)| text.replace(&Self::mark(name), secret))
    }

    fn fill_all(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.fill(text),
            Value::Array(all) => all.iter_mut().for_each(|inside| self.fill_all(inside)),
            Value::Object(all) => all.values_mut().for_each(|inside| self.fill_all(inside)),
            _ => {}
        }
    }

    /// Puts the marks back, in case the other side repeats a secret in what it says. A short one could be any word.
    pub fn hide(&self, text: &str) -> String {
        let known = self.0.iter().filter(|(_, secret)| secret.len() >= 8);
        known.fold(text.into(), |text, (name, secret)| text.replace(secret.as_str(), &Self::mark(name)))
    }
}

/// Connections that all plugins share. Cheap to clone.
#[derive(Clone)]
pub struct Clients {
    anywhere: Client,
    public: Client,
    tls: Arc<rustls::ClientConfig>,
    /// Only ever false in tests, which run the services of others on the same computer.
    only_public: bool,
    instead: Arc<BTreeMap<String, Url>>,
}

impl Clients {
    /// `instead` has other addresses for some services, which tests need.
    pub fn new(only_public: bool, instead: BTreeMap<String, Url>) -> anyhow::Result<Self> {
        let client = || {
            Client::builder()
                .user_agent("PrivateHomeHub")
                .connect_timeout(Duration::from_secs(10))
                // Every step is checked like the first one, see below.
                .redirect(reqwest::redirect::Policy::none())
                .referer(false)
        };
        let public = if only_public { only_public_internet(client()) } else { client() };
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_platform_verifier()?
            .with_no_client_auth();
        // The system knows no proxy for what is at home.
        let anywhere = client().no_proxy().build()?;
        Ok(Self { anywhere, public: public.build()?, tls: Arc::new(tls), only_public, instead: Arc::new(instead) })
    }
}

/// Where one plugin may go.
#[derive(Clone)]
pub struct Doors {
    clients: Clients,
    /// What somebody entered. The first is the one that paths belong to.
    entered: Vec<Url>,
    reaches: Vec<Host>,
}

/// A service that a program names: `api.example.com`, or `*.example.com` for all of them there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    name: String,
    port: Option<u16>,
    all: bool,
}

impl Host {
    pub fn read(text: &str, only_public: bool) -> Result<Self> {
        let wrong =
            || Err(format!("“{text}” is not the name of a service. Write it like api.example.com or *.example.com"));
        let (all, rest) = match text.trim().strip_prefix("*.") {
            Some(rest) => (true, rest),
            None => (false, text.trim()),
        };
        let Ok(url) = Url::parse(&format!("https://{rest}")) else { return wrong() };
        let name = url.host_str().unwrap_or_default().to_owned();
        let is_only_a_name = url.path() == "/" && url.query().is_none() && url.username().is_empty();
        if !is_only_a_name || !name.contains('.') || rest.contains('/') {
            return wrong();
        }
        if only_public && (check_public(&url).is_err() || url.port().is_some() || name.ends_with(".local")) {
            return Err(format!(
                "{text} is not on the public internet. Let people enter the address of a device at home in a setting of \
                 the kind address"
            ));
        }
        Ok(Self { name, port: url.port(), all })
    }

    fn leads_to(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        let below = || host.strip_suffix(self.name.as_str()).is_some_and(|rest| rest.ends_with('.'));
        self.port == url.port() && (host == self.name || self.all && below())
    }
}

/// Makes a whole address out of what people type, such as `192.168.1.20:8123`.
pub fn address(typed: &str) -> Result<Url> {
    let typed = typed.trim().trim_end_matches('/');
    let wrong = || format!("“{typed}” is not an address. It looks like 192.168.1.20:8123 or https://example.com");
    let whole = if typed.contains("://") {
        typed.to_owned()
    } else {
        let host = typed.split(['/', ':']).next().unwrap_or_default();
        let at_home = typed.contains(':') || !host.contains('.') || host.ends_with(".local") || is_number(host);
        format!("{}://{typed}", if at_home { "http" } else { "https" })
    };
    let url = Url::parse(&whole).map_err(|_| wrong())?;
    let fits = matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|host| !host.is_empty());
    if typed.is_empty() || !fits || !url.username().is_empty() || typed.contains(char::is_whitespace) {
        return Err(wrong());
    }
    Ok(url)
}

fn is_number(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Anywhere,
    Public,
}

/// How to call it when it does not answer. The rest of an address says nothing to people, and could be a secret.
fn name(url: &Url) -> String {
    let port = url.port().map(|port| format!(":{port}")).unwrap_or_default();
    format!("{}{port}", url.host_str().unwrap_or("The other side"))
}

impl Doors {
    pub fn new(clients: Clients, entered: Vec<Url>, reaches: Vec<Host>) -> Self {
        Self { clients, entered, reaches }
    }

    /// The whole address behind what a program asked for, and the way there.
    fn find(&self, address: &str) -> Result<(Url, Way)> {
        let base = || match (self.entered.first(), self.reaches.first()) {
            (Some(entered), _) => Ok(entered.as_str().trim_end_matches('/').to_owned()),
            (None, Some(host)) => Ok(format!("https://{}", host.name)),
            (None, None) => Err("The plugin does not say what it talks to".to_owned()),
        };
        let whole = if address.starts_with('/') { base()? + address } else { address.to_owned() };
        let mut url = Url::parse(&whole).map_err(|_| "The plugin wants to open something that is not an address")?;
        if let Some(same) = match url.scheme() {
            "ws" => Some("http"),
            "wss" => Some("https"),
            _ => None,
        } {
            // The two belong to different families for this crate, which does not change one into the other.
            let rest = url.as_str().split_once("://").map(|(_, rest)| rest.to_owned()).unwrap_or_default();
            url = Url::parse(&format!("{same}://{rest}")).map_err(|error| error.to_string())?;
        }
        if self.entered.iter().any(|entered| entered.origin() == url.origin()) {
            return Ok((url, Way::Anywhere));
        }
        if self.reaches.iter().any(|host| host.leads_to(&url)) {
            if self.clients.only_public && url.scheme() != "https" {
                return Err(format!("{} may only be opened with https", name(&url)));
            }
            if self.clients.only_public {
                check_public(&url).map_err(|error| error.to_string())?;
            }
            if let Some(instead) = url.host_str().and_then(|host| self.clients.instead.get(host)) {
                let path = url.as_str().split_once("://").and_then(|(_, rest)| rest.split_once('/'));
                let path = path.map(|(_, path)| path.to_owned()).unwrap_or_default();
                return Ok((instead.join(&format!("/{path}")).map_err(|error| error.to_string())?, Way::Anywhere));
            }
            return Ok((url, Way::Public));
        }
        Err(format!("The plugin may not talk to {}. It has to say so in reaches", name(&url)))
    }

    pub async fn request(&self, asked: Asked, secrets: &Secrets) -> Result<Value> {
        let method: Method = asked.method.to_uppercase().parse().map_err(|_| "There is no such method")?;
        let mut address = asked.address;
        let headers = headers(&asked.headers, secrets)?;
        let patience = asked.seconds.map_or(PATIENCE, |s| Duration::from_secs_f64(s.clamp(1., LONGEST.as_secs_f64())));
        let until = Instant::now() + patience;
        for _ in 0..6 {
            let (mut url, way) = self.find(&secrets.fill(&address))?;
            let name = name(&url);
            for (key, value) in &asked.query {
                let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                url.query_pairs_mut().append_pair(key, &secrets.fill(&text));
            }
            let client = if way == Way::Anywhere { &self.clients.anywhere } else { &self.clients.public };
            let mut sent = client.request(method.clone(), url.clone()).headers(headers.clone());
            if let Some((user, password)) = &asked.user {
                sent = sent.basic_auth(secrets.fill(user), Some(secrets.fill(password)));
            }
            if let Some(mut value) = asked.json.clone() {
                secrets.fill_all(&mut value);
                sent = sent.json(&value);
            } else if let Some(form) = &asked.form {
                let mut body = url::form_urlencoded::Serializer::new(String::new());
                for (key, value) in form {
                    let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                    body.append_pair(key, &secrets.fill(&text));
                }
                sent = sent.header("content-type", "application/x-www-form-urlencoded").body(body.finish());
            } else if let Some(body) = &asked.body {
                sent = sent.body(secrets.fill(body));
            }
            let silent = || format!("{name} isn't responding");
            let answer = timeout_at(until, sent.send()).await.map_err(|_| silent())?;
            let answer = answer.map_err(|error| why(&name, &error))?;
            let status = answer.status();
            let next = answer.headers().get(LOCATION).filter(|_| status.is_redirection());
            let next = next.and_then(|to| to.to_str().ok()).map(|to| url.join(to).map_err(|_| silent())).transpose()?;
            if let Some(next) = next.as_ref().filter(|_| !asked.one_step && method == Method::GET) {
                address = next.as_str().into();
                continue;
            }
            let cookies = answer.headers().get_all(SET_COOKIE).iter();
            let cookies: Vec<String> = cookies.filter_map(|cookie| Some(cookie.to_str().ok()?.into())).collect();
            let said: Map<String, Value> = answer
                .headers()
                .iter()
                .filter_map(|(name, value)| Some((name.as_str().into(), value.to_str().ok()?.into())))
                .collect();
            let body = timeout_at(until, read(answer, LARGEST)).await.map_err(|_| silent())?;
            let body = body.map_err(|error| error.to_string())?;
            return Ok(json!({
                "status": status.as_u16(),
                "headers": said,
                "text": String::from_utf8_lossy(&body),
                "address": url.as_str(),
                "next": next.map(String::from),
                "cookies": cookies,
            }));
        }
        Err("It redirects too many times".into())
    }

    pub async fn connect(&self, address: &str, headers: &Map<String, Value>, secrets: &Secrets) -> Result<Line> {
        let (url, way) = self.find(&secrets.fill(address))?;
        let name = name(&url);
        let open = async {
            let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_owned();
            let port = url.port_or_known_default().unwrap_or(80);
            let stream = match way {
                Way::Public if self.clients.only_public => {
                    TcpStream::connect(&*find_public(&host, port).await?).await?
                }
                _ => TcpStream::connect((host.as_str(), port)).await?,
            };
            stream.set_nodelay(true)?;
            let is_secure = url.scheme() == "https";
            let stream: Box<dyn Both> = if is_secure {
                let server = ServerName::try_from(host).map_err(io::Error::other)?;
                Box::new(TlsConnector::from(self.clients.tls.clone()).connect(server, stream).await?)
            } else {
                Box::new(stream)
            };
            let rest = url.as_str().split_once("://").map(|(_, rest)| rest).unwrap_or_default();
            let mut request = format!("{}://{rest}", if is_secure { "wss" } else { "ws" })
                .into_client_request()
                .map_err(io::Error::other)?;
            request.headers_mut().extend(self::headers(headers, secrets).map_err(io::Error::other)?);
            let config = WebSocketConfig::default().max_message_size(Some(LARGEST)).max_frame_size(Some(LARGEST));
            let (stream, _) =
                client_async_with_config(request, stream, Some(config)).await.map_err(io::Error::other)?;
            io::Result::Ok(stream)
        };
        match timeout(PATIENCE, open).await {
            Ok(Ok(stream)) => Ok(Line { name, stream, heard: Instant::now(), asked: false }),
            Ok(Err(error)) => {
                tracing::debug!("{name} does not let a plugin connect: {error}");
                Err(format!("{name} sent an invalid response"))
            }
            Err(_) => Err(format!("{name} isn't responding")),
        }
    }
}

fn why(name: &str, error: &reqwest::Error) -> String {
    let causes = std::iter::successors(std::error::Error::source(error), |error| error.source());
    let cause = causes.last().map(ToString::to_string).unwrap_or_default();
    tracing::debug!("{name} did not answer a plugin: {cause}");
    let small = cause.to_lowercase();
    if small.contains("certificate") {
        return format!("{name} can't be trusted, because its certificate is invalid");
    }
    if small.contains("refused") {
        return format!("There is nothing at {name}, or it isn't running");
    }
    if small.contains("dns") || small.contains("lookup") || small.contains("not known") {
        return format!("{name} can't be found");
    }
    format!("{name} isn't responding")
}

fn headers(given: &Map<String, Value>, secrets: &Secrets) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    for (name, value) in given {
        let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        let value = HeaderValue::from_str(&secrets.fill(&text));
        let (Ok(name), Ok(mut value)) = (name.parse::<HeaderName>(), value) else {
            return Err(format!("The header {name} contains something that is not allowed there"));
        };
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    Ok(headers)
}

#[derive(Deserialize)]
pub struct Asked {
    pub address: String,
    pub method: String,
    #[serde(default)]
    pub headers: Map<String, Value>,
    #[serde(default)]
    pub query: Map<String, Value>,
    #[serde(default)]
    pub json: Option<Value>,
    #[serde(default)]
    pub form: Option<Map<String, Value>>,
    #[serde(default)]
    pub body: Option<String>,
    /// For services that ask for a name and a password.
    #[serde(default)]
    pub user: Option<(String, String)>,
    #[serde(default)]
    pub seconds: Option<f64>,
    /// Says where it goes on instead of going there.
    #[serde(default)]
    pub one_step: bool,
}

/// What an app shows first, and what it proves later that it was the one who asked (RFC 7636).
pub fn proof() -> Value {
    let verifier = [Uuid::new_v4(), Uuid::new_v4()].map(|random| random.simple().to_string()).concat();
    let challenge = BASE64URL_NOPAD.encode(&Sha256::digest(&verifier));
    json!({ "verifier": verifier, "challenge": challenge })
}

trait Both: AsyncRead + AsyncWrite + Unpin + Send {}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Both for S {}

/// A connection that stays open, on which both sides speak when they want.
pub struct Line {
    name: String,
    stream: WebSocketStream<Box<dyn Both>>,
    heard: Instant,
    asked: bool,
}

impl Line {
    fn lost(&self) -> String {
        format!("The connection to {} was lost", self.name)
    }

    pub async fn send(&mut self, said: Said, secrets: &Secrets) -> Result<()> {
        let text = match said {
            Said { json: Some(mut value), .. } => {
                secrets.fill_all(&mut value);
                value.to_string()
            }
            Said { text, .. } => secrets.fill(&text.unwrap_or_default()),
        };
        let sent = timeout(PATIENCE, self.stream.send(Message::text(text))).await;
        sent.map_err(|_| self.lost())?.map_err(|_| self.lost())
    }

    /// The next message, or `None` when there was none for so long.
    pub async fn receive(&mut self, wait: Duration) -> Result<Option<String>> {
        let until = Instant::now() + wait;
        loop {
            let quiet = self.heard + if self.asked { ASK_EVERY * 2 } else { ASK_EVERY };
            let next = match timeout_at(until.min(quiet), self.stream.next()).await {
                Ok(next) => next,
                Err(_) if Instant::now() >= until => return Ok(None),
                Err(_) if self.asked => return Err(self.lost()),
                Err(_) => {
                    self.asked = true;
                    self.stream.send(Message::Ping(Default::default())).await.map_err(|_| self.lost())?;
                    continue;
                }
            };
            (self.heard, self.asked) = (Instant::now(), false);
            match next {
                Some(Ok(Message::Text(text))) => return Ok(Some(text.as_str().into())),
                Some(Ok(Message::Binary(bytes))) => return Ok(Some(String::from_utf8_lossy(&bytes).into())),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(self.lost()),
                Some(Ok(_)) => {}
            }
        }
    }

    pub async fn close(mut self) {
        let _ = timeout(Duration::from_secs(2), self.stream.close(None)).await;
    }
}

#[derive(Deserialize)]
pub struct Said {
    #[serde(default)]
    pub json: Option<Value>,
    #[serde(default)]
    pub text: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doors(entered: &[&str], reaches: &[&str]) -> Doors {
        let hosts = reaches.iter().map(|text| Host::read(text, true).unwrap()).collect();
        Doors::new(
            Clients::new(true, BTreeMap::new()).unwrap(),
            entered.iter().map(|text| address(text).unwrap()).collect(),
            hosts,
        )
    }

    #[test]
    fn people_type_addresses_in_many_ways() {
        let read = |text| address(text).map(String::from);
        assert_eq!(read(" 192.168.1.20:8123/ ").unwrap(), "http://192.168.1.20:8123/");
        assert_eq!(read("homeassistant.local:8123").unwrap(), "http://homeassistant.local:8123/");
        assert_eq!(read("bridge").unwrap(), "http://bridge/");
        assert_eq!(read("ha.example.com").unwrap(), "https://ha.example.com/");
        assert_eq!(read("https://example.com/house/").unwrap(), "https://example.com/house");
        for wrong in ["", "   ", "file:///etc/passwd", "http://a b", "http://bob:123@example.com"] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_program_only_gets_where_it_may() {
        let doors = doors(&["192.168.1.20:8123"], &["api.example.com", "*.example.org"]);
        let leads = |to: &str| doors.find(to).map(|(url, _)| url.to_string());
        assert_eq!(leads("/api/states").unwrap(), "http://192.168.1.20:8123/api/states");
        assert_eq!(leads("ws://192.168.1.20:8123/api/websocket").unwrap(), "http://192.168.1.20:8123/api/websocket");
        assert!(leads("https://api.example.com/v1").is_ok() && leads("https://a.b.example.org/").is_ok());
        for wrong in [
            // Another port is another program.
            "http://192.168.1.20/",
            "http://192.168.1.1/",
            "http://api.example.com/",
            "https://api.example.com:8443/",
            "https://notexample.org/",
            "https://example.com/",
            "https://api.example.com@evil.example/",
        ] {
            assert!(leads(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_program_cannot_name_something_at_home() {
        for wrong in ["192.168.1.1", "localhost", "router.local", "example.com/x", "*", "10.0.0.1:80", "a@b.example"] {
            assert!(Host::read(wrong, true).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_program_never_sees_a_secret() {
        let mut secrets = Secrets::default();
        secrets.put("token", Zeroizing::new("abc-12345".into()));
        let mark = Secrets::mark("token");
        let mut value = json!({ "auth": [format!("Bearer {mark}")] });
        secrets.fill_all(&mut value);
        assert_eq!(value, json!({ "auth": ["Bearer abc-12345"] }));
        assert_eq!(secrets.hide("invalid token abc-12345"), format!("invalid token {mark}"));
        // What somebody else names stays as it is.
        assert_eq!(secrets.fill("‹secret other›"), "‹secret other›");
    }
}
