//! The page for guests, which is a part of the hub.

use std::sync::LazyLock;

use axum::{Router, extract::Path, http::HeaderMap, response::Redirect, routing::get};
use bytes::Bytes;
use hub_web_pages::Pages;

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

static PAGES: LazyLock<Pages> =
    LazyLock::new(|| Pages::of(FILES.iter().map(|(name, file)| (name.to_string(), Bytes::from_static(file))), MAY));

pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(PATH.trim_end_matches('/'), get(async || Redirect::permanent(PATH)))
        .route(PATH, get(async |asks: HeaderMap| PAGES.offer("", &asks).await))
        .route(
            &format!("{PATH}{{*file}}"),
            get(async |Path(file): Path<String>, asks: HeaderMap| PAGES.offer(&file, &asks).await),
        )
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
    }
}
