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
use reqwest::Url;

use crate::Apps;

/// Where apps from elsewhere reach the hub.
///
/// The door itself speaks plain HTTP and is only open to programs on the same computer. For everything else, something
/// with a certificate that all apps trust stands in front of it, such as Tailscale Serve or a tunnel.
#[derive(Clone)]
pub struct Door(Arc<[String]>);

/// The address under which an app reached the hub, such as `https://hub.example.com`. In the extensions of requests.
#[derive(Clone)]
pub struct Reached(pub String);

impl Door {
    /// `public` are the addresses that lead here from elsewhere.
    pub fn new(public: &[String], listen: SocketAddr) -> anyhow::Result<Self> {
        let mut addresses = Vec::new();
        for address in public {
            let url = Url::parse(address)?;
            ensure!(
                url.scheme() == "https" && url.path() == "/" && url.query().is_none() && url.username().is_empty(),
                "{address} should look like https://hub.example.com"
            );
            addresses.push(url.origin().ascii_serialization());
        }
        addresses.push(format!("http://127.0.0.1:{}", listen.port()));
        addresses.push(format!("http://localhost:{}", listen.port()));
        Ok(Self(addresses.into()))
    }

    /// The addresses worth telling people, best first.
    pub fn addresses(&self) -> Vec<String> {
        self.0.iter().filter(|address| !address.contains("//localhost:")).cloned().collect()
    }

    /// Whether something is an address behind this door.
    pub fn leads_here(&self, address: &str) -> bool {
        Url::parse(address).is_ok_and(|url| self.0.contains(&url.origin().ascii_serialization()))
    }

    fn reached(&self, host: &str) -> Option<&String> {
        let host = host.to_ascii_lowercase();
        self.0.iter().find(|address| address.split_once("//").is_some_and(|(_, name)| name == host))
    }
}

/// Stands in front of everything apps from elsewhere can reach.
pub(crate) async fn guard(State(apps): State<Apps>, mut request: Request, next: Next) -> Response {
    let host = request.uri().authority().map(|host| host.as_str().to_owned()).or_else(|| {
        let host = request.headers().get(HOST)?;
        Some(host.to_str().ok()?.to_owned())
    });
    // A web page could make its own name lead to this computer and then talk to the hub as if it were its own server.
    let Some(reached) = host.and_then(|host| apps.0.door.reached(&host).cloned()) else {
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
        let door = Door::new(&["https://Hub.example.com/".into()], listen).unwrap();
        assert_eq!(door.addresses(), ["https://hub.example.com", "http://127.0.0.1:7480"]);
        assert!(door.reached("hub.example.com").is_some() && door.reached("LOCALHOST:7480").is_some());
        assert!(door.reached("evil.example:7480").is_none() && door.reached("127.0.0.1").is_none());
        assert!(door.leads_here("https://hub.example.com/mcp"));
        assert!(!door.leads_here("https://hub.example.com.evil.example/mcp"));
        for wrong in ["http://hub.example.com", "hub.example.com", "https://hub.example.com/path"] {
            assert!(Door::new(&[wrong.into()], listen).is_err(), "{wrong}");
        }
    }
}
