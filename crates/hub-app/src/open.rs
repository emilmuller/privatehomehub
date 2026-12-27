//! Opens a file: a text in the app, and everything else with whatever program somebody likes to use for it.

#[cfg_attr(target_family = "wasm", path = "open/brought_in_browser.rs")]
mod brought;

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{App, Global, Task};
pub use hub_client::protocol::safe_name;
use hub_client::{Error, protocol::free_name};
use hub_ui::is_text;
pub use hub_words::{can_open, is_program};
use uuid::Uuid;

use brought::{bring, forget};

/// Longer texts are for other programs.
pub const LONGEST_TEXT: u64 = 4 << 20;

/// Shows a text in a window of the app, by an id of its own, its name and where it is on this computer. The app sets it.
pub struct ShowText(pub fn(Uuid, &str, PathBuf, &mut App));

impl Global for ShowText {}

/// Has a file brought here by `fetch` and opens it. Ask [`can_open`] first.
pub fn open<F>(
    id: Uuid,
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<(), Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let show = cx.try_global::<ShowText>().map(|show| show.0).filter(|_| is_text(name));
    let Some(show) = show else { return open_elsewhere(id, name, fetch, cx) };
    let (ready, name) = (bring(id, name, fetch, cx), name.to_owned());
    cx.spawn(async move |cx| {
        let path = ready.await?;
        let is_long = std::fs::metadata(&path).is_ok_and(|about| about.len() > LONGEST_TEXT);
        cx.update(|cx| match is_long && !is_program(&name) {
            true => cx.open_with_system(&path),
            false => show(id, &name, path, cx),
        });
        Ok(())
    })
}

/// The same with the program that this computer has for it. Not for programs, see [`is_program`].
pub fn open_elsewhere<F>(
    id: Uuid,
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<(), Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let ready = bring(id, name, fetch, cx);
    cx.spawn(async move |cx| {
        let path = ready.await?;
        cx.update(|cx| cx.open_with_system(&path));
        Ok(())
    })
}

/// The same for something secret, which is deleted as soon as the program has had time to read it.
pub fn open_briefly<F>(
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<(), Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    /// A browser that isn't running yet can take a while on an old computer.
    const TO_READ: Duration = Duration::from_secs(120);
    let ready = bring(Uuid::now_v7(), name, fetch, cx);
    cx.spawn(async move |cx| {
        let path = ready.await?;
        cx.update(|cx| cx.open_with_system(&path));
        cx.spawn(async move |cx| {
            cx.background_executor().timer(TO_READ).await;
            forget(&path);
        })
        .detach();
        Ok(())
    })
}

/// Has a file brought here and shows where it is, for what this computer shouldn't open by itself.
pub fn reveal<F>(
    id: Uuid,
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<(), Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let ready = bring(id, name, fetch, cx);
    cx.spawn(async move |cx| {
        let path = ready.await?;
        cx.update(|cx| cx.reveal_path(&path));
        Ok(())
    })
}

/// A place in a folder for each of these, without writing over anything.
pub fn free_paths<'a>(folder: &Path, names: impl IntoIterator<Item = &'a str>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for name in names {
        let is_taken = |name: &str| {
            let path = folder.join(name);
            path.exists() || paths.contains(&path)
        };
        let name = free_name(&safe_name(name), false, is_taken);
        paths.push(folder.join(name));
    }
    paths
}

/// Where a file of this name goes among the downloads, without writing over anything.
#[cfg(not(target_family = "wasm"))]
pub fn to_downloads(name: &str) -> PathBuf {
    free_path(&dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir), name)
}

#[cfg(target_family = "wasm")]
pub fn to_downloads(name: &str) -> PathBuf {
    hub_disk::to_downloads(&safe_name(name))
}

pub fn free_path(folder: &Path, name: &str) -> PathBuf {
    folder.join(free_name(&safe_name(name), false, |name| folder.join(name).exists()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_with_the_same_name_do_not_replace_each_other() {
        let folder = std::env::temp_dir().join(format!("hub-free-paths-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("photo.jpg"), "there already").unwrap();
        let paths = free_paths(&folder, ["photo.jpg", "photo.jpg", "README"]);
        assert_eq!(paths, ["photo (2).jpg", "photo (3).jpg", "README"].map(|name| folder.join(name)));
        assert_eq!(free_path(&folder, "photo.jpg"), paths[0]);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
