//! The few functions of libopus that calls need, made safe.

#![allow(unsafe_code)]

use std::ptr::NonNull;

use hub_sound::{RATE, Wanted};
use opusic_sys as sys;

use crate::{CallError, Result};

/// The longest packet Opus makes for one piece, with room for what it sends again.
const LARGEST: usize = 1275 + 1500;

fn check(code: i32) -> Result<i32> {
    // Every error of libopus is negative.
    if code < 0 { Err(CallError::Opus(code)) } else { Ok(code) }
}

/// Takes one channel or two. The samples of two alternate.
pub struct Encoder {
    encoder: NonNull<sys::OpusEncoder>,
    channels: usize,
}

// SAFETY: libopus keeps nothing that belongs to a thread.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new(wanted: Wanted, channels: usize) -> Result<Self> {
        let (purpose, signal) = match wanted {
            Wanted::Voices => (sys::OPUS_APPLICATION_VOIP, sys::OPUS_AUTO),
            // Keeps the deep notes, which are only noise around a voice.
            Wanted::Everything => (sys::OPUS_APPLICATION_AUDIO, sys::OPUS_SIGNAL_MUSIC),
        };
        let mut error = 0;
        // SAFETY: the rate and number of channels are ones libopus knows, and `error` lives until the call is over.
        let encoder = unsafe { sys::opus_encoder_create(RATE as i32, channels as i32, purpose, &raw mut error) };
        check(error)?;
        let mut this = Self { encoder: NonNull::new(encoder).ok_or(CallError::Opus(error))?, channels };
        this.set(sys::OPUS_SET_COMPLEXITY_REQUEST, 10)?;
        this.set(sys::OPUS_SET_SIGNAL_REQUEST, signal)?;
        // Every packet is equally large. If they were smaller for some sounds than for others, whoever sees them pass could
        // guess what is said, although they are sealed.
        this.set(sys::OPUS_SET_VBR_REQUEST, 0)?;
        Ok(this)
    }

    fn set(&mut self, request: i32, value: i32) -> Result<()> {
        // SAFETY: every request used here takes one whole number.
        check(unsafe { sys::opus_encoder_ctl(self.encoder.as_ptr(), request, value) }).map(drop)
    }

    /// Bits per second, all in all.
    pub fn set_bits(&mut self, bits: u32) -> Result<()> {
        self.set(sys::OPUS_SET_BITRATE_REQUEST, bits as i32)
    }

    /// What share of packets gets lost, in percent. It decides how much of the bits goes to what is sent again.
    pub fn set_loss(&mut self, percent: u8) -> Result<()> {
        self.set(sys::OPUS_SET_PACKET_LOSS_PERC_REQUEST, i32::from(percent.min(100)))
    }

    /// How much of the past goes along with every packet, in pieces of 10 ms.
    pub fn set_past(&mut self, pieces: u8) -> Result<()> {
        self.set(sys::OPUS_SET_DRED_DURATION_REQUEST, i32::from(pieces.min(100)))
    }

    /// Takes 10, 20, 40 or 60 ms.
    pub fn encode(&mut self, sound: &[f32]) -> Result<Vec<u8>> {
        let mut packet = vec![0; LARGEST];
        // SAFETY: both buffers are as long as libopus is told.
        let length = check(unsafe {
            sys::opus_encode_float(
                self.encoder.as_ptr(),
                sound.as_ptr(),
                (sound.len() / self.channels) as i32,
                packet.as_mut_ptr(),
                packet.len() as i32,
            )
        })?;
        packet.truncate(length as usize);
        Ok(packet)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: it was made by `opus_encoder_create` and is not used again.
        unsafe { sys::opus_encoder_destroy(self.encoder.as_ptr()) }
    }
}

/// Counts samples for each channel, as Opus does. Those of two channels alternate.
pub struct Decoder {
    decoder: NonNull<sys::OpusDecoder>,
    channels: usize,
    past: NonNull<sys::OpusDREDDecoder>,
}

// SAFETY: libopus keeps nothing that belongs to a thread.
unsafe impl Send for Decoder {}

/// The last second before a packet, as that packet tells it.
pub struct Past(NonNull<sys::OpusDRED>);

// SAFETY: a block of memory that only its owner uses.
unsafe impl Send for Past {}

impl Drop for Past {
    fn drop(&mut self) {
        // SAFETY: it was made by `opus_dred_alloc` and is not used again.
        unsafe { sys::opus_dred_free(self.0.as_ptr()) }
    }
}

impl Decoder {
    pub fn new(channels: usize) -> Result<Self> {
        let mut error = 0;
        // SAFETY: the rate and number of channels are ones libopus knows, and `error` lives until the call is over.
        let decoder = unsafe { sys::opus_decoder_create(RATE as i32, channels as i32, &raw mut error) };
        check(error)?;
        let decoder = NonNull::new(decoder).ok_or(CallError::Opus(error))?;
        // SAFETY: as above.
        let past = unsafe { sys::opus_dred_decoder_create(&raw mut error) };
        let Some(past) = NonNull::new(past) else {
            // SAFETY: nobody else knows it.
            unsafe { sys::opus_decoder_destroy(decoder.as_ptr()) };
            return Err(CallError::Opus(error));
        };
        let this = Self { decoder, channels, past };
        // From 5 on a small network fills gaps, from 7 on another one repairs what few bits did to a voice.
        // SAFETY: this request takes one whole number.
        check(unsafe { sys::opus_decoder_ctl(decoder.as_ptr(), sys::OPUS_SET_COMPLEXITY_REQUEST, 7) })?;
        Ok(this)
    }

    /// How many samples a packet makes.
    pub fn length(packet: &[u8]) -> Result<usize> {
        // SAFETY: the packet is as long as libopus is told.
        let samples = unsafe { sys::opus_packet_get_nb_samples(packet.as_ptr(), packet.len() as i32, RATE as i32) };
        check(samples).map(|samples| samples as usize)
    }

    pub fn decode(&mut self, packet: &[u8], sound: &mut [i16]) -> Result<usize> {
        self.run(packet.as_ptr(), packet.len(), sound)
    }

    /// Continues for a moment when nothing arrived.
    pub fn guess(&mut self, sound: &mut [i16]) -> Result<usize> {
        self.run(std::ptr::null(), 0, sound)
    }

    fn run(&mut self, packet: *const u8, length: usize, sound: &mut [i16]) -> Result<usize> {
        let most = (sound.len() / self.channels) as i32;
        // SAFETY: both buffers are as long as libopus is told. No packet at all means that it was lost.
        let samples =
            unsafe { sys::opus_decode(self.decoder.as_ptr(), packet, length as i32, sound.as_mut_ptr(), most, 0) };
        check(samples).map(|samples| samples as usize)
    }

    /// What a packet says about the time before it, and how many samples of it.
    pub fn read_past(&mut self, packet: &[u8]) -> Result<Option<(Past, usize)>> {
        let (mut error, mut end) = (0, 0);
        // SAFETY: `error` lives until the call is over.
        let past = NonNull::new(unsafe { sys::opus_dred_alloc(&raw mut error) }).ok_or(CallError::Opus(error))?;
        let past = Past(past);
        // SAFETY: the packet is as long as libopus is told, and both states were made by libopus.
        let samples = check(unsafe {
            sys::opus_dred_parse(
                self.past.as_ptr(),
                past.0.as_ptr(),
                packet.as_ptr(),
                packet.len() as i32,
                RATE as i32,
                RATE as i32,
                &raw mut end,
                0,
            )
        })?;
        Ok((samples > 0).then_some((past, samples as usize)))
    }

    /// Plays from the past, beginning this many samples before the packet it came with.
    pub fn decode_past(&mut self, past: &Past, before: usize, sound: &mut [i16]) -> Result<usize> {
        // SAFETY: the buffer is as long as libopus is told, and `past` was filled by `read_past`.
        let samples = unsafe {
            sys::opus_decoder_dred_decode(
                self.decoder.as_ptr(),
                past.0.as_ptr(),
                before as i32,
                sound.as_mut_ptr(),
                (sound.len() / self.channels) as i32,
            )
        };
        check(samples).map(|samples| samples as usize)
    }

    pub fn forget(&mut self) {
        // SAFETY: this request takes nothing.
        unsafe { sys::opus_decoder_ctl(self.decoder.as_ptr(), sys::OPUS_RESET_STATE) };
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: both were made by libopus and are not used again.
        unsafe {
            sys::opus_decoder_destroy(self.decoder.as_ptr());
            sys::opus_dred_decoder_destroy(self.past.as_ptr());
        }
    }
}
