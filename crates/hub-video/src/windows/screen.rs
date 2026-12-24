use std::{sync::mpsc, time::Duration};

use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Graphics::{Direct3D11::ID3D11Texture2D, Dxgi::IDXGIDevice},
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Interface, factory},
};

use super::{
    gpu,
    gpu::Texture,
    offers::{Source, find},
};
use crate::{Gpu, Result, VideoError};

/// Films a screen or a window for as long as this exists. Windows draws a border around what others can see.
pub struct Screen {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    device: IDirect3DDevice,
    news: mpsc::Receiver<News>,
    size: SizeInt32,
    started: Option<i64>,
}

enum News {
    Picture,
    /// The window was closed, or the screen was unplugged.
    Gone,
}

impl Screen {
    /// Never call this before the person has chosen to share this, one of [`offers`](crate::offers).
    pub fn open(gpu: &Gpu, id: &str) -> Result<Self> {
        gpu::begin()?;
        let source = find(id).ok_or(VideoError::None)?;
        let maker = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: Windows reported both just now, and returns an error if it is gone already.
        let item: GraphicsCaptureItem = unsafe {
            match source {
                Source::Monitor(monitor) => maker.CreateForMonitor(monitor)?,
                Source::Window(window) => maker.CreateForWindow(window)?,
            }
        };
        Self::of(gpu, &item)
    }

    /// Something the person picked in the window that Windows has for it: a screen or the window of an app.
    pub fn of(gpu: &Gpu, item: &GraphicsCaptureItem) -> Result<Self> {
        // SAFETY: only wraps the device in another interface.
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>()?)?.cast()? };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        // Room for one picture and for the end.
        let (tell, news) = mpsc::sync_channel(2);
        let ends = tell.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            _ = tell.try_send(News::Picture);
            Ok(())
        }))?;
        item.Closed(&TypedEventHandler::new(move |_, _| {
            _ = ends.send(News::Gone);
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(item)?;
        session.StartCapture()?;
        Ok(Self { session, pool, device, news, size, started: None })
    }

    /// The newest picture, or none if nothing on the screen has changed for so long.
    pub fn wait(&mut self, wait: Duration) -> Result<Option<(Duration, Texture)>> {
        match self.news.recv_timeout(wait) {
            Ok(News::Picture) => {}
            Ok(News::Gone) => return Err(VideoError::Gone),
            Err(_) => return Ok(None),
        }
        let mut newest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        let Some(frame) = newest else { return Ok(None) };
        let time = frame.SystemRelativeTime()?.Duration;
        let at = Duration::from_nanos((time - *self.started.get_or_insert(time)).max(0) as u64 * 100);
        // SAFETY: a plain question for the texture behind the surface.
        let texture: ID3D11Texture2D =
            unsafe { frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
        let size = frame.ContentSize()?;
        let mut picture = Texture::new(texture, 0);
        picture.width = picture.width.min(size.Width.max(1) as u32);
        picture.height = picture.height.min(size.Height.max(1) as u32);
        picture.frame = Some(frame);
        if (size.Width, size.Height) != (self.size.Width, self.size.Height) {
            self.size = size;
            self.pool.Recreate(&self.device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
        }
        Ok(Some((at, picture)))
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        _ = self.session.Close();
        _ = self.pool.Close();
    }
}
