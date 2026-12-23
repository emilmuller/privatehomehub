use std::time::Duration;

use windows::{
    Win32::{
        Graphics::{
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010},
        },
        Media::MediaFoundation::*,
    },
    core::Interface,
};

use super::{
    compressor::{Output, collect},
    format_of,
    gpu::Texture,
    opener::{found, seen},
    video_type,
};
use crate::{Coding, Gpu, Result, Shape, VideoError};

/// Opens the pictures of a film, in the order in which they are shown. An [`Opener`](super::Opener) is for
/// conversations: it leaves out what is late, and this never does. Use it on one thread.
pub struct FilmOpener {
    gpu: Gpu,
    transform: IMFTransform,
    size: (u32, u32),
    /// Where pictures go so that the processor can read them.
    near: Option<(Texture, DXGI_FORMAT)>,
}

/// A picture as the graphics card made it: the brightness of all points, and below that the two colours of every four
/// points next to each other.
pub struct Plain<'a> {
    pub at: Duration,
    pub width: usize,
    pub height: usize,
    data: &'a [u8],
    row: usize,
    /// Where the colours begin.
    colours: usize,
    /// How many bytes a number has. With two, the second one is the upper half.
    each: usize,
}

impl Plain<'_> {
    pub fn brightness(&self, x: usize, y: usize) -> u8 {
        self.data[y * self.row + x * self.each + self.each - 1]
    }

    /// `x` and `y` count groups of four points. `which` is 0 or 1.
    pub fn colour(&self, which: usize, x: usize, y: usize) -> u8 {
        self.data[self.colours + y * self.row + (2 * x + which) * self.each + self.each - 1]
    }
}

// SAFETY: Media Foundation objects may move between threads. They are used by one at a time here.
unsafe impl Send for FilmOpener {}

impl FilmOpener {
    pub fn new(gpu: &Gpu, coding: Coding, width: u32, height: u32) -> Result<Self> {
        let mut last = VideoError::None;
        for activate in found(coding)? {
            match Self::start(gpu, &activate, coding, (width, height)) {
                Ok(opener) => return Ok(opener),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn start(gpu: &Gpu, activate: &IMFActivate, coding: Coding, (width, height): (u32, u32)) -> Result<Self> {
        // SAFETY: calls in the order that Media Foundation asks for. Everything passed lives longer than the calls.
        unsafe {
            let transform: IMFTransform = activate.ActivateObject()?;
            let attributes = transform.GetAttributes()?;
            _ = attributes.SetUINT32(&CODECAPI_AVDecVideoAcceleration_H264, 1);
            if attributes.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                return Err(VideoError::None);
            }
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, gpu.manager.as_raw() as usize)?;
            transform.SetInputType(0, &video_type(format_of(coding), Shape { width, height, pace: 30 })?, 0)?;
            let mut opener = Self { gpu: gpu.clone(), transform, size: (width, height), near: None };
            opener.choose()?;
            opener.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            opener.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(opener)
        }
    }

    fn choose(&mut self) -> Result<()> {
        // SAFETY: plain questions, and an answer that came from the transform itself.
        unsafe {
            for n in 0.. {
                let output = self.transform.GetOutputAvailableType(0, n)?;
                // The second one is for pictures with more than eight bits.
                if [MFVideoFormat_NV12, MFVideoFormat_P010].contains(&output.GetGUID(&MF_MT_SUBTYPE)?) {
                    self.transform.SetOutputType(0, &output, 0)?;
                    self.size = seen(&output)?;
                    return Ok(());
                }
            }
        }
        Err(VideoError::None)
    }

    /// Forgets everything, to go on with another whole picture.
    pub fn begin(&mut self) -> Result<()> {
        // SAFETY: a message without anything in it.
        unsafe { Ok(self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?) }
    }

    /// Takes a compressed picture and gives those that are ready.
    pub fn put(&mut self, data: &[u8], at: Duration, each: &mut dyn FnMut(Plain)) -> Result<()> {
        // SAFETY: the new buffer has room for exactly this data.
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut place = std::ptr::null_mut();
            buffer.Lock(&mut place, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), place, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at.as_nanos() as i64 / 100)?;
            sample
        };
        for _ in 0..3 {
            // SAFETY: the sample was made just before.
            match unsafe { self.transform.ProcessInput(0, &sample, 0) } {
                Ok(()) => return self.collect(each),
                // It has to get rid of something first.
                Err(error) if error.code() == MF_E_NOTACCEPTING => self.collect(each)?,
                Err(error) => return Err(error.into()),
            }
        }
        Err(VideoError::TooSlow)
    }

    /// Gives everything that is left.
    pub fn end(&mut self, each: &mut dyn FnMut(Plain)) -> Result<()> {
        // SAFETY: a message without anything in it.
        unsafe { self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)? };
        self.collect(each)
    }

    fn collect(&mut self, each: &mut dyn FnMut(Plain)) -> Result<()> {
        let mut changes = 0;
        loop {
            // SAFETY: asks until nothing is left.
            match unsafe { collect(&self.transform)? } {
                Output::Sample(sample) => self.show(&sample, each)?,
                Output::Nothing => return Ok(()),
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

    fn show(&mut self, sample: &IMFSample, each: &mut dyn FnMut(Plain)) -> Result<()> {
        // SAFETY: the texture belongs to the sample, which stays until the end. The copy has the same size and form, and
        // what is mapped has one and a half times its height in rows that are `RowPitch` long.
        unsafe {
            let at = Duration::from_nanos(sample.GetSampleTime()?.max(0) as u64 * 100);
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let mut texture: Option<ID3D11Texture2D> = None;
            buffer.GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())?;
            let from = Texture::new(texture.ok_or(VideoError::None)?, buffer.GetSubresourceIndex()?);
            let format = from.format();
            let each_bytes = match format {
                DXGI_FORMAT_NV12 => 1,
                DXGI_FORMAT_P010 => 2,
                _ => return Err(VideoError::System("the pictures have an unknown form".into())),
            };
            let fits = |(near, form): &(Texture, DXGI_FORMAT)| {
                (near.width, near.height, *form) == (from.width, from.height, format)
            };
            if !self.near.as_ref().is_some_and(fits) {
                self.near = Some((self.gpu.texture(from.width, from.height, format, true)?, format));
            }
            let (near, _) = self.near.as_ref().ok_or(VideoError::None)?;
            let context = &self.gpu.context;
            context.CopySubresourceRegion(&near.texture, 0, 0, 0, 0, &from.texture, from.slice, None);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&near.texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let (row, high) = (mapped.RowPitch as usize, near.height as usize);
            each(Plain {
                at,
                width: self.size.0.min(near.width) as usize,
                height: self.size.1.min(near.height) as usize,
                data: std::slice::from_raw_parts(mapped.pData.cast::<u8>(), row * (high + high / 2)),
                row,
                colours: row * high,
                each: each_bytes,
            });
            context.Unmap(&near.texture, 0);
        }
        Ok(())
    }
}
