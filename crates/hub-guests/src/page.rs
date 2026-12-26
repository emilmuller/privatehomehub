//! The page for guests, which is a part of the hub.

use std::sync::LazyLock;

use axum::{
    Router,
    extract::Path,
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use data_encoding::HEXLOWER;

/// Where the page is, behind the address of the hub.
pub const PATH: &str = "/meet/";

/// What a browser may do with the page. All of it comes from the hub, and no other page can show it.
const MAY: &str = "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; img-src 'self' data:; \
                   media-src blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../page/", $name)))),*]
    };
}

const FILES: &[(&str, &[u8])] = files![
    "app.js",
    "call.js",
    "clock.js",
    "door.js",
    "favicon.svg",
    "icons.svg",
    "index.html",
    "line.js",
    "link.js",
    "media.js",
    "mini.js",
    "seal.js",
    "style.css",
    "tiles.js",
    "vendor/noble.js",
    "worker.js",
];

/// Changes with every version of the page.
static VERSION: LazyLock<String> = LazyLock::new(|| {
    let all: Vec<u8> = FILES.iter().flat_map(|(_, file)| hub_primitives::sha256(file)).collect();
    format!("\"{}\"", HEXLOWER.encode(&hub_primitives::sha256(&all)[..12]))
});

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(PATH.trim_end_matches('/'), get(async || Redirect::permanent(PATH)))
        .route(PATH, get(async |headers: HeaderMap| offer("index.html", &headers)))
        .route(&format!("{PATH}{{*file}}"), get(async |Path(file): Path<String>, headers: HeaderMap| offer(&file, &headers)))
}

fn offer(name: &str, headers: &HeaderMap) -> Response {
    let Some((_, file)) = FILES.iter().find(|(known, _)| *known == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = match name.rsplit_once('.').map(|(_, ending)| ending) {
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        _ => "text/html; charset=utf-8",
    };
    let about = [
        (header::CONTENT_TYPE, kind),
        // Asks each time whether there is a newer one, and takes the one it has if not.
        (header::CACHE_CONTROL, "no-cache"),
        (header::ETAG, VERSION.as_str()),
        (header::CONTENT_SECURITY_POLICY, MAY),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
        (HeaderName::from_static("x-robots-tag"), "noindex"),
    ];
    if headers.get(header::IF_NONE_MATCH).is_some_and(|known| known.as_bytes() == VERSION.as_bytes()) {
        return (StatusCode::NOT_MODIFIED, about).into_response();
    }
    (about, *file).into_response()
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
            assert!(name == "vendor" || FILES.iter().any(|(known, _)| *known == name), "{name}");
        }
        assert_eq!(offer("index.html", &HeaderMap::new()).status(), StatusCode::OK);
        assert_eq!(offer("../Cargo.toml", &HeaderMap::new()).status(), StatusCode::NOT_FOUND);
    }
}
