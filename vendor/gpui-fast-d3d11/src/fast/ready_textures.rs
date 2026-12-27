// Added by Private Home Hub, see ../../CHANGES.md.
//! Pictures whose texture is there before a window paints them.
//!
//! The atlas copies a picture to the graphics card when a window paints it for the first time, and the window waits for
//! that. For one that fills the window it takes several milliseconds. After 12 pieces of 640 by 640 pixels, the atlas even
//! waits until the graphics card has read the first of them.
//!
//! Direct3D 11 lets every thread make textures, and takes what is on them at the same time. So whoever makes a picture in
//! the background calls [`make_ready`] there, and the atlas finds the texture here when a window paints the picture. A
//! texture stays for as long as its picture, so it is also there for the second window, and when the picture comes back
//! into view after a while.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Weak},
};

use anyhow::{Context as _, Result, ensure};
use gpui::{DevicePixels, RenderImage, Size};
use parking_lot::Mutex;
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_IMMUTABLE,
        ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D,
    },
    Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
};

use super::{atlas_pool::check_length, dynamic_textures};

/// In bytes. With more than this, those that no window has painted for the longest time go. They can still be painted,
/// but then a window waits for them.
const ROOM: usize = 320 << 20;
/// Pictures that are no wider and no higher than this are quick to copy, and share a texture in the atlas.
const SMALL: i32 = 256;

type View = [Option<ID3D11ShaderResourceView>; 1];

struct Ready {
    picture: Weak<RenderImage>,
    size: Size<DevicePixels>,
    bytes: usize,
    device: ID3D11Device,
    texture: ID3D11Texture2D,
    view: View,
    used: u64,
}

// Every thread may hold a texture that nobody writes any more, and let go of it.
unsafe impl Send for Ready {}

/// By where the pixels of the picture are, because that is all the atlas gets to know about it.
#[derive(Default)]
struct All {
    ready: HashMap<usize, Ready>,
    clock: u64,
}

static ALL: LazyLock<Mutex<All>> = LazyLock::new(Mutex::default);

/// Brings a picture to the graphics card, so that no window has to wait for it. Call it in the background. Of a picture
/// that moves, this is only the first frame. Fails while there is no window, and then the picture is copied when a window
/// paints it.
pub fn make_ready(picture: &Arc<RenderImage>) -> Result<()> {
    let size = picture.size(0);
    if size.width.0.max(size.height.0) <= SMALL {
        return Ok(());
    }
    let pixels = picture.as_bytes(0).context("the picture is empty")?;
    let (device, _) = dynamic_textures::device()?;
    let place = pixels.as_ptr() as usize;
    if ALL.lock().find(place, size, &device).is_some() {
        return Ok(());
    }
    let (texture, view) = texture_of(pixels, size, &device)?;
    let picture = Arc::downgrade(picture);
    let gone = {
        let mut all = ALL.lock();
        all.clock += 1;
        let used = all.clock;
        all.ready.insert(place, Ready { picture, size, bytes: pixels.len(), device, texture, view, used });
        all.make_room()
    };
    // Outside of the lock, because it can take a moment.
    drop(gone);
    Ok(())
}

/// The texture of the picture with these pixels, if somebody made it ready.
pub(crate) fn find(pixels: &[u8], size: Size<DevicePixels>, device: &ID3D11Device) -> Option<(ID3D11Texture2D, View)> {
    ALL.lock().find(pixels.as_ptr() as usize, size, device)
}

/// Lets go of the textures whose pictures are gone. Called for every frame.
pub(crate) fn sweep() {
    // Somebody else has it at the moment? The next frame is soon.
    let Some(mut all) = ALL.try_lock() else { return };
    let gone = all.take_gone();
    drop(all);
    drop(gone);
}

/// Lets go of all of them, because the graphics card was reset or no window is left.
pub(crate) fn clear() {
    let all = std::mem::take(&mut ALL.lock().ready);
    drop(all);
}

impl All {
    fn find(&mut self, place: usize, size: Size<DevicePixels>, device: &ID3D11Device) -> Option<(ID3D11Texture2D, View)> {
        self.clock += 1;
        let ready = self.ready.get_mut(&place)?;
        // Without the picture, something else may be at the same place by now.
        if ready.picture.strong_count() == 0 || ready.size != size || ready.device != *device {
            return None;
        }
        ready.used = self.clock;
        Some((ready.texture.clone(), ready.view.clone()))
    }

    fn take_gone(&mut self) -> Vec<Ready> {
        self.ready.extract_if(|_, ready| ready.picture.strong_count() == 0).map(|(_, ready)| ready).collect()
    }

    fn make_room(&mut self) -> Vec<Ready> {
        let mut gone = self.take_gone();
        let mut bytes: usize = self.ready.values().map(|ready| ready.bytes).sum();
        while bytes > ROOM && self.ready.len() > 1 {
            let oldest = self.ready.iter().min_by_key(|(_, ready)| ready.used).map(|(place, _)| *place);
            let Some(ready) = oldest.and_then(|place| self.ready.remove(&place)) else { break };
            bytes -= ready.bytes;
            gone.push(ready);
        }
        gone
    }
}

fn texture_of(pixels: &[u8], size: Size<DevicePixels>, device: &ID3D11Device) -> Result<(ID3D11Texture2D, View)> {
    ensure!(check_length(size, 4, pixels).is_ok(), "the picture is smaller than it says");
    let about = D3D11_TEXTURE2D_DESC {
        Width: size.width.0 as u32,
        Height: size.height.0 as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let first = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: size.width.0 as u32 * 4,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    // SAFETY: there are as many pixels as `about` says, and Direct3D has copied them when this returns.
    unsafe { device.CreateTexture2D(&about, Some(&first), Some(&mut texture)) }?;
    let texture = texture.context("the device returned no texture")?;
    let mut view = None;
    // SAFETY: the texture was just made, for exactly this use.
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }?;
    Ok((texture, [view]))
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use gpui::{AtlasKey, PlatformAtlas as _, RenderImageParams};
    use image::{Frame, RgbaImage};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;

    use super::*;
    use crate::{
        directx_atlas::DirectXAtlas,
        fast::layers::tests::{create_device, read_back_bgra},
    };

    #[test]
    fn the_atlas_takes_what_is_ready_and_leaves_it_to_other_windows() -> Result<()> {
        let (device, context) = create_device(D3D_DRIVER_TYPE_WARP).context("there is no WARP device")?;
        dynamic_textures::init(&device, &context);
        let (device, context) = dynamic_textures::device()?;
        let pixels = RgbaImage::from_fn(700, 300, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        let picture = Arc::new(RenderImage::new(vec![Frame::new(pixels.clone())]));
        let making = picture.clone();
        std::thread::spawn(move || make_ready(&making)).join().expect("the other thread ends")?;

        let size = picture.size(0);
        let bytes = picture.as_bytes(0).expect("there is a frame");
        let (ready, _) = find(bytes, size, &device).expect("it is ready");
        let key = AtlasKey::Image(RenderImageParams { image_id: picture.id, frame_index: 0 });
        for _ in 0..2 {
            let atlas = DirectXAtlas::new(&device, &context);
            let tile = atlas.get_or_insert_with(key.clone(), &mut || Ok(Some((size, Cow::Borrowed(bytes)))))?;
            let tile = tile.expect("it fits");
            let painted = atlas.state.lock().backend.texture(tile.texture_id).expect("it is there").texture.clone();
            assert_eq!(painted, ready);
            assert_eq!(read_back_bgra(&device, &context, &painted)?.1, *pixels.as_raw());
            // It goes back to nobody, because another window may show it.
            atlas.remove(&key);
        }
        drop(ready);
        drop(picture);
        sweep();
        assert!(ALL.lock().ready.is_empty());
        Ok(())
    }
}
