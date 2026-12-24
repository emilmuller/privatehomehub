use std::{sync::mpsc, time::Duration};

use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::{
            Direct3D11::ID3D11Texture2D,
            Dxgi::IDXGIDevice,
            Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW},
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{BOOL, Interface, factory},
};

use super::{gpu, gpu::Texture};
use crate::{Choice, Gpu, Result, VideoError};

fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn found(monitor: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> BOOL {
        // SAFETY: `all` is the list below, which lives until every monitor was reported.
        unsafe { (*(all.0 as *mut Vec<HMONITOR>)).push(monitor) };
        true.into()
    }
    let mut all: Vec<HMONITOR> = Vec::new();
    // SAFETY: the list lives longer than the call.
    unsafe {
        _ = EnumDisplayMonitors(None, None, Some(found), LPARAM(&raw mut all as isize));
    }
    all
}

fn name(monitor: HMONITOR) -> Option<String> {
    let mut about = MONITORINFOEXW::default();
    about.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: the size says that there is room for the name.
    unsafe { GetMonitorInfoW(monitor, (&raw mut about).cast::<MONITORINFO>()) }.as_bool().then(|| {
        let text = String::from_utf16_lossy(&about.szDevice);
        text.trim_end_matches('\0').to_owned()
    })
}

/// All screens of the computer.
pub fn screens() -> Vec<Choice> {
    let name = |(n, monitor)| Some(Choice { id: name(monitor)?, name: format!("Screen {}", n + 1) });
    monitors().into_iter().enumerate().filter_map(name).collect()
}

/// Films a screen for as long as it exists. Windows draws a border around what others can see.
pub struct Screen {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    device: IDirect3DDevice,
    news: mpsc::Receiver<()>,
    size: SizeInt32,
    started: Option<i64>,
}

impl Screen {
    /// Never call this before the person has chosen to share this screen.
    pub fn open(gpu: &Gpu, id: &str) -> Result<Self> {
        gpu::begin()?;
        let monitor = monitors().into_iter().find(|monitor| name(*monitor).as_deref() == Some(id));
        let monitor = monitor.ok_or(VideoError::None)?;
        // SAFETY: the monitor was reported by Windows just now, and an error is returned if it is gone already.
        let item: GraphicsCaptureItem =
            unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(monitor)? };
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
        let (tell, news) = mpsc::sync_channel(1);
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            _ = tell.try_send(());
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(item)?;
        session.StartCapture()?;
        Ok(Self { session, pool, device, news, size, started: None })
    }

    /// The newest picture, or none if nothing on the screen has changed for so long.
    pub fn wait(&mut self, wait: Duration) -> Result<Option<(Duration, Texture)>> {
        if self.news.recv_timeout(wait).is_err() {
            return Ok(None);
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
