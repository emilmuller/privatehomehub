//! Gets the sound out of recordings and videos, as the models want it: one channel, 16,000 samples a second.

use std::io::{Read, Seek};

use rubato::{Fft, FixedSync, Resampler, audioadapter_buffers::direct::SequentialSlice};
use symphonia::core::{
    codecs::{audio::AudioDecoder, registry::CodecRegistry},
    common::Tier,
    errors::Error,
    formats::{FormatReader, TrackType, probe::Hint},
    io::{MediaSource, MediaSourceStream},
};

/// Samples in a second.
pub(crate) const RATE: usize = 16_000;

/// How much a model listens to at once.
const AT_ONCE: usize = 30 * RATE;
/// And how much before and after that, so that no word is cut in two.
const AROUND: usize = 2 * RATE;
/// Nobody says anything in less than this.
const SHORTEST: usize = RATE / 10;

/// The sound of a file, decoded bit by bit.
pub struct Sound {
    file: Box<dyn FormatReader>,
    track: u32,
    decoder: Box<dyn AudioDecoder>,
    /// Is there from the first sound on. That says how many samples and channels there really are.
    slower: Option<Slower>,
    some: Vec<f32>,
    seconds: Option<f32>,
}

/// A part of a sound that is listened to at once.
pub(crate) struct Part {
    pub samples: Vec<f32>,
    /// Where it begins in the whole sound, in seconds.
    pub at: f32,
    /// Words that begin before or after this belong to other parts.
    pub own: std::ops::Range<f32>,
}

impl Sound {
    /// `None` if there is no sound in it that we understand.
    pub fn open(file: impl MediaSource + 'static, name: &str) -> Option<Self> {
        let mut hint = Hint::new();
        if let Some((_, ending)) = name.rsplit_once('.') {
            hint.with_extension(ending);
        }
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let file = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default());
        let file = file.inspect_err(|error| tracing::debug!(%error, "a file without a sound")).ok()?;
        let mut codecs = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut codecs);
        codecs.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
        let open = |track: &symphonia::core::formats::Track| {
            let about = track.codec_params.as_ref()?.audio()?;
            let decoder = codecs.make_audio_decoder(about, &Default::default());
            let decoder = decoder.inspect_err(|error| tracing::debug!(%error, "a sound nobody can decode")).ok()?;
            let seconds = track.num_frames.zip(about.sample_rate).map(|(all, rate)| all as f32 / rate as f32);
            Some((track.id, decoder, seconds))
        };
        let usual = file.default_track(TrackType::Audio).and_then(open);
        let (track, decoder, seconds) = usual.or_else(|| file.tracks().iter().find_map(open))?;
        Some(Self { file, track, decoder, slower: None, some: Vec::new(), seconds })
    }

    /// How long it is, if the file says so.
    pub fn seconds(&self) -> Option<f32> {
        self.seconds
    }

    /// Decodes the next bit and adds it. `false` at the end.
    fn more(&mut self, to: &mut Vec<f32>) -> bool {
        let packet = match self.file.next_packet() {
            Ok(Some(packet)) => packet,
            // A file that breaks off is over there.
            Ok(None) | Err(_) => {
                if let Some(slower) = self.slower.take() {
                    slower.finish(to);
                }
                return false;
            }
        };
        if packet.track_id != self.track {
            return true;
        }
        match self.decoder.decode(&packet) {
            Ok(sound) => {
                let (rate, channels) = (sound.spec().rate() as usize, sound.spec().channels().count().max(1));
                if self.slower.as_ref().is_none_or(|slower| slower.rate != rate) {
                    if let Some(slower) = self.slower.take() {
                        slower.finish(to);
                    }
                    self.slower = Slower::new(rate);
                }
                let Some(slower) = &mut self.slower else { return false };
                sound.copy_to_vec_interleaved(&mut self.some);
                slower.push(&self.some, channels, to);
                true
            }
            // Broken parts are left out.
            Err(Error::DecodeError(_)) => true,
            Err(error) => {
                tracing::debug!(%error, "a sound breaks off");
                false
            }
        }
    }

    pub(crate) fn parts(self) -> Parts {
        Parts { sound: self, samples: Vec::new(), before: 0, begin: 0, is_over: false }
    }
}

/// Makes 16,000 samples a second out of as many as there are.
struct Slower {
    rate: usize,
    /// `None` if there are as many already.
    resampler: Option<Fft<f32>>,
    raw: Vec<f32>,
    /// Samples at the start that are only there because the resampler is behind.
    behind: usize,
}

impl Slower {
    fn new(rate: usize) -> Option<Self> {
        let make = || Fft::new(rate, RATE, (rate / 50).max(1), 1, FixedSync::Input);
        let resampler = (rate != RATE).then(make).transpose();
        let resampler = resampler.inspect_err(|error| tracing::debug!(%error, "a sound with a strange rate")).ok()?;
        let behind = resampler.as_ref().map_or(0, Resampler::output_delay);
        Some(Self { rate, resampler, raw: Vec::new(), behind })
    }

    fn push(&mut self, sound: &[f32], channels: usize, to: &mut Vec<f32>) {
        let mono = sound.chunks_exact(channels).map(|all| all.iter().sum::<f32>() / channels as f32);
        let Some(resampler) = &mut self.resampler else { return to.extend(mono) };
        self.raw.extend(mono);
        let mut used = 0;
        loop {
            let need = resampler.input_frames_next();
            let Some(next) = self.raw.get(used..used + need) else { break };
            used += need;
            let Ok(next) = SequentialSlice::new(next, 1, need) else { break };
            let Ok(made) = resampler.process(&next, None) else { continue };
            let made = made.take_data();
            let skip = self.behind.min(made.len());
            self.behind -= skip;
            to.extend_from_slice(&made[skip..]);
        }
        self.raw.drain(..used);
    }

    /// What is still inside comes out with silence behind it.
    fn finish(mut self, to: &mut Vec<f32>) {
        let Some(resampler) = &self.resampler else { return };
        let whole = to.len() + (self.raw.len() + resampler.output_delay() * self.rate / RATE) * RATE / self.rate;
        let silence = vec![0.; 2 * resampler.input_frames_next() + resampler.output_delay() * self.rate / RATE];
        self.push(&silence, 1, to);
        to.truncate(whole);
    }
}

pub(crate) struct Parts {
    sound: Sound,
    samples: Vec<f32>,
    /// Samples that were thrown away already.
    before: usize,
    /// Where the next part begins to be its own.
    begin: usize,
    is_over: bool,
}

impl Iterator for Parts {
    type Item = Part;

    fn next(&mut self) -> Option<Part> {
        let end = self.begin + AT_ONCE;
        while !self.is_over && self.before + self.samples.len() < end + AROUND {
            self.is_over = !self.sound.more(&mut self.samples);
        }
        let there = self.before + self.samples.len();
        if there < self.begin + SHORTEST {
            return None;
        }
        // A last word or two go with what comes before them.
        let is_last = self.is_over && there <= end + AROUND;
        let from = self.begin.saturating_sub(AROUND).max(self.before);
        let to = if is_last { there } else { end + AROUND };
        let samples = self.samples[from - self.before..to - self.before].to_vec();
        let seconds = |sample: usize| sample as f32 / RATE as f32;
        let own = if self.begin == 0 { f32::MIN } else { seconds(self.begin) };
        let own = own..if is_last { f32::MAX } else { seconds(end) };
        let part = Part { samples, at: seconds(from), own };
        self.begin = if is_last { there } else { end };
        let keep = self.begin.saturating_sub(AROUND).max(self.before);
        self.samples.drain(..keep - self.before);
        self.before = keep;
        Some(part)
    }
}

/// A file or something like it, of which the length is known.
pub struct Whole<R>(pub R, pub u64);

impl<R: Read> Read for Whole<R> {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(to)
    }
}

impl<R: Seek> Seek for Whole<R> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

impl<R: Read + Seek + Send + Sync> MediaSource for Whole<R> {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.1)
    }
}
