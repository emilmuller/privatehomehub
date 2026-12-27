//! The websites of companies that write to the family. There is nothing on them but a logo, which the hub finds in the same
//! way as on real ones. All of them are made up.

use axum::{
    Router,
    extract::Path,
    http::{StatusCode, header::CONTENT_TYPE},
    response::{Html, IntoResponse, Response},
    routing::get,
};

/// The website, two colors for behind the logo, and what is on it in a square of 100.
const LOGOS: [(&str, &str, &str, &str); 14] = [
    (
        "fjellco.example",
        "#1f7a5c",
        "#0d4637",
        r##"<path d="M12 74 38 32l14 21 9-13 27 34z" fill="#fff"/><path d="m38 32 9 14-6 5-4-4-6 6-3-5z" fill="#7fd1b4"/>"##,
    ),
    // It pretends to be the one above, with a one in place of each l.
    (
        "fje11co.example",
        "#1f7a5c",
        "#0d4637",
        r##"<path d="M12 74 38 32l14 21 9-13 27 34z" fill="#fff"/><path d="m38 32 9 14-6 5-4-4-6 6-3-5z" fill="#7fd1b4"/>"##,
    ),
    (
        "greenfingers.example",
        "#e6f4d7",
        "#cbe6ae",
        r##"<path d="M50 84V46" stroke="#3b7a2a" stroke-width="7" stroke-linecap="round"/><path d="M50 58C22 58 18 38 18 28c22 0 32 10 32 30z" fill="#5da53c"/><path d="M50 48c0-22 12-32 34-32 0 20-10 32-34 32z" fill="#3b7a2a"/>"##,
    ),
    (
        "nordlys-energy.example",
        "#1b2a6b",
        "#0b1236",
        r##"<path d="M10 66c16-34 24 6 40-16s22-26 40-18" stroke="#4ff0c0" stroke-width="9" stroke-linecap="round" fill="none"/><path d="M10 82c18-24 26 0 42-14s22-16 38-12" stroke="#a78bfa" stroke-width="7" stroke-linecap="round" fill="none"/><circle cx="26" cy="26" r="4" fill="#fff"/>"##,
    ),
    (
        "nordvang.example",
        "#8e2f45",
        "#5f1a2c",
        r##"<path d="M50 32c-10-8-24-9-34-6v46c10-3 24-2 34 6 10-8 24-9 34-6V26c-10-3-24-2-34 6z" fill="#fff"/><path d="M50 34v42" stroke="#8e2f45" stroke-width="4"/>"##,
    ),
    (
        "nordvang-school.example",
        "#ffcf3f",
        "#f7a823",
        r##"<path d="M50 20 14 42h72z" fill="#1d3557"/><path d="M22 46h56v32H22z" fill="#1d3557"/><path d="M43 58h14v20H43z" fill="#ffcf3f"/><circle cx="50" cy="35" r="4" fill="#ffcf3f"/>"##,
    ),
    (
        "photoprints.example",
        "#ffffff",
        "#eef0f6",
        r##"<rect x="18" y="26" width="44" height="44" rx="8" fill="#ff5a5f"/><rect x="38" y="34" width="44" height="44" rx="8" fill="#3d5afe" fill-opacity=".85"/>"##,
    ),
    (
        "posten.example",
        "#2f6bff",
        "#1a43c4",
        r##"<path d="m50 18 30 14v36L50 84 20 68V32z" fill="#fff"/><path d="M20 32l30 16 30-16M50 48v36" stroke="#2f6bff" stroke-width="5" fill="none"/>"##,
    ),
    (
        "railway.example",
        "#00897b",
        "#00564d",
        r##"<rect x="28" y="16" width="44" height="52" rx="12" fill="#fff"/><rect x="35" y="25" width="30" height="18" rx="4" fill="#00897b"/><circle cx="38" cy="56" r="4" fill="#00897b"/><circle cx="62" cy="56" r="4" fill="#00897b"/><path d="m36 70-9 14M64 70l9 14" stroke="#fff" stroke-width="6" stroke-linecap="round"/>"##,
    ),
    (
        "slowkitchen.example",
        "#fff1e0",
        "#ffdcb8",
        r##"<path d="M20 48h60v16a16 16 0 0 1-16 16H36a16 16 0 0 1-16-16z" fill="#c8451b"/><path d="M12 48h76" stroke="#8e2c0e" stroke-width="7" stroke-linecap="round"/><path d="M40 38c-6-8 6-10 0-20M58 38c-6-8 6-10 0-20" stroke="#c8451b" stroke-width="5" stroke-linecap="round" fill="none"/>"##,
    ),
    (
        "source.example",
        "#24262b",
        "#0c0d10",
        r##"<path d="M36 30 16 50l20 20M64 30l20 20-20 20" stroke="#fff" stroke-width="8" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="m56 24-12 52" stroke="#ffb454" stroke-width="7" stroke-linecap="round"/>"##,
    ),
    (
        "takogbygg.example",
        "#ffffff",
        "#ececec",
        r##"<path d="M12 54 50 22l38 32" stroke="#d6322c" stroke-width="12" stroke-linejoin="round" stroke-linecap="round" fill="none"/><path d="M30 58h40v22H30z" fill="#2b2b2b"/>"##,
    ),
    (
        "vestby-heating.example",
        "#ff8a3d",
        "#e2481f",
        r##"<path d="M52 14c4 18 24 24 24 44a26 26 0 0 1-52 0c0-12 8-18 12-28 4 4 6 8 6 12 6-6 10-16 10-28z" fill="#fff"/><path d="M50 54c2 8 10 10 10 18a10 10 0 0 1-20 0c0-6 6-10 10-18z" fill="#ff8a3d"/>"##,
    ),
    (
        "vestby-plumbing.example",
        "#38b6ff",
        "#1176c9",
        r##"<path d="M50 14c16 22 26 32 26 46a26 26 0 0 1-52 0c0-14 10-24 26-46z" fill="#fff"/><path d="M38 60a12 12 0 0 0 12 12" stroke="#1176c9" stroke-width="5" stroke-linecap="round" fill="none"/>"##,
    ),
];

/// Runs for as long as the test home does. Returns the address that has each website in a folder of its own.
pub async fn start() -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}", listener.local_addr()?);
    let app = Router::new().route("/{site}/", get(page)).route("/{site}/logo.svg", get(logo));
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(address)
}

async fn page(Path(site): Path<String>) -> Response {
    match LOGOS.iter().any(|(name, ..)| *name == site) {
        true => Html(r#"<!doctype html><link rel="icon" type="image/svg+xml" href="logo.svg">"#).into_response(),
        false => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn logo(Path(site): Path<String>) -> Response {
    let Some((_, light, dark, drawing)) = LOGOS.iter().find(|(name, ..)| *name == site) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let drawn = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><linearGradient id="behind" x2="0" y2="1"><stop stop-color="{light}"/><stop offset="1" stop-color="{dark}"/></linearGradient><rect width="100" height="100" fill="url(#behind)"/>{drawing}</svg>"##
    );
    ([(CONTENT_TYPE, "image/svg+xml")], drawn).into_response()
}
