//! Pictures on their way to the screen.

#[cfg(target_family = "wasm")]
pub(crate) mod in_browser;

use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, ImageResult, RgbaImage};

/// Reads the file of a picture that the hub has made, such as a preview. This happens beside everything else, also in a
/// page.
pub async fn read_picture(file: impl AsRef<[u8]> + Send + 'static) -> ImageResult<Arc<RenderImage>> {
    #[cfg(target_family = "wasm")]
    if let Ok(Some(read)) = in_browser::read_file(file.as_ref()).await {
        return Ok(read);
    }
    let read = move || image::load_from_memory(file.as_ref()).map(|picture| for_screen(picture.into_rgba8()));
    hub_tasks::spawn_blocking(read).await.expect("reading a picture does not panic")
}

/// Makes a picture for the screen from the pixels of a photo or a drawing. Call it in the background: the picture is
/// brought to the graphics card right away, so that no window has to wait for that when it shows it.
pub fn for_screen(mut pixels: RgbaImage) -> Arc<RenderImage> {
    // The graphics card wants blue first.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    blue_first(pixels)
}

/// The same for pixels that have blue first already.
pub fn blue_first(pixels: RgbaImage) -> Arc<RenderImage> {
    brought(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

/// Brings a picture that somebody else has made to the graphics card. Call it in the background.
pub fn brought(picture: Arc<RenderImage>) -> Arc<RenderImage> {
    // On other systems the window still does it when it shows the picture.
    #[cfg(target_os = "windows")]
    if let Err(error) = gpui_renderer_d3d11::fast::ready_textures::make_ready(&picture) {
        tracing::debug!(%error, "a window has to bring a picture to the graphics card itself");
    }
    picture
}
