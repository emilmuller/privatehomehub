use std::{mem::ManuallyDrop, sync::OnceLock};

use windows::{
    Graphics::Capture::Direct3D11CaptureFrame,
    Win32::{
        Foundation::{E_ACCESSDENIED, HMODULE, LUID, RECT},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice},
        },
        Media::MediaFoundation::*,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx},
            LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        },
    },
    core::{Interface, PCWSTR, w},
};

use crate::{Image, Result, VideoError};

impl From<windows::core::Error> for VideoError {
    fn from(error: windows::core::Error) -> Self {
        match error.code() {
            E_ACCESSDENIED => Self::NotAllowed,
            MF_E_HW_MFT_FAILED_START_STREAMING | MF_E_TOPO_CODEC_NOT_FOUND => Self::None,
            _ => Self::System(error.to_string()),
        }
    }
}

/// What Media Foundation is made of. The app only loads it here, because some editions of Windows do not have it.
const PARTS: [PCWSTR; 3] = [w!("mfplat.dll"), w!("mf.dll"), w!("mfreadwrite.dll")];

/// Every thread that uses Media Foundation calls this first. Nothing else of it may be used if this fails.
pub fn begin() -> Result<()> {
    static START: OnceLock<bool> = OnceLock::new();
    // SAFETY: neither needs anything but the names, which are constants. Starting COM twice on a thread is allowed and
    // only counts up. What was loaded stays for as long as the program runs.
    let works = unsafe {
        _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        *START.get_or_init(|| {
            let load = |part: PCWSTR| LoadLibraryExW(part, None, LOAD_LIBRARY_SEARCH_SYSTEM32).map(drop);
            let start = || PARTS.into_iter().try_for_each(load).and_then(|()| MFStartup(MF_VERSION, MFSTARTUP_FULL));
            start().inspect_err(|error| tracing::error!("Windows cannot work with video: {error}")).is_ok()
        })
    };
    if works { Ok(()) } else { Err(VideoError::NoMedia) }
}

/// A picture on the graphics card.
#[derive(Clone)]
pub struct Texture {
    pub texture: ID3D11Texture2D,
    /// Openers keep many pictures in one texture.
    pub slice: u32,
    pub width: u32,
    pub height: u32,
    /// Whoever made the picture may use the texture for another one as soon as nobody holds these.
    pub held: Option<IMFSample>,
    pub frame: Option<Direct3D11CaptureFrame>,
}

impl Texture {
    pub fn new(texture: ID3D11Texture2D, slice: u32) -> Self {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: only fills in the description.
        unsafe { texture.GetDesc(&mut about) };
        Self { texture, slice, width: about.Width, height: about.Height, held: None, frame: None }
    }

    pub(super) fn format(&self) -> DXGI_FORMAT {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: only fills in the description.
        unsafe { self.texture.GetDesc(&mut about) };
        about.Format
    }
}

/// The graphics card. Cheap to clone.
#[derive(Clone)]
pub struct Gpu {
    pub(super) device: ID3D11Device,
    pub(super) context: ID3D11DeviceContext,
    pub(super) manager: IMFDXGIDeviceManager,
    video: ID3D11VideoDevice,
    video_context: ID3D11VideoContext1,
}

// SAFETY: the device is told below to let several threads use it, and Media Foundation shares it the same way.
unsafe impl Send for Gpu {}
// SAFETY: as above.
unsafe impl Sync for Gpu {}
// SAFETY: a texture is only used through the device and its context.
unsafe impl Send for Texture {}

impl Gpu {
    pub fn open() -> Result<Self> {
        begin()?;
        Self::of_type(D3D_DRIVER_TYPE_HARDWARE).or_else(|error| {
            tracing::warn!("The graphics card cannot work with video, the processor has to: {error}");
            Self::of_type(D3D_DRIVER_TYPE_WARP)
        })
    }

    fn of_type(kind: D3D_DRIVER_TYPE) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        // SAFETY: the places for the results outlive the calls, and results are checked before they are used.
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let (device, context) = (device.ok_or(VideoError::None)?, context.ok_or(VideoError::None)?);
            _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or(VideoError::None)?;
            manager.ResetDevice(&device, token)?;
            Ok(Self { video: device.cast()?, video_context: context.cast()?, device, context, manager })
        }
    }

    /// Which card it is. Computers often have two, and only the one that has a picture can compress it.
    pub(super) fn card(&self) -> Result<LUID> {
        // SAFETY: plain questions to the device.
        unsafe { Ok(self.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.AdapterLuid) }
    }

    /// The number that Windows gave to the card. It is the same in all programs until the computer starts again.
    pub fn card_number(&self) -> Result<u64> {
        let card = self.card()?;
        Ok(u64::from(card.HighPart as u32) << 32 | u64::from(card.LowPart))
    }

    pub(super) fn texture(&self, width: u32, height: u32, format: DXGI_FORMAT, reading: bool) -> Result<Texture> {
        self.texture_for(width, height, format, reading, D3D11_RESOURCE_MISC_FLAG(0))
    }

    pub(super) fn texture_for(
        &self,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        reading: bool,
        others: D3D11_RESOURCE_MISC_FLAG,
    ) -> Result<Texture> {
        let bind = D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0;
        let about = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: if reading { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
            BindFlags: if reading { 0 } else { bind as u32 },
            CPUAccessFlags: if reading { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
            MiscFlags: others.0 as u32,
        };
        let mut texture = None;
        // SAFETY: the description is complete and the place for the result outlives the call.
        unsafe { self.device.CreateTexture2D(&about, None, Some(&mut texture))? };
        Ok(Texture::new(texture.ok_or(VideoError::None)?, 0))
    }

    /// Brings a picture from memory to the graphics card.
    pub fn take(&self, image: &Image) -> Result<Texture> {
        let texture = self.texture(image.width, image.height, DXGI_FORMAT_B8G8R8A8_UNORM, false)?;
        if image.data.len() < (image.width * image.height * 4) as usize {
            return Err(VideoError::System("the picture is too short".into()));
        }
        // SAFETY: the picture is as long as the texture needs, which was checked just before.
        unsafe {
            let row = image.width * 4;
            self.context.UpdateSubresource(&texture.texture, 0, None, image.data.as_ptr().cast(), row, 0);
        }
        Ok(texture)
    }

    /// The part of a picture that fills `width` by `height`, in the form that compressing needs or that apps draw.
    pub(super) fn convert(&self, from: &Texture, width: u32, height: u32, format: DXGI_FORMAT) -> Result<Texture> {
        let to = self.texture(width, height, format, false)?;
        self.convert_onto(from, &to)?;
        Ok(to)
    }

    pub(super) fn convert_onto(&self, from: &Texture, to: &Texture) -> Result<()> {
        let (width, height, format) = (to.width, to.height, to.format());
        let color = |format| match format {
            DXGI_FORMAT_NV12 | DXGI_FORMAT_P010 | DXGI_FORMAT_YUY2 => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            _ => DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
        };
        let about = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputWidth: from.width,
            InputHeight: from.height,
            OutputWidth: width,
            OutputHeight: height,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
            ..Default::default()
        };
        let source = cut(from.width, from.height, width, height);
        // SAFETY: all views are made from textures that live until the end, and every result is checked. The stream
        // gives back the one reference it holds.
        unsafe {
            let kinds = self.video.CreateVideoProcessorEnumerator(&about)?;
            let processor = self.video.CreateVideoProcessor(&kinds, 0)?;
            let (mut input, mut output) = (None, None);
            let mut input_view = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            input_view.Anonymous.Texture2D.ArraySlice = from.slice;
            self.video.CreateVideoProcessorInputView(&from.texture, &kinds, &input_view, Some(&mut input))?;
            let output_view = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            self.video.CreateVideoProcessorOutputView(&to.texture, &kinds, &output_view, Some(&mut output))?;
            let output = output.ok_or(VideoError::None)?;

            let context = &self.video_context;
            context.VideoProcessorSetStreamColorSpace1(&processor, 0, color(from.format()));
            context.VideoProcessorSetOutputColorSpace1(&processor, color(format));
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&source));
            // Drivers like to "improve" pictures, which costs time and makes faces look like wax.
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            };
            let done = context.VideoProcessorBlt(&processor, &output, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            Ok(done?)
        }
    }

    pub fn copy(&self, picture: &Texture) -> Result<Texture> {
        self.convert(picture, picture.width, picture.height, DXGI_FORMAT_B8G8R8A8_UNORM)
    }

    /// The form in which pictures are compressed. It has only a quarter of the colors.
    pub fn there(&self, picture: &Texture) -> Result<Texture> {
        self.convert(picture, picture.width, picture.height, DXGI_FORMAT_NV12)
    }

    /// Brings a picture to memory for the app, as big as it will be drawn.
    pub fn show(&self, picture: &Texture, width: u32, height: u32) -> Result<Image> {
        let (width, height) = (width.max(2) & !1, height.max(2) & !1);
        let drawn = self.convert(picture, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let near = self.texture(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, true)?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let row = width as usize * 4;
        let mut data = Vec::with_capacity(row * height as usize);
        // SAFETY: a texture that is mapped has `height` rows of at least `row` bytes, `RowPitch` apart.
        unsafe {
            self.context.CopyResource(&near.texture, &drawn.texture);
            self.context.Map(&near.texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for line in 0..height as usize {
                let from = mapped.pData.cast::<u8>().add(line * mapped.RowPitch as usize);
                data.extend_from_slice(std::slice::from_raw_parts(from, row));
            }
            self.context.Unmap(&near.texture, 0);
        }
        // Drivers leave the opacity as they like.
        data.iter_mut().skip(3).step_by(4).for_each(|opacity| *opacity = 255);
        Ok(Image { width, height, data })
    }
}

/// The middle of a picture that has the shape of another one.
fn cut(width: u32, height: u32, like_width: u32, like_height: u32) -> RECT {
    let (w, h) = (u64::from(width), u64::from(height));
    let (like_w, like_h) = (u64::from(like_width.max(1)), u64::from(like_height.max(1)));
    // Rounding to even numbers is not a reason to cut.
    let (new_w, new_h) = if w * like_h > h * like_w { (h * like_w / like_h, h) } else { (w, w * like_h / like_w) };
    let new_w = if w - new_w <= 4 { w } else { new_w } as i32;
    let new_h = if h - new_h <= 4 { h } else { new_h } as i32;
    let (left, top) = ((width as i32 - new_w) / 2, (height as i32 - new_h) / 2);
    RECT { left, top, right: left + new_w, bottom: top + new_h }
}
