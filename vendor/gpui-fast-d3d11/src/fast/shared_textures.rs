// Added by Private Home Hub, see ../../CHANGES.md.
//! Textures that another device on the same graphics card writes, such as a Direct3D 12 one that draws a scene.
//!
//! The renderer samples what the other device has drawn, so not a single pixel goes through the memory of the computer.
//! `gpui-fast-wgpu` has this for its own context (`WgpuContext::create_dynamic_texture`), but on Windows gpui draws with
//! Direct3D 11.
//!
//! There are a few sheets that take turns behind one [`DynamicTexture`]. The other device draws on one that nobody looks
//! at, waits until the graphics card is done with it, and then the thread of the window calls [`SharedTexture::show`].
//! The sheet that was shown until then is free when the frames that used it are done, which [`Sheets::wait`] tells.

use std::{
    os::windows::io::{FromRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result, bail, ensure};
use gpui::{DevicePixels, DynamicTexture, Size, Window};
use windows::{
    Win32::{
        Foundation::{CloseHandle, GENERIC_ALL, HANDLE, WAIT_OBJECT_0},
        Graphics::{
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_FENCE_FLAG_NONE,
                D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence,
                ID3D11ShaderResourceView, ID3D11Texture2D,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice, IDXGIResource1,
            },
        },
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::{Interface, PCWSTR},
};

use super::dynamic_textures;

/// What the graphics card that draws the windows is called. `DirectXRenderer::gpu_specs` also asks for the version of the
/// driver, which Windows may have to load for it, while the window waits.
pub fn card_name() -> Result<String> {
    let (device, _) = dynamic_textures::device()?;
    let about = unsafe { device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
    let length = about.Description.iter().position(|letter| *letter == 0).unwrap_or(about.Description.len());
    Ok(String::from_utf16_lossy(&about.Description[..length]))
}

/// One picture for the window, and the sheets on which the other device draws it. Belongs to the thread of the window.
pub struct SharedTexture {
    texture: DynamicTexture,
    device: ID3D11Device,
    context: ID3D11DeviceContext4,
    sheets: Vec<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    shown: Option<usize>,
    fence: ID3D11Fence,
    /// What the fence says when the frames until now are done.
    turn: u64,
    /// For each sheet, what the fence has to say before somebody may draw on it.
    free: Arc<[AtomicU64]>,
    drawn: Arc<AtomicU64>,
}

/// Tells the other device when a sheet is free. It can go to another thread.
#[derive(Clone)]
pub struct Sheets {
    fence: ID3D11Fence,
    free: Arc<[AtomicU64]>,
}

// A fence is only a number that the graphics card counts up, and Direct3D lets every thread ask for it.
unsafe impl Send for Sheets {}
unsafe impl Sync for Sheets {}

/// The sheets before the window has them. It takes a while to make large ones, so that can happen on any thread:
/// Direct3D 11 lets all of them make textures at the same time, and only the context belongs to the window.
pub struct NewSheets {
    size: Size<DevicePixels>,
    device: ID3D11Device,
    textures: Vec<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    sheets: Sheets,
}

// Nothing here belongs to a thread, see above.
unsafe impl Send for NewSheets {}

impl NewSheets {
    /// Sheets for a BGRA8 picture of this size, on the graphics card that draws the windows. Fails on versions of
    /// Windows 10 from before 2017, and while there is no window.
    pub fn new(size: Size<DevicePixels>, count: usize) -> Result<Self> {
        ensure!(count > 1, "one sheet is shown while the other device draws on another");
        let (device, _) = dynamic_textures::device()?;
        let mut fence = None;
        let newer: ID3D11Device5 = device.cast().context("this version of Windows has no fences")?;
        unsafe { newer.CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence) }?;
        let fence = fence.context("the device returned no fence")?;
        let textures = (0..count).map(|_| sheet(&device, size)).collect::<Result<Vec<_>>>()?;
        let free = textures.iter().map(|_| AtomicU64::new(0)).collect();
        Ok(Self { size, device, textures, sheets: Sheets { fence, free } })
    }

    /// One for each sheet, for `ID3D12Device::OpenSharedHandle`. The sheets live for as long as either side has them.
    pub fn handles(&self) -> Result<Vec<OwnedHandle>> {
        let handle = |(texture, _): &(ID3D11Texture2D, _)| -> Result<OwnedHandle> {
            let resource: IDXGIResource1 = texture.cast()?;
            let handle = unsafe { resource.CreateSharedHandle(None, GENERIC_ALL.0, PCWSTR::null()) }?;
            Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
        };
        self.textures.iter().map(handle).collect()
    }

    pub fn sheets(&self) -> Sheets {
        self.sheets.clone()
    }

    pub fn size(&self) -> Size<DevicePixels> {
        self.size
    }
}

impl SharedTexture {
    /// Brings the sheets into the window. Call it on its thread.
    pub fn new(new: NewSheets) -> Result<Self> {
        let NewSheets { size, device, textures, sheets: Sheets { fence, free } } = new;
        let (_, context) = dynamic_textures::device()?;
        let context = context.cast().context("this version of Windows has no fences")?;
        let texture = DynamicTexture::new_gpu(size)?;
        let drawn = Arc::new(AtomicU64::new(0));
        Ok(Self { texture, device, context, sheets: textures, shown: None, fence, turn: 0, free, drawn })
    }

    /// What to paint in the window. It shows nothing before the first [`Self::show`].
    pub fn texture(&self) -> DynamicTexture {
        self.texture
    }

    /// Shows what is on this sheet from the next frame on. The other device has to be done with it. The window draws no
    /// element again for it, and only puts its last frame together with the new picture. Fails when the graphics card was
    /// reset, and then it takes a new `SharedTexture`.
    pub fn show(&mut self, sheet: usize, window: &mut Window) -> Result<()> {
        let (device, _) = dynamic_textures::device()?;
        ensure!(device == self.device, "the graphics card was reset");
        if let Some(before) = self.shown.replace(sheet).filter(|before| *before != sheet) {
            // Every frame that shows it is on its way to the graphics card already, so all of them come before this.
            self.turn += 1;
            unsafe { self.context.Signal(&self.fence, self.turn) }.context("the graphics card counts no further")?;
            self.free[before].store(self.turn, Ordering::Release);
        }
        let (texture, view) = self.sheets.get(sheet).context("there is no such sheet")?;
        let gpu = (texture.clone(), view.clone());
        dynamic_textures::put(self.texture, gpu, &self.drawn);
        window.refresh_dynamic_texture(self.texture)
    }

    /// How many frames have shown it. It stops to count when it is not in the window any more.
    pub fn drawn(&self) -> u64 {
        self.drawn.load(Ordering::Relaxed)
    }
}

impl Drop for SharedTexture {
    fn drop(&mut self) {
        dynamic_textures::take(self.texture);
        self.texture.remove();
    }
}

impl Sheets {
    /// Waits until no frame shows this sheet any more. It must not be the one that is shown now.
    pub fn wait(&self, sheet: usize) -> Result<()> {
        /// A graphics card that needs longer than this for a frame has other problems.
        const LONGEST: Duration = Duration::from_millis(500);
        let turn = self.free.get(sheet).context("there is no such sheet")?.load(Ordering::Acquire);
        if unsafe { self.fence.GetCompletedValue() } >= turn {
            return Ok(());
        }
        let event = Event(unsafe { CreateEventW(None, false, false, PCWSTR::null()) }?);
        unsafe { self.fence.SetEventOnCompletion(turn, event.0) }?;
        if unsafe { WaitForSingleObject(event.0, LONGEST.as_millis() as u32) } != WAIT_OBJECT_0 {
            bail!("a frame takes too long");
        }
        Ok(())
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        _ = unsafe { CloseHandle(self.0) };
    }
}

fn sheet(device: &ID3D11Device, size: Size<DevicePixels>) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let shared = D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.width.0.max(1) as u32,
        Height: size.height.0.max(1) as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: shared as u32,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.context("creating a shared texture")?;
    let texture = texture.context("the device returned no shared texture")?;
    let view = dynamic_textures::create_view(device, &texture)?;
    Ok((texture, view))
}
