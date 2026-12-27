//! What somebody sees who opens a link: one album, folder or file of this home, in any browser.
//!
//! [`hub_homes::links`] knows the links, and the part of the hub that has a thing shows it, as it does for other homes.
//! This crate is what is between the two and the browser:
//!
//! - `page/` is the page, plain files that are a part of the hub. It is the same for every link and says nothing about
//!   the home.
//! - [`router`] hands it out, and answers what it asks for. Whoever asks has to know a link, and gets to what that link is
//!   for and to nothing else.
//! - [`seal`] encrypts every answer with a key that comes from the link. A browser never sends what is behind the `#` of
//!   an address, so whoever leads people from the internet to the hub, such as a tunnel, only sees that somebody gets
//!   something.

pub mod seal;

use std::{net::SocketAddr, sync::LazyLock};

use axum::{
    Router,
    body::Body,
    extract::{ConnectInfo, Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use bytes::Bytes;
use hub_homes::{Homes, Opens, WithLink, links::PAGE};
use hub_web::visitors::{Visitors, place};
use hub_web_pages::Pages;
use jiff::Timestamp;
use serde::Serialize;
use tower::ServiceExt;
use uuid::Uuid;

/// What a browser may do with the page. All of it comes from the hub, and no other page can show it.
const MAY: &str = "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; \
                   img-src 'self' blob: data:; media-src 'self' blob:; connect-src 'self'; frame-src 'self'; \
                   manifest-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// How many answers can be on their way at once. A page asks for a few at a time, and everybody who gets the link to the
/// photos of a party may be on the same network.
const ANSWERS: usize = 400;
const ANSWERS_FROM_ONE_PLACE: usize = 100;

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../page/", $name)))),*]
    };
}

const FILES: &[(&str, &[u8])] = files![
    "app.js",
    "favicon.svg",
    "files.js",
    "gallery.js",
    "glimpse.js",
    "icons.svg",
    "index.html",
    "keep.js",
    "layout.js",
    "make.js",
    "offers.js",
    "pictures.js",
    "seal.js",
    "style.css",
    "through.js",
    "viewer.js",
    "words.js",
    "zip.js",
];

static PAGES: LazyLock<Pages> =
    LazyLock::new(|| Pages::of(FILES.iter().map(|(name, file)| (name.to_string(), Bytes::from_static(file))), MAY));

#[derive(Clone)]
struct Links {
    homes: Homes,
    /// What the parts of the hub have for browsers with a link. They take a [`hub_homes::Outsider`].
    parts: Router,
    visitors: Visitors,
}

/// The page, and what is behind each link.
pub fn router(homes: Homes, parts: Router) -> Router {
    let visitors = Visitors::new(ANSWERS, ANSWERS_FROM_ONE_PLACE);
    Router::new()
        .route(PAGE.trim_end_matches('/'), get(async || Redirect::permanent(PAGE)))
        .route(PAGE, get(async |asks: HeaderMap| PAGES.offer("", &asks).await))
        .route(
            &format!("{PAGE}{{*file}}"),
            get(async |Path(file): Path<String>, asks: HeaderMap| PAGES.offer(&file, &asks).await),
        )
        .route(&format!("{PAGE}in/{{link}}"), get(open))
        .route(&format!("{PAGE}in/{{link}}/{{*what}}"), get(look))
        .with_state(Links { homes, parts, visitors })
}

/// What the page hears first.
#[derive(Serialize)]
struct Opened<'a> {
    area: &'a str,
    item: &'a str,
    name: &'a str,
    /// Who shares it.
    by: Option<&'a str>,
    until: Option<Timestamp>,
}

impl Links {
    /// Whoever doesn't know a link that works learns nothing, not even whether it once did.
    async fn find(&self, link: &str) -> Result<Opens, StatusCode> {
        let known = Uuid::try_parse(link).map_err(|_| StatusCode::NOT_FOUND)?;
        match self.homes.opens_with(known).await {
            Ok(opens) => opens.ok_or(StatusCode::NOT_FOUND),
            Err(error) => {
                tracing::error!(%error, "a link could not be looked up");
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }
}

async fn open(State(links): State<Links>, Path(link): Path<String>) -> Result<Response, StatusCode> {
    let opens = links.find(&link).await?;
    let Opens { id, key, area, item, name, by, until } = &opens;
    if let Err(error) = links.homes.was_opened(*id).await {
        tracing::warn!(%error, "it could not be noted that somebody opened a link");
    }
    let opened = Opened { area, item, name, by: by.as_deref(), until: *until };
    let said = serde_json::to_vec(&opened).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(seal_up(said.into_response(), key, "", None))
}

async fn look(
    State(links): State<Links>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Path((link, _)): Path<(String, String)>,
    address: Uri,
    asks: HeaderMap,
) -> Result<Response, StatusCode> {
    let visit = links.visitors.enter(place(from, &asks)).ok_or(StatusCode::TOO_MANY_REQUESTS)?;
    let opens = links.find(&link).await?;
    let what = address.path_and_query().map(|all| all.as_str()).unwrap_or_default();
    let what = what.strip_prefix(PAGE).and_then(|what| what.strip_prefix("in/")).and_then(|what| what.split_once('/'));
    let (_, what) = what.ok_or(StatusCode::NOT_FOUND)?;
    let mut request = Request::builder().uri(format!("/{what}"));
    let range = asks.get(header::RANGE);
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    let mut request = request.body(Body::empty()).map_err(|_| StatusCode::NOT_FOUND)?;
    request.extensions_mut().insert(WithLink(opens.id));
    let answer = links.parts.oneshot(request).await.unwrap_or_else(|never| match never {});
    if !answer.status().is_success() {
        // Why is nothing for strangers.
        return Err(answer.status());
    }
    let range = range.and_then(|range| range.to_str().ok()).unwrap_or_default();
    Ok(seal_up(answer, &opens.key, &format!("{what} {range}"), Some(visit)))
}

/// Nobody but whoever has the link can open the answer. `what` is what was asked for, so that nobody on the way can give
/// another answer that belongs to the same link.
fn seal_up(answer: Response, key: &[u8; 32], what: &str, visit: Option<hub_web::visitors::Visit>) -> Response {
    let (parts, body) = answer.into_parts();
    let length = parts.headers.get(header::CONTENT_LENGTH).and_then(|length| length.to_str().ok()?.parse().ok());
    let sealed = seal::seal(key, what, body.into_data_stream());
    // Whoever gets something slowly is there until all of it has arrived.
    let sealed = futures::StreamExt::inspect(sealed, move |_| _ = &visit);
    let mut response = Response::new(Body::from_stream(sealed));
    *response.status_mut() = parts.status;
    let headers = response.headers_mut();
    let says = [
        (header::CONTENT_TYPE, "application/octet-stream"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
        (HeaderName::from_static("x-robots-tag"), "noindex"),
    ];
    headers.extend(says.map(|(name, value)| (name, HeaderValue::from_static(value))));
    for name in [header::CACHE_CONTROL, header::CONTENT_RANGE] {
        if let Some(value) = parts.headers.get(&name) {
            headers.insert(name, value.clone());
        }
    }
    if let Some(length) = length {
        headers.insert(header::CONTENT_LENGTH, seal::length(length).into());
    }
    response
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn everything_in_the_folder_is_offered() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/page");
        for file in fs::read_dir(folder).unwrap().map(|file| file.unwrap()) {
            let name = file.file_name().into_string().unwrap();
            assert!(FILES.iter().any(|(known, _)| *known == name), "{name}");
        }
    }
}
