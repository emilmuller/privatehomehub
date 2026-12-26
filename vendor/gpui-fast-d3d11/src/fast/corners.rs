//! Rounds the corners of a window that is made of glass. `hub_glass` lies below what the window draws and knows how round
//! it is.

use anyhow::Result;
use windows::Win32::Graphics::DirectComposition::DCOMPOSITION_BORDER_MODE_SOFT;

use crate::directx_renderer::DirectComposition;

/// How large the window was and how round, when its corners were cut the last time.
#[derive(Default)]
pub(crate) struct Corners((u32, u32, f32));

impl Corners {
    /// Cuts them if something has changed. `radius` is in pixels, and 0 leaves the window as it is.
    pub(crate) fn fit(&mut self, composition: &DirectComposition, width: u32, height: u32, radius: f32) -> Result<()> {
        let now = (width, height, radius);
        if self.0 == now || (radius == 0.0 && self.0.2 == 0.0) {
            return Ok(());
        }
        self.0 = now;
        let visual = &composition.comp_visual;
        // SAFETY: all of these belong to the window that is drawn, and nobody else uses them now.
        unsafe {
            let clip = composition.comp_device.CreateRectangleClip()?;
            // Without a side it would begin far outside of the window, and its corners would be there, too.
            clip.SetLeft2(0.0)?;
            clip.SetTop2(0.0)?;
            clip.SetRight2(width as f32)?;
            clip.SetBottom2(height as f32)?;
            clip.SetTopLeftRadiusX2(radius)?;
            clip.SetTopLeftRadiusY2(radius)?;
            clip.SetTopRightRadiusX2(radius)?;
            clip.SetTopRightRadiusY2(radius)?;
            clip.SetBottomLeftRadiusX2(radius)?;
            clip.SetBottomLeftRadiusY2(radius)?;
            clip.SetBottomRightRadiusX2(radius)?;
            clip.SetBottomRightRadiusY2(radius)?;
            visual.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT)?;
            visual.SetClip(&clip)?;
            composition.comp_device.Commit()?;
        }
        Ok(())
    }
}
