//! An app asks to be let in, in a browser. The page only shows a code. Whoever wants the app in types that code into
//! Private Home Hub, sees who is asking and what for, and decides there.

use std::net::SocketAddr;

use axum::{
    Extension, Json, Router,
    extract::{ConnectInfo, Path, Query, State},
    http::{
        HeaderMap, HeaderName, StatusCode,
        header::{CONTENT_SECURITY_POLICY, LOCATION, REFERRER_POLICY},
    },
    response::{Html, IntoResponse, Response},
    routing::get,
};
use data_encoding::BASE64URL_NOPAD;
use hub_crypto::secret::new_secret;
use hub_protocol::apps::Allowed;
use hub_web::visitors::place;
use reqwest::Url;
use serde::Serialize;

use crate::{Apps, door::Reached, requests::Wish};

pub fn router(apps: Apps) -> Router {
    Router::new().route("/oauth/authorize", get(ask)).route("/oauth/waiting/{page}", get(waiting)).with_state(apps)
}

/// The query as pairs, because some of it may be there more than once.
struct Asked(Vec<(String, String)>);

impl Asked {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |(key, _)| key == name).map(|(_, value)| value.as_str())
    }
}

async fn ask(
    State(apps): State<Apps>,
    Extension(Reached(issuer)): Extension<Reached>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(asked): Query<Vec<(String, String)>>,
) -> Response {
    let (asked, place) = (Asked(asked), place(from, &headers));
    let client_id = asked.get("client_id").unwrap_or_default();
    let client = match apps.0.clients.find(client_id, place).await {
        Ok(client) => client,
        Err(words) => return stop(&words),
    };
    // Until this is certain, nobody is sent anywhere.
    let Some(redirect_uri) = asked.get("redirect_uri").filter(|to| client.may_return_to(to)) else {
        return stop(&format!("{} wants to continue at an address that doesn't belong to it.", client.name));
    };
    let mut wish = Wish {
        client_id: client_id.into(),
        name: client.name.clone(),
        website: client.website.clone(),
        redirect_uri: redirect_uri.into(),
        state: asked.get("state").map(str::to_owned),
        challenge: String::new(),
        wants: apps.wanted(asked.get("scope").unwrap_or_default()),
        issuer,
    };
    let refuse = |error| ([(LOCATION, answer(&wish, Err(error)))], StatusCode::FOUND).into_response();
    if asked.get("response_type") != Some("code") {
        return refuse("unsupported_response_type");
    }
    if !asked.all("resource").all(|resource| apps.0.door.leads_here(resource)) {
        return refuse("invalid_target");
    }
    let challenge = asked.get("code_challenge").unwrap_or_default();
    let is_sha256 = BASE64URL_NOPAD.decode(challenge.as_bytes()).is_ok_and(|hash| hash.len() == 32);
    if asked.get("code_challenge_method") != Some("S256") || !is_sha256 {
        return refuse("invalid_request");
    }
    wish.challenge = challenge.into();

    let (name, website) = (wish.name.clone(), wish.website.clone());
    match apps.0.requests.add(wish, place) {
        Some((page, code)) => show_code(&name, &website, &code, &page),
        None => stop("Too many apps are waiting for approval. Try again in ten minutes."),
    }
}

/// Where the browser goes with the answer. The address was checked before.
pub fn answer(wish: &Wish, result: Result<&str, &str>) -> String {
    let Ok(mut url) = Url::parse(&wish.redirect_uri) else { return wish.redirect_uri.clone() };
    {
        let mut query = url.query_pairs_mut();
        match result {
            Ok(code) => query.append_pair("code", code),
            Err(error) => query.append_pair("error", error),
        };
        if let Some(state) = &wish.state {
            query.append_pair("state", state);
        }
        // So that an app that uses several hubs cannot mix them up (RFC 9207).
        query.append_pair("iss", &wish.issuer);
    }
    url.into()
}

impl Apps {
    /// Turns OAuth scopes into permissions. The person sees them as a suggestion, so unknown ones do no harm.
    fn wanted(&self, scope: &str) -> Allowed {
        let mut wanted = Allowed::default();
        for permission in self.0.areas.iter().flat_map(|area| [area.read(), area.write()]) {
            if scope.split(' ').any(|scope| scope == permission.to_string()) {
                wanted.areas.insert(permission.area.into(), permission.access);
            }
        }
        self.within_reach(wanted)
    }
}

#[derive(Serialize)]
struct Progress {
    /// Empty while nobody has answered.
    goes_on: Option<String>,
}

async fn waiting(State(apps): State<Apps>, Path(page): Path<String>) -> Response {
    match apps.0.requests.progress(&page) {
        Some(goes_on) => Json(Progress { goes_on }).into_response(),
        None => StatusCode::GONE.into_response(),
    }
}

/// Anybody on the internet can open this page, so it doesn't say whose hub it is.
fn show_code(name: &str, website: &str, code: &str, page: &str) -> Response {
    let nonce = new_secret();
    // Every value is put in once, so what an app calls itself cannot bring in another placeholder.
    let html = fill(
        include_str!("connect.html"),
        &[("nonce", &nonce), ("name", name), ("website", website), ("code", code), ("page", page)],
    );
    let policy = format!(
        "default-src 'none'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    (headers(policy), Html(html)).into_response()
}

/// Something is wrong with the app that asks. Nothing on this page leads anywhere.
fn stop(words: &str) -> Response {
    let nonce = new_secret();
    let html = fill(include_str!("stop.html"), &[("nonce", &nonce), ("words", words)]);
    let policy = format!("default-src 'none'; style-src 'nonce-{nonce}'; base-uri 'none'; frame-ancestors 'none'");
    (StatusCode::BAD_REQUEST, headers(policy), Html(html)).into_response()
}

fn headers(policy: String) -> [(HeaderName, String); 2] {
    [(CONTENT_SECURITY_POLICY, policy), (REFERRER_POLICY, "no-referrer".into())]
}

/// Replaces `{{name}}` by its value, as text and never as HTML.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut parts = template.split("{{");
    let mut html = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (key, rest) = part.split_once("}}").unwrap_or_default();
        let value = values.iter().find(|(name, _)| *name == key).map_or("", |(_, value)| value);
        for c in value.chars() {
            match c {
                '&' => html.push_str("&amp;"),
                '<' => html.push_str("&lt;"),
                '>' => html.push_str("&gt;"),
                '"' => html.push_str("&quot;"),
                '\'' => html.push_str("&#39;"),
                _ => html.push(c),
            }
        }
        html.push_str(rest);
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_apps_stay_text() {
        let html = fill("<b>{{name}}</b>{{code}}", &[("name", "<script>{{code}}"), ("code", "k7qp")]);
        assert_eq!(html, "<b>&lt;script&gt;{{code}}</b>k7qp");
    }
}
