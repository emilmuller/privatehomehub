use std::time::{Duration, Instant};

use windows::{
    Win32::{Graphics::Direct3D11::ID3D11Texture2D, Media::MediaFoundation::*},
    core::Interface,
};

use super::{
    compressor::{Output, collect},
    format_of, gpu,
    gpu::Texture,
    take_list, video_type,
};
use crate::{Coding, Compressed, Gpu, Result, Shape, VideoError};

/// How long to wait for a picture. Then it comes together with the next one.
const LONGEST: Duration = Duration::from_millis(8);

/// Makes compressed pictures big again. Use it on one thread.
pub struct Opener {
    transform: IMFTransform,
    pub coding: Coding,
    /// The part of the texture with the picture in it. Textures are a little bigger.
    seen: Option<(u32, u32)>,
}

// SAFETY: Media Foundation objects may move between threads. They are used by one at a time here.
unsafe impl Send for Opener {}

pub(super) fn found(coding: Coding) -> Result<Vec<IMFActivate>> {
    gpu::begin()?;
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: format_of(coding) };
    let (mut list, mut count) = (std::ptr::null_mut(), 0);
    // SAFETY: the type lives longer than the call, and the list is taken over completely.
    unsafe {
        let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
        MFTEnum2(MFT_CATEGORY_VIDEO_DECODER, flags, Some(&input), None, None, &mut list, &mut count)?;
        Ok(take_list(list, count))
    }
}

/// The size of the picture in a texture.
pub(super) fn seen(output: &IMFMediaType) -> Result<(u32, u32)> {
    let mut area = MFVideoArea::default();
    // SAFETY: the area is plain numbers, and Windows fills in at most as many bytes as it has.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut((&raw mut area).cast(), size_of::<MFVideoArea>());
        if output.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() && area.Area.cx > 0 {
            return Ok((area.Area.cx as u32, area.Area.cy as u32));
        }
        let size = output.GetUINT64(&MF_MT_FRAME_SIZE)?;
        Ok(((size >> 32) as u32, size as u32))
    }
}

impl Opener {
    /// What this computer can open. Windows brings H.264, the others are extensions that many computers have.
    pub fn can(gpu: &Gpu) -> Vec<Coding> {
        Coding::ALL.into_iter().filter(|coding| Self::new(gpu, *coding).is_ok()).collect()
    }

    pub fn new(gpu: &Gpu, coding: Coding) -> Result<Self> {
        let mut last = VideoError::None;
        for activate in found(coding)? {
            match Self::start(gpu, &activate, coding) {
                Ok(opener) => return Ok(opener),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn start(gpu: &Gpu, activate: &IMFActivate, coding: Coding) -> Result<Self> {
        // SAFETY: calls in the order that Media Foundation asks for. Everything passed lives longer than the calls.
        unsafe {
            let transform: IMFTransform = activate.ActivateObject()?;
            let attributes = transform.GetAttributes()?;
            _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            _ = attributes.SetUINT32(&CODECAPI_AVDecVideoAcceleration_H264, 1);
            if attributes.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                return Err(VideoError::None);
            }
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, gpu.manager.as_raw() as usize)?;
            // The real size follows from the first picture.
            let input = video_type(format_of(coding), Shape { width: 1920, height: 1080, pace: 60 })?;
            transform.SetInputType(0, &input, 0)?;
            let mut opener = Self { transform, coding, seen: None };
            opener.choose()?;
            opener.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            opener.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(opener)
        }
    }

    /// Settles on a form of picture that the graphics card can go on working with.
    fn choose(&mut self) -> Result<()> {
        // SAFETY: plain questions, and an answer that came from the transform itself.
        unsafe {
            for n in 0.. {
                let output = self.transform.GetOutputAvailableType(0, n)?;
                if output.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.transform.SetOutputType(0, &output, 0)?;
                self.seen = Some(seen(&output)?);
                return Ok(());
            }
        }
        Err(VideoError::None)
    }

    pub fn open(&mut self, picture: &Compressed) -> Result<Option<Texture>> {
        self.put(&picture.data, picture.at)?;
        let started = Instant::now();
        let (mut last, mut changes) = (None, 0);
        // SAFETY: asks until nothing is left. Only the newest picture counts.
        unsafe {
            loop {
                match collect(&self.transform)? {
                    Output::Sample(sample) => {
                        let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
                        let mut texture: Option<ID3D11Texture2D> = None;
                        buffer.GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())?;
                        let texture = texture.ok_or(VideoError::None)?;
                        let mut texture = Texture::new(texture, buffer.GetSubresourceIndex()?);
                        if let Some((width, height)) = self.seen {
                            (texture.width, texture.height) = (width.min(texture.width), height.min(texture.height));
                        }
                        // The transform may use the texture again once nobody holds the sample.
                        texture.held = Some(sample);
                        last = Some(texture);
                    }
                    // Some work in a thread of their own, and are done a moment later.
                    Output::Nothing if last.is_none() && started.elapsed() < LONGEST => {
                        std::thread::sleep(Duration::from_micros(500));
                    }
                    Output::Nothing => return Ok(last),
                    // Pictures have another size from now on, or another frame around the same size.
                    Output::Changed if changes < 3 => {
                        changes += 1;
                        self.choose()?;
                    }
                    Output::Changed => {
                        return Err(VideoError::System("the size of the pictures keeps changing".into()));
                    }
                }
            }
        }
    }

    fn put(&self, data: &[u8], at: Duration) -> Result<()> {
        // SAFETY: the new buffer has room for exactly this data.
        unsafe {
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut place = std::ptr::null_mut();
            buffer.Lock(&mut place, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), place, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at.as_nanos() as i64 / 100)?;
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        Ok(())
    }
}
