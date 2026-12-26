use std::{
    mem::ManuallyDrop,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Graphics::{Direct3D11::ID3D11Texture2D, Dxgi::Common::DXGI_FORMAT_NV12},
        Media::MediaFoundation::*,
        System::Variant::VARIANT,
    },
    core::{GUID, Interface},
};

use super::{format_of, gpu, gpu::Texture, take_list, video_type};
use crate::{Chain, Coding, Compressed, Gpu, Result, Shape, VideoError, pacing::Pacing};

/// How long one picture may take. Usually it takes a tenth of that.
const LONGEST: Duration = Duration::from_millis(100);

/// Makes pictures small. Use it on one thread.
pub struct Compressor {
    gpu: Gpu,
    transform: IMFTransform,
    settings: ICodecAPI,
    /// Set for those that say when they want something. Graphics cards do, programs do not.
    events: Option<IMFMediaEventGenerator>,
    /// How many pictures it asked for.
    wanted: u32,
    chain: Chain,
    pub coding: Coding,
    /// With the fastest pace that it can get.
    pub shape: Shape,
    pacing: Pacing,
    pace: u32,
    name: String,
}

// SAFETY: Media Foundation objects may move between threads. They are used by one at a time here.
unsafe impl Send for Compressor {}

fn found(gpu: &Gpu, coding: Coding, hardware: bool) -> Result<Vec<IMFActivate>> {
    gpu::begin()?;
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
    let output = MFT_REGISTER_TYPE_INFO { guidSubtype: format_of(coding), ..input };
    let mut about = None;
    let (mut list, mut count) = (std::ptr::null_mut(), 0);
    // SAFETY: the types and attributes live longer than the call, and the list is taken over completely.
    unsafe {
        MFCreateAttributes(&mut about, 1)?;
        let about = about.ok_or(VideoError::None)?;
        let kinds = if hardware {
            // Only on the card that has the pictures.
            let card = gpu.card()?;
            let bytes = [card.LowPart.to_le_bytes(), card.HighPart.to_le_bytes()].concat();
            about.SetBlob(&MFT_ENUM_ADAPTER_LUID, &bytes)?;
            MFT_ENUM_FLAG_HARDWARE
        } else {
            MFT_ENUM_FLAG_SYNCMFT
        };
        let flags = kinds | MFT_ENUM_FLAG_SORTANDFILTER;
        MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER, flags, Some(&input), Some(&output), &about, &mut list, &mut count)?;
        Ok(take_list(list, count))
    }
}

impl Compressor {
    /// What this computer can compress quickly enough.
    pub fn can(gpu: &Gpu) -> Vec<Coding> {
        let quick =
            |coding: &Coding| *coding == Coding::H264 || found(gpu, *coding, true).is_ok_and(|it| !it.is_empty());
        Coding::ALL.into_iter().filter(quick).collect()
    }

    pub fn new(gpu: &Gpu, coding: Coding, shape: Shape, bits: u32) -> Result<Self> {
        let mut last = VideoError::None;
        for hardware in [true, false] {
            for activate in found(gpu, coding, hardware)? {
                match Self::start(gpu, &activate, coding, shape, bits) {
                    Ok(compressor) => return Ok(compressor),
                    Err(error) => last = error,
                }
            }
        }
        Err(last)
    }

    fn start(gpu: &Gpu, activate: &IMFActivate, coding: Coding, shape: Shape, bits: u32) -> Result<Self> {
        // SAFETY: calls in the order that Media Foundation asks for. Everything passed lives longer than the calls.
        unsafe {
            let (mut name, mut length) = (windows::core::PWSTR::null(), 0);
            let named = activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name, &mut length);
            let name = named.map(|()| super::take_text(name)).unwrap_or_default();
            let transform: IMFTransform = activate.ActivateObject()?;
            let attributes = transform.GetAttributes().ok();
            let is_async = attributes.as_ref().is_some_and(|it| it.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0);
            if let Some(attributes) = &attributes {
                if is_async {
                    attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                }
                _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
                if attributes.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0 {
                    transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, gpu.manager.as_raw() as usize)?;
                }
            }
            let settings: ICodecAPI = transform.cast()?;
            let set = |what: &GUID, value: VARIANT| {
                if settings.IsSupported(what).is_ok()
                    && let Err(error) = settings.SetValue(what, &value)
                {
                    tracing::debug!("{name} does not take a setting: {error}");
                }
            };
            set(&CODECAPI_AVLowLatencyMode, true.into());
            set(&CODECAPI_AVEncCommonRateControlMode, (eAVEncCommonRateControlMode_CBR.0 as u32).into());
            set(&CODECAPI_AVEncCommonMeanBitRate, bits.into());
            // Room for two pictures, so that a whole one does not hold up the line.
            set(&CODECAPI_AVEncCommonBufferSize, (bits / shape.pace.max(1) * 2).into());
            // Whole pictures only when somebody asks.
            set(&CODECAPI_AVEncMPVGOPSize, u32::MAX.into());
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0_u32.into());
            // Nothing builds on every second picture.
            set(&CODECAPI_AVEncVideoTemporalLayerCount, 2_u32.into());
            set(&CODECAPI_AVEncCommonQualityVsSpeed, 33_u32.into());

            let output = video_type(format_of(coding), shape)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
            match coding {
                Coding::Hevc => output.SetUINT32(&MF_MT_VIDEO_PROFILE, eAVEncH265VProfile_Main_420_8.0 as u32)?,
                Coding::Av1 => output.SetUINT32(&MF_MT_VIDEO_PROFILE, eAVEncAV1VProfile_Main_420_8.0 as u32)?,
                _ => output.SetUINT32(&MF_MT_VIDEO_PROFILE, eAVEncH264VProfile_High.0 as u32)?,
            }
            transform.SetOutputType(0, &output, 0)?;
            transform.SetInputType(0, &video_type(MFVideoFormat_NV12, shape)?, 0)?;
            let events = is_async.then(|| transform.cast()).transpose()?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let chain = Chain::new(coding);
            let (gpu, pacing, pace) = (gpu.clone(), Pacing::new(shape.pace, bits), shape.pace);
            Ok(Self { gpu, transform, settings, events, wanted: 0, chain, coding, shape, pacing, pace, name })
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Changes how many pictures a second it gets and how much it may use for them, from the next one on.
    pub fn tune(&mut self, pace: u32, bits: u32) {
        self.pace = pace;
        let Some(bits) = self.pacing.tune(pace, bits) else { return };
        // SAFETY: the setting takes a number, and an error only means that it stays as it is.
        unsafe {
            let buffer = bits / self.shape.pace.max(1) * 2;
            _ = self.settings.SetValue(&CODECAPI_AVEncCommonBufferSize, &buffer.into());
            if let Err(error) = self.settings.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &bits.into()) {
                tracing::debug!("{} does not change its size: {error}", self.name);
            }
        }
    }

    /// Compresses one picture. `whole` makes one that needs no other.
    pub fn compress(&mut self, picture: &Texture, at: Duration, whole: bool) -> Result<Option<Compressed>> {
        let Shape { width, height, .. } = self.shape;
        let picture = self.gpu.convert(picture, width, height, DXGI_FORMAT_NV12)?;
        // SAFETY: the sample and its buffer hold on to the texture for as long as the transform needs it.
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &picture.texture, 0, false)?;
            buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at.as_nanos() as i64 / 100)?;
            sample.SetSampleDuration(10_000_000 / i64::from(self.pace.max(1)))?;
            if whole {
                self.settings.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &1_u32.into())?;
            }
            let started = Instant::now();
            while self.events.is_some() && self.wanted == 0 {
                if self.listen(started)? {
                    // Something from before that came too late.
                    self.collect()?;
                }
            }
            self.transform.ProcessInput(0, &sample, 0)?;
            self.wanted = self.wanted.saturating_sub(1);
            if self.events.is_some() {
                while !self.listen(started)? {}
            }
            let Some(data) = self.collect()? else { return Ok(None) };
            self.pacing.made(at, data.len());
            Ok(Some(Compressed { at, back: self.chain.back(&data), data }))
        }
    }

    /// Waits for a sign from the graphics card. True when there is a compressed picture.
    unsafe fn listen(&mut self, started: Instant) -> Result<bool> {
        let Some(events) = &self.events else { return Ok(true) };
        loop {
            // SAFETY: asks without waiting.
            let event = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(event) => event,
                Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if started.elapsed() > LONGEST {
                        return Err(VideoError::TooSlow);
                    }
                    std::thread::sleep(Duration::from_micros(200));
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            // SAFETY: a plain question.
            let kind = unsafe { event.GetType()? };
            if kind == METransformNeedInput.0 as u32 {
                self.wanted += 1;
                return Ok(false);
            } else if kind == METransformHaveOutput.0 as u32 {
                return Ok(true);
            }
        }
    }

    unsafe fn collect(&self) -> Result<Option<Vec<u8>>> {
        // SAFETY: the sample that comes back belongs to us and is dropped here, as is what it says about itself.
        match unsafe { collect(&self.transform) }? {
            Output::Sample(sample) => read(&sample).map(Some),
            _ => Ok(None),
        }
    }
}

/// What a transform has to give.
pub enum Output {
    Sample(IMFSample),
    Nothing,
    /// Its form of picture has to be chosen again first.
    Changed,
}

/// Takes the next result out of a transform.
pub unsafe fn collect(transform: &IMFTransform) -> Result<Output> {
    // SAFETY: the place for the result lives longer than the call, and both references in it are given back once.
    unsafe {
        let about = transform.GetOutputStreamInfo(0)?;
        let brings_its_own = MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
        let sample = if about.dwFlags & brings_its_own as u32 == 0 {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&MFCreateMemoryBuffer(about.cbSize.max(1))?)?;
            Some(sample)
        } else {
            None
        };
        let mut output = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(sample), ..Default::default() }];
        let mut status = 0;
        let done = transform.ProcessOutput(0, &mut output, &mut status);
        let [mut output] = output;
        ManuallyDrop::drop(&mut output.pEvents);
        let sample = ManuallyDrop::take(&mut output.pSample);
        match done {
            Ok(()) => Ok(sample.map_or(Output::Nothing, Output::Sample)),
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Output::Nothing),
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Output::Changed),
            Err(error) => Err(error.into()),
        }
    }
}

fn read(sample: &IMFSample) -> Result<Vec<u8>> {
    let (mut data, mut length) = (std::ptr::null_mut(), 0);
    // SAFETY: a locked buffer has `length` bytes at `data` until it is unlocked.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let read = std::slice::from_raw_parts(data, length as usize).to_vec();
        buffer.Unlock()?;
        Ok(read)
    }
}

impl Drop for Compressor {
    fn drop(&mut self) {
        // SAFETY: tells the graphics card that nothing more comes. Errors do not matter any more.
        unsafe {
            _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(shutdown) = self.transform.cast::<IMFShutdown>() {
                _ = shutdown.Shutdown();
            }
        }
    }
}
