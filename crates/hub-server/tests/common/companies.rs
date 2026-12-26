//! Websites of companies that are only made up. The hub finds their logos in the same way as on real ones.

use std::io::Cursor;

use axum::{
    Router,
    extract::Path,
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::get,
};
use image::{ImageFormat, Rgb, RgbImage};

/// The websites, each with the number of its logo. Returns the address for [`Config::logo_service`](hub_server::Config).
pub async fn start(sites: &'static [(&'static str, u32)]) -> String {
    let number = |site: &str| sites.iter().find(|(name, _)| *name == site).map(|(_, number)| *number);
    let page = async move |Path(site): Path<String>| -> Response {
        match number(&site) {
            Some(_) => Html(r#"<link rel="apple-touch-icon" href="logo.png">"#).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    };
    let logo = async move |Path(site): Path<String>| number(&site).map(logo).ok_or(StatusCode::NOT_FOUND);
    let app = Router::new().route("/{site}/", get(page)).route("/{site}/logo.png", get(logo));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

/// Bars across a colored ground, as many as its number says.
fn logo(number: u32) -> Vec<u8> {
    let picture =
        RgbImage::from_fn(160, 160, |x, y| match (y * (number * 2 + 1) / 160) % 2 == 1 && x > 20 && x < 140 {
            true => Rgb([255, 255, 255]),
            false => Rgb([(number * 70 % 200) as u8, 90, (200 - number * 40 % 200) as u8]),
        });
    let mut png = Cursor::new(Vec::new());
    picture.write_to(&mut png, ImageFormat::Png).unwrap();
    png.into_inner()
}
