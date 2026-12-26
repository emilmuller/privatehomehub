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

use super::{gpu, gpu::Texture, offers::Source};
use crate::{Gpu, Result, VideoError};

/// Films a screen or a window for as long as it exists. Windows draws a border around what others can see.
pub struct Screen {
    id: String,
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    device: IDirect3DDevice,
    news: mpsc::Receiver<()>,
    size: SizeInt32,
    started: Option<i64>,
}

impl Screen {
    /// Never call this before the person has chosen to share this, by the id of an [`Offer`](crate::Offer).
    pub fn open(gpu: &Gpu, id: &str) -> Result<Self> {
        gpu::begin()?;
        let source = Source::find(id).ok_or(VideoError::Gone)?;
        source.unfold();
        let maker = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: Windows reported both just now, and returns an error if it is gone already.
        let item: GraphicsCaptureItem = unsafe {
            match source {
                Source::Monitor(monitor) => maker.CreateForMonitor(monitor)?,
                Source::Window(window) => maker.CreateForWindow(window)?,
            }
        };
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
        let (tell, news) = mpsc::sync_channel(1);
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            _ = tell.try_send(());
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        session.StartCapture()?;
        Ok(Self { id: id.to_owned(), session, pool, device, news, size, started: None })
    }

    /// The newest picture, or none if nothing on the screen has changed for so long. [`VideoError::Gone`] once the
    /// window was closed or the screen unplugged.
    pub fn wait(&mut self, wait: Duration) -> Result<Option<(Duration, Texture)>> {
        if self.news.recv_timeout(wait).is_err() {
            return if Source::find(&self.id).is_some() { Ok(None) } else { Err(VideoError::Gone) };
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
