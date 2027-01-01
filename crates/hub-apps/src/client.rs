//! Finds out who an app is. Its id is the address of its description, so the website there vouches for it.

use std::{net::IpAddr, time::Duration};

use futures::StreamExt;
use hub_internet::{check_public, only_public_internet};
use hub_protocol::clean_name;
use hub_web::visitors::Visitors;
use reqwest::{Client as Http, Url, header::ACCEPT, redirect::Policy};
use serde::Deserialize;

const LARGEST: usize = 64 * 1024;

pub struct Clients {
    http: Http,
    only_public: bool,
    /// Anybody who reaches the hub can make it look up an app, but only a few at a time.
    at_once: Visitors,
}

/// An app, as its website describes it.
#[derive(Debug)]
pub struct Client {
    pub name: String,
    pub website: String,
    redirect_uris: Vec<String>,
}

#[derive(Deserialize)]
struct Description {
    client_id: String,
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
    /// Some apps name their favorite above and everything they can do here.
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
    client_secret: Option<serde_json::Value>,
}

impl Clients {
    pub fn new(only_public: bool) -> anyhow::Result<Self> {
        let http = Http::builder()
            .user_agent("PrivateHomeHub")
            .connect_timeout(Duration::from_secs(4))
            // Apps give up after ten seconds.
            .timeout(Duration::from_secs(8))
            .redirect(Policy::none())
            .referer(false);
        let http = if only_public { only_public_internet(http) } else { http };
        Ok(Self { http: http.build()?, only_public, at_once: Visitors::new(16, 2) })
    }

    /// The error is for the person who looks at the page.
    pub async fn find(&self, client_id: &str, place: IpAddr) -> Result<Client, String> {
        let url = self.address(client_id).ok_or(
            "This app doesn't identify itself in a supported way. Its client ID has to be the URL of its metadata. \
             You can connect it with an app password instead, which you create in Private Home Hub.",
        )?;
        let website = url.host_str().unwrap_or_default().to_owned();
        let _visit = self.at_once.enter(place).ok_or("Too many apps are trying to connect. Try again in a moment.")?;
        let text = self.fetch(url).await.map_err(|error| {
            tracing::info!("The description of the app {client_id} cannot be read: {error}");
            format!("The hub couldn't load the details of this app from {website}. Try again in a moment.")
        })?;
        describe(client_id, website, &text)
    }

    fn address(&self, client_id: &str) -> Option<Url> {
        let url = Url::parse(client_id).ok()?;
        let safe = url.scheme() == "https" && check_public(&url).is_ok() || !self.only_public;
        // Anything the parser had to tidy up could look like one address and be another.
        let plain = url.as_str() == client_id && url.username().is_empty() && url.password().is_none();
        (safe && plain && url.path() != "/" && url.fragment().is_none()).then_some(url)
    }

    async fn fetch(&self, url: Url) -> anyhow::Result<String> {
        let response = self.http.get(url).header(ACCEPT, "application/json").send().await?;
        anyhow::ensure!(response.status() == 200, "the website responded with {}", response.status());
        let mut text = Vec::new();
        let mut pieces = response.bytes_stream();
        while let Some(piece) = pieces.next().await {
            text.extend_from_slice(&piece?);
            anyhow::ensure!(text.len() <= LARGEST, "it is too long");
        }
        Ok(String::from_utf8(text)?)
    }
}

fn describe(client_id: &str, website: String, text: &str) -> Result<Client, String> {
    let wrong = || format!("The details of this app from {website} are invalid.");
    let description: Description = serde_json::from_str(text).map_err(|_| wrong())?;
    if description.client_id != client_id || description.client_secret.is_some() {
        return Err(wrong());
    }
    // An app that insists on proving itself with a key or a password must not be let in without.
    let without_proof = description.token_endpoint_auth_method.is_none_or(|method| method == "none")
        || description.token_endpoint_auth_methods_supported.iter().any(|method| method == "none");
    if !without_proof {
        return Err(format!("{website} uses a sign-in method that the hub doesn't support."));
    }
    let name = description.client_name.and_then(|name| clean_name(&name).ok()).unwrap_or_else(|| website.clone());
    Ok(Client { name, website, redirect_uris: description.redirect_uris })
}

impl Client {
    /// Whether the app may be sent there with its authorization code.
    pub fn may_return_to(&self, address: &str) -> bool {
        let Ok(url) = Url::parse(address) else { return false };
        let harmless = match url.scheme() {
            "https" => true,
            "http" => is_this_computer(&url),
            // Would run in our own page, or open a file.
            "javascript" | "data" | "vbscript" | "blob" | "file" | "about" | "view-source" => false,
            _ => true,
        };
        harmless
            && self.redirect_uris.iter().any(|known| {
                // A program on this computer takes whatever port is free (RFC 8252, section 7.3).
                known == address
                    || Url::parse(known).is_ok_and(|mut known| {
                        is_this_computer(&known)
                            && is_this_computer(&url)
                            && known.set_port(url.port()).is_ok()
                            && known == url
                    })
            })
    }
}

/// The website an authorization code goes to. Empty for a program on the computer that shows the page.
pub fn destination(redirect_uri: &str) -> Option<String> {
    let url = Url::parse(redirect_uri).ok().filter(|url| url.scheme() == "https")?;
    url.host_str().map(str::to_owned)
}

fn is_this_computer(url: &Url) -> bool {
    url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "https://app.example/client.json";

    fn client(redirect: &str) -> Client {
        let text = format!(r#"{{"client_id":"{ID}","client_name":"App","redirect_uris":["{redirect}"]}}"#);
        describe(ID, "app.example".into(), &text).unwrap()
    }

    #[test]
    fn codes_only_go_where_the_app_said() {
        let local = client("http://localhost/callback");
        assert!(local.may_return_to("http://localhost:3118/callback"));
        for wrong in [
            "http://localhost:3118/other",
            "http://127.0.0.1:3118/callback",
            "http://localhost.evil.example/callback",
            "https://localhost/callback",
            "http://user@localhost:3118/callback",
        ] {
            assert!(!local.may_return_to(wrong), "{wrong}");
        }
        let web = client("https://app.example/back");
        assert!(web.may_return_to("https://app.example/back"));
        assert!(
            !web.may_return_to("https://app.example:444/back") && !web.may_return_to("https://app.example/back?a=b")
        );
        assert!(client("cursor://back").may_return_to("cursor://back"));
        assert!(!client("javascript:alert(1)").may_return_to("javascript:alert(1)"));
        assert!(!client("http://app.example/back").may_return_to("http://app.example/back"));
    }

    #[test]
    fn descriptions_must_be_about_the_app_itself() {
        assert!(
            describe("https://other.example/a", "other.example".into(), &format!(r#"{{"client_id":"{ID}"}}"#)).is_err()
        );
        let secret = format!(r#"{{"client_id":"{ID}","token_endpoint_auth_method":"client_secret_post"}}"#);
        assert!(describe(ID, "app.example".into(), &secret).is_err());
    }

    #[test]
    fn ids_are_addresses_on_the_public_internet() {
        let clients = Clients::new(true).unwrap();
        assert!(clients.address(ID).is_some());
        for wrong in [
            "my-app",
            "http://app.example/client.json",
            "https://app.example/",
            "https://app.example/a/../client.json",
            "https://user@app.example/client.json",
            "https://app.example/client.json#x",
            "https://192.168.1.1/client.json",
        ] {
            assert!(clients.address(wrong).is_none(), "{wrong}");
        }
    }
}
