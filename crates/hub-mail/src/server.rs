//! The servers that have mail and those that send it: finding them, getting in, and handing something over to be sent.

use std::{io, sync::Arc, time::Duration};

use async_imap::{Authenticator, Client, Session};
use hub_accounts::Proof;
use hub_internet::Internet;
use mail_send::{Credentials, SmtpClient, smtp::message::Message};
use rustls::pki_types::ServerName;
use rustls_platform_verifier::BuilderVerifierExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::TlsConnector;

/// How long a server may take to say anything.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// What went wrong with a server, in words for people.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Trouble {
    /// Only the person can change that, by signing in again.
    #[error("{0}")]
    SignIn(String),
    /// It may work later.
    #[error("{0}")]
    Later(String),
}

impl From<async_imap::error::Error> for Trouble {
    fn from(error: async_imap::error::Error) -> Self {
        tracing::debug!("A mail server has a problem: {error}");
        Self::Later(match error {
            async_imap::error::Error::No(why) | async_imap::error::Error::Bad(why) => {
                format!("The server responded: {}", readable(&why))
            }
            _ => "The connection to the service was lost".into(),
        })
    }
}

impl From<hub_accounts::Error> for Trouble {
    fn from(error: hub_accounts::Error) -> Self {
        match error {
            hub_accounts::Error::SignIn(why) => Self::SignIn(why),
            other => Self::Later(other.to_string()),
        }
    }
}

impl From<tokio::time::error::Elapsed> for Trouble {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Self::Later("The server isn't responding".into())
    }
}

/// What a server says, without the codes around it.
fn readable(said: &str) -> String {
    let said = said.split("info: Some(\"").last().unwrap_or(said);
    let said = said.split("\")").next().unwrap_or(said).replace("\\\"", "\"");
    let said = match said.trim().strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        Some((_, rest)) if !rest.trim().is_empty() => rest.trim().to_owned(),
        _ => said.trim().to_owned(),
    };
    said.chars().take(200).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub host: String,
    pub port: u16,
}

impl Server {
    /// Reads `mail.example.com:993`, with the usual port if there is none in it.
    pub fn read(text: &str, usual: u16) -> Option<Self> {
        let text = text.trim().split("://").last()?.trim_end_matches('/');
        let (host, port) = match text.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (text, usual),
        };
        let is_name = !host.is_empty() && host.chars().all(|c| c.is_alphanumeric() || ['.', '-'].contains(&c));
        is_name.then(|| Self { host: host.to_lowercase(), port })
    }
}

/// Where the mail of an account is, and who sends it. Kept with the account in the safe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Servers {
    pub has: Server,
    pub sends: Server,
    /// If it is not the email address.
    #[serde(default)]
    pub login: Option<String>,
}

pub const IMAP_PORT: u16 = 993;
pub const SMTP_PORT: u16 = 465;

/// What an email address leads to.
#[derive(Debug, Clone)]
pub enum Leads {
    To(Servers),
    /// Its mail is with a service the hub knows, by the id of that one.
    ToService(&'static str),
}

/// Finds the servers for the mail of a domain, the way Thunderbird does. Nobody hears more than the domain.
pub async fn find(internet: &Internet, domain: &str) -> Option<Leads> {
    let ask = async |address: String| -> Option<String> {
        let look = async {
            let answer = internet.get(&address, Default::default()).await.ok()?;
            let is_good = answer.status().is_success();
            let body = hub_internet::read(answer, 256 * 1024).await.ok().filter(|_| is_good)?;
            String::from_utf8(body).ok()
        };
        tokio::time::timeout(Duration::from_secs(8), look).await.ok().flatten()
    };
    let told = async |address: String| ask(address).await.and_then(|text| read_settings(&text));
    let (own, known, post) = tokio::join!(
        told(format!("https://autoconfig.{domain}/mail/config-v1.1.xml")),
        told(format!("https://autoconfig.thunderbird.net/v1.1/{domain}")),
        ask(format!("https://dns.google/resolve?type=MX&name={domain}")),
    );
    if let Some(servers) = own.or(known) {
        return Some(Leads::To(servers));
    }
    // Many people have a name of their own at one of the large services. Who takes their mail in says so.
    let post: Value = serde_json::from_str(&post?).ok()?;
    let post = post["Answer"].as_array()?.iter().filter_map(|answer| answer["data"].as_str()?.split(' ').nth(1));
    let post: Vec<String> = post.map(|name| name.trim_end_matches('.').to_lowercase()).collect();
    let is_with = |ending: &str| post.iter().any(|name| name.ends_with(ending));
    if is_with(".google.com") || is_with(".googlemail.com") {
        return Some(Leads::ToService("google"));
    }
    if is_with(".outlook.com") {
        return Some(Leads::ToService("microsoft"));
    }
    if is_with(".icloud.com") {
        return Some(Leads::ToService("icloud"));
    }
    let owner = post.first()?.split_once('.')?.1.to_owned();
    told(format!("https://autoconfig.thunderbird.net/v1.1/{owner}")).await.map(Leads::To)
}

/// The settings that services publish for mail programs.
fn read_settings(text: &str) -> Option<Servers> {
    let document = roxmltree::Document::parse(text).ok()?;
    let server = |name: &str, kind: &str| {
        document.descendants().find_map(|node| {
            let is_one = node.has_tag_name(name) && node.attribute("type") == Some(kind);
            let part = |name: &str| node.children().find(|child| child.has_tag_name(name))?.text().map(str::trim);
            // Never without encryption.
            (is_one && matches!(part("socketType"), Some("SSL" | "STARTTLS"))).then_some(())?;
            let is_whole = kind == "smtp" || part("socketType") == Some("SSL");
            let server = Server::read(part("hostname")?, 0).filter(|_| is_whole)?;
            Some((
                Server { port: part("port")?.parse().ok()?, ..server },
                part("username").unwrap_or_default().to_owned(),
            ))
        })
    };
    let ((has, login), (sends, _)) = (server("incomingServer", "imap")?, server("outgoingServer", "smtp")?);
    Some(Servers { has, sends, login: (login == "%EMAILLOCALPART%").then_some(login) })
}

pub trait Wire: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug> Wire for T {}

pub type Line = Box<dyn Wire>;
pub type Mailroom = Session<Line>;

/// Opens connections to mail servers.
#[derive(Clone)]
pub struct Lines {
    tls: TlsConnector,
    /// Only ever false in tests, whose servers are on the same computer and have no certificates.
    only_public: bool,
}

impl Lines {
    pub fn new(only_public: bool) -> anyhow::Result<Self> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_platform_verifier()?
            .with_no_client_auth();
        Ok(Self { tls: TlsConnector::from(Arc::new(config)), only_public })
    }

    async fn dial(&self, server: &Server) -> Result<TcpStream, Trouble> {
        let cannot = |error: io::Error| {
            tracing::debug!("{} cannot be reached: {error}", server.host);
            Trouble::Later(format!("{} can't be reached right now", server.host))
        };
        let dial = async {
            let addresses = match self.only_public {
                true => hub_internet::find_public(&server.host, server.port).await?,
                false => tokio::net::lookup_host((server.host.as_str(), server.port)).await?.collect(),
            };
            TcpStream::connect(&*addresses).await
        };
        let stream = tokio::time::timeout(Duration::from_secs(20), dial).await?.map_err(cannot)?;
        let _ = stream.set_nodelay(true);
        Ok(stream)
    }

    /// Tries the names that most services use.
    pub async fn guess(&self, domain: &str) -> Option<Servers> {
        let first = async |names: [&str; 2], port: u16| {
            for name in names {
                let server = Server { host: format!("{name}.{domain}"), port };
                let reach = async { self.seal(&server, Box::new(self.dial(&server).await?)).await };
                if tokio::time::timeout(Duration::from_secs(6), reach).await.is_ok_and(|line| line.is_ok()) {
                    return Some(server);
                }
            }
            None
        };
        let (has, sends) = tokio::join!(first(["imap", "mail"], IMAP_PORT), first(["smtp", "mail"], SMTP_PORT));
        Some(Servers { has: has?, sends: sends?, login: None })
    }

    async fn seal(&self, server: &Server, line: Line) -> Result<Line, Trouble> {
        let wrong = |error: &dyn std::fmt::Display| {
            tracing::info!("{} does not prove who it is: {error}", server.host);
            Trouble::Later(format!("The identity of {} couldn't be verified, so the hub didn't sign in", server.host))
        };
        let name = ServerName::try_from(server.host.clone()).map_err(|error| wrong(&error))?;
        let sealed = tokio::time::timeout(PATIENCE, self.tls.connect(name, line)).await?;
        Ok(Box::new(sealed.map_err(|error| wrong(&error))?))
    }

    /// Goes to where the mail is.
    pub async fn enter(&self, servers: &Servers, address: &str, proof: &Proof) -> Result<Mailroom, Trouble> {
        let first = servers.login_for(address);
        match self.enter_as(&servers.has, &first, proof).await {
            // Apple knows some people only by the first half of their address.
            Err(Trouble::SignIn(_)) if servers.has.host.ends_with(".me.com") && first.contains('@') => {
                self.enter_as(&servers.has, first.split('@').next().unwrap_or_default(), proof).await
            }
            other => other,
        }
    }

    async fn enter_as(&self, server: &Server, login: &str, proof: &Proof) -> Result<Mailroom, Trouble> {
        let line: Line = Box::new(self.dial(server).await?);
        let line = if self.only_public { self.seal(server, line).await? } else { line };
        let mut client = Client::new(line);
        let enter = async {
            let greeting = client.read_response().await.map_err(async_imap::error::Error::from)?;
            greeting.ok_or(async_imap::error::Error::ConnectionLost)?;
            match proof {
                Proof::Password(password) => client.login(login, password.as_str()).await.map_err(|(error, _)| error),
                Proof::Token(token) => {
                    let proof =
                        Bearer { said: Some(format!("user={login}\x01auth=Bearer {}\x01\x01", token.as_str())) };
                    client.authenticate("XOAUTH2", proof).await.map_err(|(error, _)| error)
                }
            }
        };
        tokio::time::timeout(PATIENCE, enter).await?.map_err(|error| match error {
            async_imap::error::Error::No(why) | async_imap::error::Error::Bad(why) => {
                tracing::info!("{} does not let the hub in: {}", server.host, readable(&why));
                Trouble::SignIn(match why.to_lowercase().contains("application-specific") {
                    true => "This account needs an app password instead of the usual password".into(),
                    false => "The username or password is incorrect".into(),
                })
            }
            other => other.into(),
        })
    }

    /// Gives a mail to the server that sends it.
    pub async fn send(
        &self,
        servers: &Servers,
        from: &str,
        to: &[String],
        proof: &Proof,
        mail: &[u8],
    ) -> Result<(), Trouble> {
        let server = &servers.sends;
        let line: Line = Box::new(self.dial(server).await?);
        // From the first byte on this port, and after a word on all others.
        let is_sealed = self.only_public && server.port == SMTP_PORT;
        let line = if is_sealed { self.seal(server, line).await? } else { line };
        // A large mail over a slow line takes its time.
        let patience = Duration::from_secs(10 * 60);
        let mut client = SmtpClient { stream: line, timeout: PATIENCE };
        // The name of this computer is nobody's business.
        const ME: &str = "[127.0.0.1]";
        let give = async {
            let greeting = client.read().await?;
            if !greeting.is_positive_completion() {
                return Err(mail_send::Error::UnexpectedReply(greeting));
            }
            let mut can = client.ehlo(ME).await?;
            if self.only_public && !is_sealed {
                let answer = client.cmd(b"STARTTLS\r\n").await?;
                if !answer.is_positive_completion() {
                    return Err(mail_send::Error::MissingStartTls);
                }
                let line = self
                    .seal(server, client.stream)
                    .await
                    .map_err(|error| mail_send::Error::Io(io::Error::other(error.to_string())))?;
                client = SmtpClient { stream: line, timeout: PATIENCE };
                can = client.ehlo(ME).await?;
            }
            let login = servers.login_for(from);
            let proof = match proof {
                Proof::Password(password) => Credentials::new(login, password.to_string()),
                Proof::Token(token) => Credentials::new_xoauth2(login, token.to_string()),
            };
            client.authenticate(&proof, &can).await?;
            client.timeout = patience;
            client.send(Message::new(from, to.iter().map(String::as_str).collect::<Vec<_>>(), mail)).await?;
            let _ = client.quit().await;
            Ok(())
        };
        tokio::time::timeout(patience, give).await?.map_err(|error| {
            tracing::info!("{} does not take a mail: {error}", server.host);
            use mail_send::Error::*;
            match error {
                AuthenticationFailed(answer) => {
                    let why = answer.message;
                    // Outlook does this to new accounts.
                    Trouble::SignIn(match why.contains("SmtpClientAuthentication is disabled") {
                        true => "Outlook doesn't allow other apps to send mail from this account yet".into(),
                        false => "The provider doesn't allow the hub to send mail from this account".into(),
                    })
                }
                UnexpectedReply(answer) => {
                    Trouble::Later(format!("The server responded: {}", readable(&answer.message)))
                }
                _ => Trouble::Later("The connection to the service was lost".into()),
            }
        })
    }
}

impl Servers {
    fn login_for(&self, address: &str) -> String {
        match self.login.as_deref() {
            None => address.to_owned(),
            Some("%EMAILLOCALPART%") => address.split('@').next().unwrap_or_default().to_owned(),
            Some(login) => login.to_owned(),
        }
    }
}

/// Signs in with a key instead of a password. After a refusal the server says why, and wants an empty answer.
struct Bearer {
    said: Option<String>,
}

impl Authenticator for Bearer {
    type Response = String;

    fn process(&mut self, _: &[u8]) -> String {
        self.said.take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_of_a_service() {
        let settings = r#"<?xml version="1.0"?><clientConfig version="1.1"><emailProvider id="a.example">
            <incomingServer type="pop3"><hostname>pop.a.example</hostname><port>995</port><socketType>SSL</socketType></incomingServer>
            <incomingServer type="imap"><hostname>imap.a.example</hostname><port>993</port><socketType>SSL</socketType><username>%EMAILLOCALPART%</username></incomingServer>
            <outgoingServer type="smtp"><hostname>smtp.a.example</hostname><port>25</port><socketType>plain</socketType></outgoingServer>
            <outgoingServer type="smtp"><hostname>smtp.a.example</hostname><port>587</port><socketType>STARTTLS</socketType></outgoingServer>
            </emailProvider></clientConfig>"#;
        let servers = read_settings(settings).unwrap();
        assert_eq!((servers.has.port, servers.sends.port), (993, 587));
        assert_eq!(servers.login_for("kim@a.example"), "kim");
    }

    #[test]
    fn servers_as_people_type_them() {
        assert_eq!(
            Server::read(" Mail.Example.com ", 993),
            Some(Server { host: "mail.example.com".into(), port: 993 })
        );
        assert_eq!(Server::read("127.0.0.1:1143", 993).unwrap().port, 1143);
        assert_eq!(Server::read("mail example", 993), None);
    }

    #[test]
    fn what_a_server_says_without_its_codes() {
        let said = r#"code: Some(Alert), info: Some("Too many logins")"#;
        assert_eq!(readable(said), "Too many logins");
        assert_eq!(readable("5.7.1 Not you"), "5.7.1 Not you");
    }
}
