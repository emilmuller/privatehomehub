use std::{net::SocketAddr, sync::Arc};

use anyhow::ensure;
use axum::{
    extract::{Request, State},
    http::{
        HeaderValue, StatusCode,
        header::{CACHE_CONTROL, HOST, ORIGIN, WWW_AUTHENTICATE, X_CONTENT_TYPE_OPTIONS},
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use hub_web::Permission;
use hub_web_address::WebAddress;
use reqwest::Url;

use crate::Apps;

/// Where apps from elsewhere reach the hub.
///
/// The door itself speaks plain HTTP and is only open to programs on the same computer. For everything else, something
/// with a certificate that all apps trust stands in front of it, such as Tailscale Serve or a tunnel.
#[derive(Clone)]
pub struct Door(Arc<Addresses>);

struct Addresses {
    /// The one that an administrator has set up in the app.
    set_up: WebAddress,
    /// Those that the hub was started with.
    given: Vec<String>,
    /// Those on this computer.
    here: [String; 2],
}

/// The address under which an app reached the hub, such as `https://hub.example.com`. In the extensions of requests.
#[derive(Clone)]
pub struct Reached(pub String);

impl Door {
    /// `set_up` is the address that the hub has at the moment, and `given` are others that lead here from elsewhere.
    pub fn new(set_up: WebAddress, given: &[String], listen: SocketAddr) -> anyhow::Result<Self> {
        let given = given.iter().map(|address| origin(address)).collect::<anyhow::Result<_>>()?;
        let here = ["127.0.0.1", "localhost"].map(|host| format!("http://{host}:{}", listen.port()));
        Ok(Self(Arc::new(Addresses { set_up, given, here })))
    }

    /// The address that others on the internet get here with.
    pub fn public(&self) -> Option<String> {
        self.0.set_up.now().or_else(|| self.0.given.first().cloned())
    }

    /// The addresses worth telling people, best first.
    pub fn addresses(&self) -> Vec<String> {
        let set_up = self.0.set_up.now();
        let mut all: Vec<_> = set_up.iter().chain(&self.0.given).chain(&self.0.here[..1]).cloned().collect();
        all.dedup();
        all
    }

    /// Whether something is an address behind this door.
    pub fn leads_here(&self, address: &str) -> bool {
        Url::parse(address).is_ok_and(|url| {
            let origin = url.origin().ascii_serialization();
            self.find(|address| *address == origin).is_some()
        })
    }

    fn reached(&self, host: &str) -> Option<String> {
        let host = host.to_ascii_lowercase();
        self.find(|address| address.split_once("//").is_some_and(|(_, name)| name == host))
    }

    fn find(&self, is_it: impl Fn(&String) -> bool) -> Option<String> {
        let set_up = self.0.set_up.now();
        set_up.iter().chain(&self.0.given).chain(&self.0.here).find(|address| is_it(address)).cloned()
    }
}

fn origin(address: &str) -> anyhow::Result<String> {
    let url = Url::parse(address)?;
    ensure!(
        url.scheme() == "https" && url.path() == "/" && url.query().is_none() && url.username().is_empty(),
        "{address} should look like https://hub.example.com"
    );
    Ok(url.origin().ascii_serialization())
}

/// Stands in front of everything apps from elsewhere can reach.
pub(crate) async fn guard(State(apps): State<Apps>, mut request: Request, next: Next) -> Response {
    let host = request.uri().authority().map(|host| host.as_str().to_owned()).or_else(|| {
        let host = request.headers().get(HOST)?;
        Some(host.to_str().ok()?.to_owned())
    });
    // A web page could make its own name lead to this computer and then talk to the hub as if it were its own server.
    let Some(reached) = host.and_then(|host| apps.0.door.reached(&host)) else {
        let text = "The hub doesn't recognize this address. Start it with --apps-address and the address you used.";
        return (StatusCode::MISDIRECTED_REQUEST, text).into_response();
    };
    // Apps do not send this, only web pages do. Other people's pages have no business here.
    if request.headers().get(ORIGIN).is_some_and(|origin| origin.as_bytes() != reached.as_bytes()) {
        return (StatusCode::FORBIDDEN, "Other websites can't access the hub.").into_response();
    }
    let path = request.uri().path().trim_end_matches('/').to_owned();
    request.extensions_mut().insert(Reached(reached.clone()));

    let mut response = next.run(request).await;
    let about = format!("resource_metadata=\"{reached}/.well-known/oauth-protected-resource{path}\"");
    let headers = match response.status() {
        // Programs that know OAuth look at the first one.
        StatusCode::UNAUTHORIZED => {
            let scope = apps.scopes(&path).join(" ");
            vec![
                format!("Bearer {about}, scope=\"{scope}\""),
                "Basic realm=\"Private Home Hub\", charset=\"UTF-8\"".into(),
            ]
        }
        StatusCode::FORBIDDEN => match response.extensions().get::<Permission>() {
            Some(missing) => vec![format!("Bearer error=\"insufficient_scope\", scope=\"{missing}\", {about}")],
            None => vec![],
        },
        _ => vec![],
    };
    for header in headers.iter().filter_map(|header| HeaderValue::from_str(header).ok()) {
        response.headers_mut().append(WWW_AUTHENTICATE, header);
    }
    response.headers_mut().insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response.headers_mut().entry(CACHE_CONTROL).or_insert(HeaderValue::from_static("private, no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_addresses_lead_to_the_hub() {
        let listen = "127.0.0.1:7480".parse().unwrap();
        let set_up = WebAddress::default();
        let door = Door::new(set_up.clone(), &["https://Hub.example.com/".into()], listen).unwrap();
        assert_eq!(door.addresses(), ["https://hub.example.com", "http://127.0.0.1:7480"]);
        assert!(door.reached("hub.example.com").is_some() && door.reached("LOCALHOST:7480").is_some());
        assert!(door.reached("evil.example:7480").is_none() && door.reached("127.0.0.1").is_none());
        assert!(door.leads_here("https://hub.example.com/mcp"));
        assert!(!door.leads_here("https://hub.example.com.evil.example/mcp"));
        set_up.set(Some("https://home.example.ts.net".into()));
        assert_eq!(door.public().unwrap(), "https://home.example.ts.net");
        assert!(door.reached("home.example.ts.net").is_some() && door.reached("hub.example.com").is_some());
        set_up.set(None);
        assert!(door.reached("home.example.ts.net").is_none());
        for wrong in ["http://hub.example.com", "hub.example.com", "https://hub.example.com/path"] {
            assert!(Door::new(WebAddress::default(), &[wrong.into()], listen).is_err(), "{wrong}");
        }
    }
}
