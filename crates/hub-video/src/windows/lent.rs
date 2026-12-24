use std::os::windows::io::{FromRawHandle, OwnedHandle};

use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIResource1},
        },
    },
    core::{Interface, PCWSTR},
};

use super::gpu::{Gpu, Texture};
use crate::{Result, VideoError};

const ALL: u32 = 0x1000_0000;

/// Lends pictures to Direct3D 12, which can count with them much better, and takes back what it made of them. Pictures
/// stay on the graphics card, and the processor waits for nothing: each side only tells the card how far the other one
/// has to be before it goes on.
pub struct Lent {
    gpu: Gpu,
    context: ID3D11DeviceContext4,
    given: Texture,
    made: Texture,
    fence: ID3D11Fence,
    done: u64,
}

/// What the other side opens, once.
pub struct Handles {
    pub given: OwnedHandle,
    pub made: OwnedHandle,
    pub fence: OwnedHandle,
}

/// When the other side may begin with a picture, and what it says when it is done.
#[derive(Debug, Clone, Copy)]
pub struct Turn {
    pub begin: u64,
    pub done: u64,
}

// SAFETY: as for the graphics card itself, which is told to let several threads use it.
unsafe impl Send for Lent {}

impl Lent {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Result<(Self, Handles)> {
        let shared = D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED;
        let texture = || gpu.texture_for(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, false, shared);
        let (given, made) = (texture()?, texture()?);
        // SAFETY: plain calls whose results are checked. Each handle is new and belongs to nobody else.
        unsafe {
            let mut fence: Option<ID3D11Fence> = None;
            gpu.device.cast::<ID3D11Device5>()?.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence)?;
            let fence = fence.ok_or(VideoError::None)?;
            let owned = |handle: HANDLE| OwnedHandle::from_raw_handle(handle.0);
            let handle = |texture: &Texture| {
                texture.texture.cast::<IDXGIResource1>()?.CreateSharedHandle(None, ALL, PCWSTR::null()).map(owned)
            };
            let handles = Handles {
                given: handle(&given)?,
                made: handle(&made)?,
                fence: fence.CreateSharedHandle(None, ALL, PCWSTR::null()).map(owned)?,
            };
            Ok((Self { gpu: gpu.clone(), context: gpu.context.cast()?, given, made, fence, done: 0 }, handles))
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.given.width, self.given.height)
    }

    /// Gives a picture away. It is copied, because the camera needs its own back.
    pub fn give(&mut self, picture: &Texture) -> Result<Turn> {
        self.gpu.convert_onto(picture, &self.given)?;
        let turn = Turn { begin: self.done + 1, done: self.done + 2 };
        self.done = turn.done;
        // SAFETY: plain calls. Without the flush, the card might not even begin before the next picture.
        unsafe {
            self.context.Signal(&self.fence, turn.begin)?;
            self.context.Flush();
        }
        Ok(turn)
    }

    /// What the other side makes, or will have made by the time the card gets to it. Only good until the next picture.
    pub fn take(&self, turn: Turn) -> Result<Texture> {
        // SAFETY: only makes the card wait. The other side has promised to say that it is done.
        unsafe { self.context.Wait(&self.fence, turn.done)? };
        Ok(self.made.clone())
    }
}
