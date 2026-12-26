//! The dialog of the system for picking files. It belongs to the window that asks, says what it is for, and offers only
//! what can be used there.

use std::{future::Future, path::PathBuf};

use gpui_kit::{App, Window};
use hub_client::protocol::safe_name;
use rfd::{AsyncFileDialog, FileHandle};

/// The only files that can be picked: what people call them, and how their names end.
#[derive(Clone, Copy)]
pub struct Offer(pub &'static str, pub &'static [&'static str]);

/// Pictures that the hub can open.
pub const PICTURES: Offer =
    Offer("Pictures", &["jpg", "jpeg", "jfif", "png", "webp", "gif", "heic", "heif", "avif", "bmp", "tif", "tiff"]);

/// Asks for any number of files. Without an offer, it can be any. Nothing is an empty list.
pub fn ask_files(title: &str, offer: Option<Offer>, window: &Window) -> impl Future<Output = Vec<PathBuf>> + use<> {
    paths(dialog(title, offer, window).pick_files())
}

/// Asks for one file.
pub fn ask_file(title: &str, offer: Option<Offer>, window: &Window) -> impl Future<Output = Option<PathBuf>> + use<> {
    let asked = dialog(title, offer, window).pick_file();
    async move { asked.await.map(PathBuf::from) }
}

/// Asks for any number of folders.
pub fn ask_folders(title: &str, window: &Window) -> impl Future<Output = Vec<PathBuf>> + use<> {
    paths(dialog(title, None, window).pick_folders())
}

/// Asks for one folder, such as where something goes.
pub fn ask_folder(title: &str, window: &Window) -> impl Future<Output = Option<PathBuf>> + use<> {
    let asked = dialog(title, None, window).pick_folder();
    async move { asked.await.map(PathBuf::from) }
}

/// Asks where a new file goes, beginning with the downloads. `name` is what it is called if they leave it like that.
pub fn ask_where_to(name: &str, cx: &App) -> impl Future<Output = Option<PathBuf>> + use<> {
    let folder = std::env::home_dir().map(|home| home.join("Downloads")).filter(|folder| folder.is_dir());
    let asked = cx.prompt_for_new_path(&folder.unwrap_or_else(|| PathBuf::from(".")), Some(&safe_name(name)));
    async move { asked.await.ok()?.ok()? }
}

async fn paths(asked: impl Future<Output = Option<Vec<FileHandle>>>) -> Vec<PathBuf> {
    asked.await.unwrap_or_default().into_iter().map(PathBuf::from).collect()
}

fn dialog(title: &str, offer: Option<Offer>, window: &Window) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new().set_title(title).set_parent(window);
    let Some(Offer(name, endings)) = offer else { return dialog };
    // Cameras like capitals, and some systems tell them apart.
    let capitals = endings.iter().map(|ending| ending.to_uppercase()).filter(|_| cfg!(not(windows)));
    let endings: Vec<String> = endings.iter().map(|ending| (*ending).to_owned()).chain(capitals).collect();
    dialog.add_filter(name, &endings)
}
