//! Works on pictures that Direct3D 11 holds, which is what cameras and compressors use on Windows.
#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle, OwnedHandle};

use anyhow::{Context, Result};
use wgpu::hal::api::Dx12;
use windows::Win32::{
    Foundation::HANDLE,
    Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource},
};

use crate::Gpu;

/// Two pictures that the other side made: one to look at, and one to paint on.
pub struct Borrowed {
    pub picture: wgpu::Texture,
    pub onto: wgpu::Texture,
    fence: ID3D12Fence,
}

impl Gpu {
    /// The card with this number, because pictures can't move from one card to another.
    pub fn with_number(number: u64) -> Result<Self> {
        let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle();
        wanted.backends = wgpu::Backends::DX12;
        let all = pollster::block_on(wgpu::Instance::new(wanted).enumerate_adapters(wgpu::Backends::DX12));
        let is_it = |adapter: &wgpu::Adapter| {
            // SAFETY: only asks the adapter for its number.
            let about = unsafe { adapter.as_hal::<Dx12>().map(|adapter| adapter.raw_adapter().GetDesc()) };
            about.is_some_and(|about| {
                about.is_ok_and(|about| {
                    let card = about.AdapterLuid;
                    u64::from(card.HighPart as u32) << 32 | u64::from(card.LowPart) == number
                })
            })
        };
        Self::of(all.iter().find(|adapter| is_it(adapter)).context("the graphics card has no Direct3D 12")?)
    }
}

impl Borrowed {
    /// Opens what the other side lends. Both pictures have this size, and their colours begin with blue.
    pub fn open(
        gpu: &Gpu,
        (width, height): (u32, u32),
        [picture, onto, fence]: [&OwnedHandle; 3],
    ) -> Result<Self> {
        let texture = |handle: &OwnedHandle, usage| -> Result<wgpu::Texture> {
            let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            let format = wgpu::TextureFormat::Bgra8Unorm;
            let mut resource: Option<ID3D12Resource> = None;
            // SAFETY: the handle is one of a texture with this size and format. Whoever made it keeps it in the common
            // state, which is what is said here as well, and has filled it before anything is read.
            unsafe {
                let device = gpu.device.as_hal::<Dx12>().context("not Direct3D 12")?;
                device.raw_device().OpenSharedHandle(HANDLE(handle.as_raw_handle()), &mut resource)?;
                let texture = wgpu::hal::dx12::Device::texture_from_raw(
                    resource.context("no texture")?,
                    format,
                    wgpu::TextureDimension::D2,
                    size,
                    1,
                    1,
                    None,
                );
                let about = wgpu::TextureDescriptor {
                    label: None,
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                };
                Ok(gpu.device.create_texture_from_hal::<Dx12>(texture, &about, wgpu::TextureUses::PRESENT, true))
            }
        };
        let mut opened: Option<ID3D12Fence> = None;
        // SAFETY: the handle is one of a fence.
        unsafe {
            let device = gpu.device.as_hal::<Dx12>().context("not Direct3D 12")?;
            device.raw_device().OpenSharedHandle(HANDLE(fence.as_raw_handle()), &mut opened)?;
        }
        Ok(Self {
            picture: texture(picture, wgpu::TextureUsages::TEXTURE_BINDING)?,
            onto: texture(onto, wgpu::TextureUsages::RENDER_ATTACHMENT)?,
            fence: opened.context("no fence")?,
        })
    }

    /// Makes the card begin with the next work only when the other side is done, and say so when it is done itself.
    pub fn take_turn(&self, gpu: &Gpu, begin: u64, done: u64) -> Result<()> {
        // SAFETY: only adds two entries to the lists of the queue.
        let queue = unsafe { gpu.queue.as_hal::<Dx12>() }.context("not Direct3D 12")?;
        queue.add_wait_fence(self.fence.clone(), begin);
        queue.add_signal_fence(self.fence.clone(), done);
        Ok(())
    }
}
