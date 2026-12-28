//! Pictures in a window that change all the time, such as a video or something that the graphics card draws beside the
//! app. On Windows, a new one only joins the last frame of the window: nothing is laid out or painted again for it.

use gpui_kit::{Bounds, DevicePixels, DynamicTexture, Pixels, Result, Size, Window};

#[cfg(windows)]
pub(crate) use gpui_renderer_d3d11::fast::shared_textures::NewSheets;
#[cfg(windows)]
use gpui_renderer_d3d11::fast::{shared_textures::SharedTexture, written_textures::WrittenTexture};

/// There are none on the other systems.
#[cfg(not(windows))]
pub(crate) enum NewSheets {}

/// One that the browser has read. It has not gone through the memory of the app.
#[cfg(target_family = "wasm")]
pub(crate) type ReadPicture = web_sys::ImageBitmap;
/// There are none outside of a page.
#[cfg(not(target_family = "wasm"))]
pub(crate) enum ReadPicture {}

/// One of them, on the graphics card. Its size stays the same.
pub struct MovingPicture {
    size: (u32, u32),
    way: Way,
}

enum Way {
    /// Gpui draws the whole window again for each one.
    Plain(DynamicTexture),
    #[cfg(windows)]
    Written(WrittenTexture),
    /// The graphics card draws it, and nothing of it goes through the memory of the computer.
    #[cfg(windows)]
    Shared(SharedTexture),
    /// The browser has read it, and it never changes.
    #[cfg(target_family = "wasm")]
    Read(gpui_platform_web::WgpuDynamicTexture),
}

impl MovingPicture {
    /// Takes blue, green, red and alpha for each pixel, and how many bytes there are in a line. Tell the view that
    /// paints it.
    pub fn new(size: (u32, u32), bytes: &[u8], row: u32, window: &mut Window) -> Result<Self> {
        let pixels = in_pixels(size);
        #[cfg(windows)]
        match WrittenTexture::new(pixels, bytes, row) {
            Ok(texture) => return Ok(Self { size, way: Way::Written(texture) }),
            Err(error) => tracing::debug!(%error, "the window has to be drawn again for each picture"),
        }
        Ok(Self { size, way: Way::Plain(window.create_dynamic_texture(pixels, bytes, row)?) })
    }

    /// One that the graphics card draws on these sheets. It shows nothing before the first [`Self::show`].
    #[cfg(windows)]
    pub(crate) fn on(sheets: NewSheets) -> Result<Self> {
        let Size { width, height } = sheets.size();
        Ok(Self { size: (width.0 as u32, height.0 as u32), way: Way::Shared(SharedTexture::new(sheets)?) })
    }

    #[cfg(not(windows))]
    pub(crate) fn on(sheets: NewSheets) -> Result<Self> {
        match sheets {}
    }

    /// One that never changes. Only this window can show it.
    #[cfg(target_family = "wasm")]
    pub(crate) fn read(picture: &ReadPicture, window: &Window) -> Result<Self> {
        let size = (picture.width(), picture.height());
        Ok(Self { size, way: Way::Read(gpui_platform_web::texture_of(picture, window)?) })
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn read(picture: &ReadPicture, _: &Window) -> Result<Self> {
        match *picture {}
    }

    /// Shows the next picture, from the next frame on. If this fails, take a new one.
    pub fn write(&mut self, bytes: &[u8], row: u32, window: &mut Window) -> Result<()> {
        match &mut self.way {
            Way::Plain(texture) => {
                let whole = Bounds { origin: Default::default(), size: in_pixels(self.size) };
                window.update_dynamic_texture(*texture, whole, bytes, row)
            }
            #[cfg(windows)]
            Way::Written(texture) => texture.write(bytes, row, window),
            #[cfg(windows)]
            Way::Shared(_) => Err(anyhow::anyhow!("the graphics card draws this one")),
            #[cfg(target_family = "wasm")]
            Way::Read(_) => Err(anyhow::anyhow!("this one doesn't change")),
        }
    }

    /// Shows what the graphics card has drawn on this sheet.
    pub(crate) fn show(&mut self, sheet: usize, window: &mut Window) -> Result<()> {
        match &mut self.way {
            #[cfg(windows)]
            Way::Shared(texture) => texture.show(sheet, window),
            _ => {
                let _ = window;
                Err(anyhow::anyhow!("this picture has no sheet {sheet}"))
            }
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        if let Err(error) = window.paint_dynamic_texture(bounds, self.texture()) {
            tracing::debug!(%error, "a picture is gone");
        }
    }

    fn texture(&self) -> DynamicTexture {
        match &self.way {
            Way::Plain(texture) => *texture,
            #[cfg(windows)]
            Way::Written(texture) => texture.texture(),
            #[cfg(windows)]
            Way::Shared(texture) => texture.texture(),
            #[cfg(target_family = "wasm")]
            Way::Read(texture) => texture.texture(),
        }
    }

    /// How many frames have shown it, where that is known.
    pub(crate) fn drawn(&self) -> Option<u64> {
        match &self.way {
            Way::Plain(_) => None,
            #[cfg(windows)]
            Way::Written(texture) => Some(texture.drawn()),
            #[cfg(windows)]
            Way::Shared(texture) => Some(texture.drawn()),
            #[cfg(target_family = "wasm")]
            Way::Read(_) => None,
        }
    }
}

impl Drop for MovingPicture {
    fn drop(&mut self) {
        match self.way {
            Way::Plain(texture) => texture.remove(),
            // They do so themselves.
            #[cfg(windows)]
            Way::Written(_) | Way::Shared(_) => {}
            #[cfg(target_family = "wasm")]
            Way::Read(_) => {}
        }
    }
}

pub(crate) fn in_pixels((width, height): (u32, u32)) -> Size<DevicePixels> {
    Size { width: DevicePixels(width as i32), height: DevicePixels(height as i32) }
}
