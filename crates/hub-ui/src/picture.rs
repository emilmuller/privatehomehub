//! Pictures on their way to the screen.

use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};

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
