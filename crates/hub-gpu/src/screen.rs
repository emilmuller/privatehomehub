//! A window of its own that shows pictures as soon as they are painted, such as the wallpaper.

use std::num::NonZeroIsize;

use anyhow::{Result, bail};
use wgpu::{
    CompositeAlphaMode, CurrentSurfaceTexture, PresentMode, SurfaceConfiguration, SurfaceTargetUnsafe, TextureUsages,
    rwh::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle},
};

use crate::{COLOUR, Gpu, Paper};

/// It only belongs to the graphics card that made it.
pub struct Screen {
    surface: wgpu::Surface<'static>,
    size: (u32, u32),
}

/// The next picture of a window.
pub struct Sheet {
    paper: Paper,
    texture: wgpu::SurfaceTexture,
}

impl Gpu {
    /// Fills a window of Windows with pictures of this size.
    ///
    /// # Safety
    /// The window has to belong to this program, and to be open until the screen is gone.
    #[expect(unsafe_code, reason = "nobody but the caller knows how long the window is there")]
    pub unsafe fn screen(&self, window: NonZeroIsize, size: (u32, u32)) -> Result<Screen> {
        let target = SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::Win32(Win32WindowHandle::new(window)),
        };
        // SAFETY: that is what this asks for as well.
        let surface = unsafe { self.instance.create_surface_unsafe(target) }?;
        let screen = Screen { surface, size };
        screen.begin(self);
        self.finish()?;
        Ok(screen)
    }
}

impl Screen {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    fn begin(&self, gpu: &Gpu) {
        let (width, height) = self.size;
        let settings = SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_DST,
            format: COLOUR,
            color_space: Default::default(),
            width,
            height,
            present_mode: PresentMode::Fifo,
            // Nobody waits for an answer to a click here, and more sheets would only take memory.
            desired_maximum_frame_latency: 1,
            alpha_mode: CompositeAlphaMode::Auto,
            view_formats: vec![],
        };
        self.surface.configure(&gpu.device, &settings);
    }

    /// The sheet for the next picture. Now and then there is none, and nobody misses a single picture.
    pub fn sheet(&self, gpu: &Gpu) -> Result<Option<Sheet>> {
        let mut has_begun_again = false;
        loop {
            match self.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(texture) | CurrentSurfaceTexture::Suboptimal(texture) => {
                    return Ok(Some(Sheet { paper: Paper::of_screen(texture.texture.clone()), texture }));
                }
                CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return Ok(None),
                CurrentSurfaceTexture::Outdated if !std::mem::replace(&mut has_begun_again, true) => self.begin(gpu),
                CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Validation => {
                    gpu.finish()?;
                    bail!("the window can't show any pictures");
                }
            }
        }
    }
}

impl Sheet {
    pub fn paper(&self) -> &Paper {
        &self.paper
    }

    /// Shows what is painted on it as soon as the graphics card is done, which [`Gpu::finish`] waits for.
    pub fn show(self, gpu: &Gpu) {
        drop(self.paper);
        gpu.queue.present(self.texture);
    }
}
