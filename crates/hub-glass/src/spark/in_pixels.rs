//! Draws the icon by itself, for what isn't drawn by gpui, such as the field on the taskbar of Windows.
#![allow(unsafe_code)]

use std::time::Instant;

use anyhow::{Context as _, Result};
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::D3D_DRIVER_TYPE_WARP,
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    },
};

use super::{Painter, Spark};

/// A square that the icon is drawn into. The processor does it: these are few pixels, and asking the graphics card for
/// them again would take longer than that and keep it awake.
pub struct Pixels {
    side: u32,
    context: ID3D11DeviceContext,
    picture: ID3D11Texture2D,
    target: ID3D11RenderTargetView,
    /// The same picture, where the processor may read it.
    copy: ID3D11Texture2D,
    painter: Painter,
}

// SAFETY: nothing of Direct3D 11 belongs to a thread. Only its context must not be used by two at the same time, and it
// belongs to this alone, which can be sent but not shared.
unsafe impl Send for Pixels {}

impl Pixels {
    /// A square with so many pixels on each side, for the icon and its glow. That is [`REACH`](super::REACH) times as large
    /// as the icon.
    pub fn new(side: u32) -> Result<Self> {
        // SAFETY: Direct3D reads what it is given during the calls only, and writes into something that is there.
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context("no device")?;
            let about = D3D11_TEXTURE2D_DESC {
                Width: side,
                Height: side,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut picture = None;
            device.CreateTexture2D(&about, None, Some(&mut picture))?;
            let picture = picture.context("no picture")?;
            let mut target = None;
            device.CreateRenderTargetView(&picture, None, Some(&mut target))?;
            let about = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..about
            };
            let mut copy = None;
            device.CreateTexture2D(&about, None, Some(&mut copy))?;
            let both_sides =
                D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ..Default::default() };
            let mut rasterizer = None;
            device.CreateRasterizerState(&both_sides, Some(&mut rasterizer))?;

            let context = context.context("no context")?;
            context.RSSetState(rasterizer.as_ref());
            let long = side as f32;
            let whole = D3D11_VIEWPORT { Width: long, Height: long, MaxDepth: 1., ..Default::default() };
            context.RSSetViewports(Some(&[whole]));
            Ok(Self {
                side,
                context,
                picture,
                target: target.context("nothing to draw on")?,
                copy: copy.context("no copy")?,
                painter: Painter::default(),
            })
        }
    }

    /// Draws the icon as it is now, row by row from the top. The colours are blue, green, red and opacity, and multiplied
    /// with that, as the windows of Windows want them.
    pub fn draw(&mut self, spark: &mut Spark, into: &mut Vec<[u8; 4]>) -> Result<()> {
        let long = self.side as f32;
        let whole = [0., 0., long, long];
        let drawn = spark.draw(whole, whole, 1., Instant::now());
        into.clear();
        // SAFETY: everything that is handed to Direct3D here lives until the call is over. What it maps has as many rows as
        // the picture, each as long as it says and at least as long as those of the picture, until it is given back.
        unsafe {
            self.context.OMSetRenderTargets(Some(&[Some(self.target.clone())]), None);
            self.context.ClearRenderTargetView(&self.target, &[0.; 4]);
            self.painter.paint(&self.context, (long, long), [drawn])?;
            self.context.CopyResource(&self.copy, &self.picture);
            let mut read = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.copy, 0, D3D11_MAP_READ, 0, Some(&mut read))?;
            for row in 0..self.side {
                let row = read.pData.cast::<u8>().add((row * read.RowPitch) as usize);
                let row = std::slice::from_raw_parts(row.cast::<[u8; 4]>(), self.side as usize);
                // On something dark the glow adds a little light to it, which such a window can't.
                let whole = |&[blue, green, red, opacity]: &[u8; 4]| {
                    [blue.min(opacity), green.min(opacity), red.min(opacity), opacity]
                };
                into.extend(row.iter().map(whole));
            }
            self.context.Unmap(&self.copy, 0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Look, Mood};
    use super::*;

    #[test]
    fn there_is_an_icon_with_nothing_around_it() {
        const SIDE: u32 = 46;
        let look = Look { colors: [[[0.2, 0.4, 0.9]; 2]; 3], is_dark: true, has_picture: false, is_still: false };
        let (mut spark, mut pixels) = (Spark::new(look), Vec::new());
        let mut canvas = Pixels::new(SIDE).unwrap();
        for mood in [Mood::Resting, Mood::Thinking] {
            spark.turn_to(mood);
            canvas.draw(&mut spark, &mut pixels).unwrap();
            assert_eq!(pixels.len(), (SIDE * SIDE) as usize);
            assert_eq!(pixels[0][3], 0);
            assert!(pixels.iter().any(|pixel| pixel[3] == 255));
            // Blue comes first, and no color is stronger than the opacity.
            assert!(pixels.iter().all(|[blue, _, red, opacity]| blue <= opacity && red <= blue));
        }
    }
}
