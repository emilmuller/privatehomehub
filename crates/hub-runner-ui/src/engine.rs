//! The web engine that runs a program. For now that is always an installed browser.

use std::sync::Arc;

use gpui_kit::RenderImage;
use hub_browser::{BrowserError, Browsers, Files, Sealed, Sight, Size, View};
use hub_sealed::{Begin, FONTS, LETTERS, Said};
use hub_ui::{TEXT_FONTS, blue_first};
use image::ImageReader;
use tokio::sync::{
    broadcast::{self, error::RecvError},
    mpsc, watch,
};

/// A program that has just begun.
pub(crate) struct Started {
    pub sealed: Sealed,
    pub said: mpsc::Receiver<Said>,
    /// What it looks like. Only the newest picture counts.
    pub pictures: watch::Receiver<Option<Arc<RenderImage>>>,
}

pub(crate) async fn start(browsers: Browsers, begin: Begin, size: Size) -> Result<Started, BrowserError> {
    let (sealed, said) = browsers.seal(&begin, size, files()).await?;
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
        let read = tokio::task::spawn_blocking(move || read(&picture)).await;
        if let Ok(Some(picture)) = read
            && show.send(Some(picture)).is_err()
        {
            return;
        }
    }
}

/// The pixels of a picture, on the graphics card if possible.
fn read(picture: &[u8]) -> Option<Arc<RenderImage>> {
    let reader = ImageReader::new(std::io::Cursor::new(picture)).with_guessed_format().ok()?;
    let mut pixels = reader.decode().ok()?.into_rgba8();
    // The graphics card wants blue first.
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Some(blue_first(pixels))
}

/// The files that every program may have.
fn files() -> Files {
    Arc::new(|address| {
        let name = address.strip_prefix(LETTERS).map(str::to_owned);
        Box::pin(async move {
            // The first fonts of the app are the same ones in the same order.
            let at = FONTS.iter().position(|(_, file)| Some(*file) == name.as_deref())?;
            Some(TEXT_FONTS[at].to_vec())
        })
    })
}
