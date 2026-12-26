//! The web engine that runs a program. For now that is always an installed browser.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use futures::future::BoxFuture;
use gpui_kit::{App, RenderImage};
use hub_app::own_folder;
pub(crate) use hub_browser::{BrowserError, Browsers, Held, MouseButton, Press, Sealed, Size, in_browsers};
use hub_browser::{Files, Reach, Sight, View};
use hub_sealed::{Begin, FILES, FONTS, LETTERS, LIBRARIES, Said};
use hub_ui::{TEXT_FONTS, blue_first, region};
use image::ImageReader;
use tokio::sync::{
    broadcast::{self, error::RecvError},
    mpsc, watch,
};
use uuid::Uuid;

/// A program that has just begun.
pub(crate) struct Started {
    pub sealed: Sealed,
    pub said: mpsc::Receiver<Said>,
    /// What it looks like. Only the newest picture counts.
    pub pictures: watch::Receiver<Option<Arc<RenderImage>>>,
}

/// What a program loads from the hub.
#[derive(Debug)]
pub enum Wanted {
    /// A file of a library, by its place.
    Library(String),
    /// A photo or a file of the family.
    File(Uuid),
}

/// Brings something from the hub, if the program may have it.
pub type Bring = Arc<dyn Fn(Wanted) -> BoxFuture<'static, Option<Vec<u8>>> + Send + Sync>;

pub(crate) fn browsers(cx: &App) -> Browsers {
    let folder = own_folder(cx).unwrap_or_else(std::env::temp_dir).join("programs");
    // The app speaks English everywhere, with the clock of the country.
    let language = if region().clock_24 { "en-GB" } else { "en-US" };
    Browsers::new(folder, Reach::PUBLIC).speaking(language).loud()
}

pub(crate) async fn start(
    browsers: Browsers,
    begin: Begin,
    size: Size,
    bring: Bring,
    kept: Option<PathBuf>,
) -> Result<Started, BrowserError> {
    let (sealed, said) = browsers.seal(&begin, size, files(bring, kept)).await?;
    let view = sealed.view().clone();
    let (show, pictures) = watch::channel(None);
    let sights = view.sights();
    tokio::spawn(film(view.clone()));
    tokio::spawn(read_all(sights, show));
    Ok(Started { sealed, said, pictures })
}

/// Until nobody looks any more, which is when the program is gone.
async fn film(view: View) {
    if let Err(error) = view.film().await {
        tracing::debug!(%error, "a program is not filmed any more");
    }
}

async fn read_all(mut sights: broadcast::Receiver<Sight>, show: watch::Sender<Option<Arc<RenderImage>>>) {
    loop {
        let mut newest = None;
        match sights.recv().await {
            Ok(Sight::Frame(picture)) => newest = Some(picture),
            Ok(Sight::Gone) | Err(RecvError::Closed) => return,
            Ok(_) | Err(RecvError::Lagged(_)) => {}
        }
        while let Ok(sight) = sights.try_recv() {
            match sight {
                Sight::Frame(picture) => newest = Some(picture),
                Sight::Gone => return,
                _ => {}
            }
        }
        let Some(picture) = newest else { continue };
        let read = hub_tasks::spawn_blocking(move || read(&picture)).await;
        if let Ok(Some(picture)) = read
            && show.send(Some(picture)).is_err()
        {
            return;
        }
    }
}

/// The pixels of a picture, on the graphics card if possible.
pub(crate) fn read(picture: &[u8]) -> Option<Arc<RenderImage>> {
    let reader = ImageReader::new(std::io::Cursor::new(picture)).with_guessed_format().ok()?;
    let mut pixels = reader.decode().ok()?.into_rgba8();
    // The graphics card wants blue first.
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Some(blue_first(pixels))
}

/// Everything that a program may load. Libraries are kept in a folder, because they never change.
fn files(bring: Bring, kept: Option<PathBuf>) -> Files {
    Arc::new(move |address| {
        let (bring, kept) = (bring.clone(), kept.clone());
        Box::pin(async move {
            if let Some(name) = address.strip_prefix(LETTERS) {
                // The first fonts of the app are the same ones in the same order.
                let at = FONTS.iter().position(|(_, file)| *file == name)?;
                return Some(TEXT_FONTS[at].to_vec());
            }
            if let Some(id) = address.strip_prefix(FILES) {
                return bring(Wanted::File(id.parse().ok()?)).await;
            }
            let place = address.strip_prefix(LIBRARIES).filter(|place| is_place(place))?;
            let kept = kept.map(|folder| folder.join(place));
            if let Some(kept) = &kept
                && let Ok(file) = hub_disk::read(kept).await
            {
                return Some(file);
            }
            let file = bring(Wanted::Library(place.to_owned())).await?;
            if let Some(kept) = kept
                && let Err(error) = keep(&kept, &file).await
            {
                tracing::warn!(%error, "a library is not kept");
            }
            Some(file)
        })
    })
}

/// A bundle and a file in it, and nothing that leads out of the folder.
fn is_place(place: &str) -> bool {
    let is_name = |name: &str| {
        !name.is_empty()
            && !name.starts_with('.')
            && name.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
    };
    place.split_once('/').is_some_and(|(bundle, file)| is_name(bundle) && is_name(file))
}

/// It only gets its name once all of it is there.
async fn keep(place: &Path, file: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = place.parent() {
        tokio::fs::create_dir_all(folder).await?;
    }
    let partial = place.with_extension("part");
    hub_disk::write(&partial, file).await?;
    tokio::fs::rename(&partial, place).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_stays_in_its_folder() {
        assert!(is_place("0a1b/three-0.js"));
        for place in ["0a1b", "../x", "a/..", "a/b/c", "/etc/passwd", "a/", "C:/x", "a/.b", "a\\b/c"] {
            assert!(!is_place(place), "{place}");
        }
    }
}
