use std::time::{Duration, Instant};

use windows::{
    Win32::{Graphics::Direct3D11::ID3D11Texture2D, Media::MediaFoundation::*},
    core::{Interface, PWSTR},
};

use super::{gpu, gpu::Texture, take_list, take_text};
use crate::{Choice, Gpu, Result, Shape, VideoError};

fn activates() -> Result<Vec<IMFActivate>> {
    gpu::begin()?;
    let mut about = None;
    let (mut list, mut count) = (std::ptr::null_mut(), 0);
    // SAFETY: the attributes live longer than the call, and the list is taken over completely.
    unsafe {
        MFCreateAttributes(&mut about, 1)?;
        let about = about.ok_or(VideoError::None)?;
        about.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        MFEnumDeviceSources(&about, &mut list, &mut count)?;
        Ok(take_list(list, count))
    }
}

fn choice(camera: &IMFActivate) -> Option<Choice> {
    let text = |key| {
        let (mut text, mut length) = (PWSTR::null(), 0);
        // SAFETY: the places for the results outlive the call, and the text is freed after it is read.
        unsafe { camera.GetAllocatedString(key, &mut text, &mut length) }.ok()?;
        Some(take_text(text))
    };
    Some(Choice {
        id: text(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)?,
        name: text(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)?,
    })
}

/// Only looks at names. No camera is turned on.
pub fn cameras() -> Vec<Choice> {
    activates().unwrap_or_default().iter().filter_map(choice).collect()
}

/// Films for as long as it exists. Use it on one thread.
pub struct Camera {
    reader: IMFSourceReader,
    source: IMFMediaSource,
    pub shape: Shape,
    started: Instant,
}

// SAFETY: Media Foundation objects may move between threads. They are used by one at a time here.
unsafe impl Send for Camera {}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// How good a form that a camera offers is for a call. Smooth comes first, then big.
fn worth(shape: Shape, most: Shape) -> (u32, u32) {
    let fits = shape.height <= most.height;
    (shape.pace.min(most.pace), if fits { shape.height * 10 } else { most.height * 10 / 2 })
}

impl Camera {
    /// Turns on the camera with this id, or the first one.
    ///
    /// Never call this before the person has asked for something that needs a camera.
    pub fn open(gpu: &Gpu, id: Option<&str>, most: Shape) -> Result<Self> {
        let all = activates()?;
        let is_chosen = |camera: &&IMFActivate| choice(camera).is_some_and(|choice| Some(&*choice.id) == id);
        let camera = all.iter().find(is_chosen).or(all.first()).ok_or(VideoError::None)?;
        let mut about = None;
        // SAFETY: calls in the order that Media Foundation asks for. Everything passed lives longer than the calls.
        unsafe {
            let source: IMFMediaSource = camera.ActivateObject()?;
            MFCreateAttributes(&mut about, 4)?;
            let about = about.ok_or(VideoError::None)?;
            about.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &gpu.manager)?;
            about.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            about.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            about.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &about)?;

            let mut best: Option<((u32, u32), IMFMediaType, Shape)> = None;
            for n in 0.. {
                let Ok(offer) = reader.GetNativeMediaType(VIDEO, n) else { break };
                let (Ok(size), Ok(pace)) = (offer.GetUINT64(&MF_MT_FRAME_SIZE), offer.GetUINT64(&MF_MT_FRAME_RATE))
                else {
                    continue;
                };
                // Such as 30,000 pictures in 1,001 seconds.
                let pace = ((pace >> 32) as f64 / f64::from((pace as u32).max(1))).round() as u32;
                let shape = Shape { width: (size >> 32) as u32, height: size as u32, pace };
                let worth = worth(shape, most);
                if best.as_ref().is_none_or(|(known, ..)| worth > *known) {
                    best = Some((worth, offer, shape));
                }
            }
            let (_, offer, shape) = best.ok_or(VideoError::None)?;
            reader.SetCurrentMediaType(VIDEO, None, &offer)?;
            // Many cameras send JPEGs. The reader opens them on the way.
            let wanted = super::video_type(MFVideoFormat_NV12, shape)?;
            reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
            Ok(Self { reader, source, shape, started: Instant::now() })
        }
    }

    /// Waits for the next picture. The time is when it was taken, counted from when the camera went on.
    pub fn wait(&mut self) -> Result<(Duration, Texture)> {
        loop {
            let (mut flags, mut sample) = (0, None);
            // SAFETY: the places for the results outlive the call, and the texture comes from the sample.
            unsafe {
                self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                    return Err(VideoError::None);
                }
                // Sometimes there is only news, and no picture.
                let Some(sample) = sample else { continue };
                let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
                let mut texture: Option<ID3D11Texture2D> = None;
                buffer.GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())?;
                let mut texture = Texture::new(texture.ok_or(VideoError::None)?, buffer.GetSubresourceIndex()?);
                (texture.width, texture.height) = (self.shape.width, self.shape.height);
                texture.held = Some(sample);
                return Ok((self.started.elapsed(), texture));
            }
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        // The light of the camera goes off now and not when somebody forgets the last reference.
        // SAFETY: nothing uses the camera after this.
        unsafe {
            _ = self.source.Shutdown();
        }
    }
}
