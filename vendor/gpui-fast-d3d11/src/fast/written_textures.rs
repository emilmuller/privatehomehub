// Added by Private Home Hub, see ../../CHANGES.md.
//! Pictures that this program writes again and again, such as the frames of a video.
//!
//! [`Window::update_dynamic_texture`] marks the window for a full redraw, so every element in it is laid out and painted
//! again for each frame of a video. Nothing about them has changed, so a [`WrittenTexture`] only puts the last frame of
//! the window together with the new picture, as [`super::shared_textures`] does.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use anyhow::{Context as _, Result, ensure};
use gpui::{DevicePixels, DynamicTexture, Size, Window};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D};

use super::dynamic_textures;

/// A BGRA8 picture that changes. Belongs to the thread of the window.
pub struct WrittenTexture {
    texture: DynamicTexture,
    device: ID3D11Device,
    size: Size<DevicePixels>,
    sheet: (ID3D11Texture2D, ID3D11ShaderResourceView),
    drawn: Arc<AtomicU64>,
}

impl WrittenTexture {
    pub fn new(size: Size<DevicePixels>, bytes: &[u8], bytes_per_row: u32) -> Result<Self> {
        let (device, _) = dynamic_textures::device()?;
        let texture = dynamic_textures::create_texture_2d(&device, size)?;
        let view = dynamic_textures::create_view(&device, &texture)?;
        let texture_of_gpui = DynamicTexture::new_gpu(size)?;
        let sheet = (texture, view);
        let this = Self { texture: texture_of_gpui, device, size, sheet, drawn: Arc::default() };
        this.upload(bytes, bytes_per_row)?;
        dynamic_textures::put(this.texture, this.sheet.clone(), &this.drawn);
        Ok(this)
    }

    /// What to paint in the window.
    pub fn texture(&self) -> DynamicTexture {
        self.texture
    }

    /// Shows this from the next frame on. Fails when the graphics card was reset, and then it takes a new one.
    pub fn write(&mut self, bytes: &[u8], bytes_per_row: u32, window: &mut Window) -> Result<()> {
        self.upload(bytes, bytes_per_row)?;
        window.refresh_dynamic_texture(self.texture)
    }

    /// How many frames have shown it.
    pub fn drawn(&self) -> u64 {
        self.drawn.load(Ordering::Relaxed)
    }

    fn upload(&self, bytes: &[u8], bytes_per_row: u32) -> Result<()> {
        let (device, context) = dynamic_textures::device()?;
        ensure!(device == self.device, "the graphics card was reset");
        let (row, stride) = (self.size.width.0 as usize * 4, bytes_per_row as usize);
        let lines = self.size.height.0 as usize;
        let needed = stride.checked_mul(lines - 1).and_then(|before| before.checked_add(row));
        let needed = needed.context("the picture is too large")?;
        ensure!(stride >= row && bytes.len() >= needed, "the picture is smaller than it says");
        // Direct3D reads what `needed` says and not a byte more: the last line has no end that nobody sees.
        unsafe { context.UpdateSubresource(&self.sheet.0, 0, None, bytes.as_ptr().cast(), bytes_per_row, 0) };
        Ok(())
    }
}

impl Drop for WrittenTexture {
    fn drop(&mut self) {
        dynamic_textures::take(self.texture);
        self.texture.remove();
    }
}
