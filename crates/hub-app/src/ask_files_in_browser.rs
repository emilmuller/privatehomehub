//! The dialog of the browser for picking files. See `hub_disk` for what their paths mean here.

use std::{
    future::{Future, ready},
    path::PathBuf,
};

use gpui_kit::{App, Window};
use hub_client::protocol::safe_name;

/// The only files that can be picked: what people call them, and how their names end.
#[derive(Clone, Copy)]
pub struct Offer(pub &'static str, pub &'static [&'static str]);

/// Pictures that the hub can open.
pub const PICTURES: Offer =
    Offer("Pictures", &["jpg", "jpeg", "jfif", "png", "webp", "gif", "heic", "heif", "avif", "bmp", "tif", "tiff"]);

fn endings(offer: Option<Offer>) -> &'static [&'static str] {
    offer.map_or(&[], |offer| offer.1)
}

/// Asks for any number of files. Without an offer, it can be any. Nothing is an empty list.
pub fn ask_files(_title: &str, offer: Option<Offer>, _: &Window) -> impl Future<Output = Vec<PathBuf>> + use<> {
    hub_disk::pick(true, endings(offer))
}

/// Asks for one file.
pub fn ask_file(_title: &str, offer: Option<Offer>, _: &Window) -> impl Future<Output = Option<PathBuf>> + use<> {
    let asked = hub_disk::pick(false, endings(offer));
    async move { asked.await.pop() }
}

/// A page cannot get to folders.
pub fn ask_folders(_title: &str, _: &Window) -> impl Future<Output = Vec<PathBuf>> + use<> {
    ready(Vec::new())
}

/// The same as [`ask_folders`].
pub fn ask_folder(_title: &str, _: &Window) -> impl Future<Output = Option<PathBuf>> + use<> {
    ready(None)
}

/// The browser puts new files with the downloads, or asks by itself.
pub fn ask_where_to(name: &str, _: &App) -> impl Future<Output = Option<PathBuf>> + use<> {
    ready(Some(hub_disk::to_downloads(&safe_name(name))))
}
