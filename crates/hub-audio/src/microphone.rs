//! Records, and cleans what it records.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};

use cpal::{
    BufferSize, Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, StreamTrait},
};
use hub_sound::{Clean, Cleaner, Frame, SILENCE, Wanted};

use crate::{AudioError, Pair, Result, device, pieces::Pieces};

/// Records for as long as it exists. The system shows people that a microphone is on.
pub struct Microphone {
    _streams: Vec<Stream>,
    broken: Arc<AtomicBool>,
    wishes: mpsc::Sender<Wanted>,
    /// It records from one and takes out the echo of the other.
    pub of: Pair,
}

/// More pieces than this never wait. If the computer is that busy, old sound is worth nothing.
const MOST: usize = 20;

/// How far what is played may run ahead of what is recorded, in pieces. It only has to come first, and how much later
/// the microphone hears it is found out by the part that removes the echo.
const AHEAD: usize = 4;

impl Microphone {
    /// Opens the microphone with this id, or the usual one. `speakers` are those whose sound must not come back as an
    /// echo. Every 10 ms, `hear` gets what was said, on a thread of its own.
    ///
    /// Never call this before the person has asked for something that needs a microphone.
    pub fn open(id: Option<&str>, speakers: Option<&str>, hear: impl FnMut(Clean) + Send + 'static) -> Result<Self> {
        let (broken, of) = (Arc::new(AtomicBool::new(false)), Pair::now(id, speakers));
        let (said, to_clean) = mpsc::sync_channel(MOST);
        let (played, to_remove) = mpsc::sync_channel(MOST);
        let mut streams = vec![record(&device(id, true)?, said, &broken, true)?];
        // Windows lets anybody listen to what the speakers play, whichever program it comes from.
        if cfg!(windows) {
            match device(speakers, false).and_then(|speakers| record(&speakers, played, &broken, false)) {
                Ok(stream) => streams.push(stream),
                Err(error) => tracing::warn!("Echo cannot be taken out: {error}"),
            }
        }
        let cleaner = Cleaner::new().map_err(|error| AudioError::Device(error.to_string()))?;
        let (wishes, wanted) = mpsc::channel();
        thread::Builder::new()
            .name("microphone".into())
            .spawn(move || clean(cleaner, &to_clean, &to_remove, &wanted, hear))
            .map_err(|error| AudioError::Device(error.to_string()))?;
        for stream in &streams {
            stream.play()?;
        }
        Ok(Self { _streams: streams, broken, wishes, of })
    }

    /// Whether to let only voices through or everything, such as an instrument.
    pub fn want(&self, wanted: Wanted) {
        _ = self.wishes.send(wanted);
    }

    /// Somebody pulled the plug. Open another one.
    pub fn is_broken(&self) -> bool {
        self.broken.load(Relaxed)
    }
}

fn clean(
    mut cleaner: Cleaner,
    to_clean: &Receiver<Frame>,
    to_remove: &Receiver<Frame>,
    wanted: &mpsc::Receiver<Wanted>,
    mut hear: impl FnMut(Clean),
) {
    // Ends when the microphone is dropped.
    while let Ok(said) = to_clean.recv() {
        if let Some(wanted) = wanted.try_iter().last() {
            cleaner.wanted = wanted;
        }
        // The system says nothing at all while nothing plays.
        let mut played: Vec<Frame> = to_remove.try_iter().collect();
        if played.is_empty() {
            played.push(SILENCE);
        }
        let skip = played.len().saturating_sub(AHEAD);
        for played in &played[skip..] {
            if let Err(error) = cleaner.played(played) {
                tracing::debug!("The echo could not be learned: {error}");
            }
        }
        match cleaner.clean(&said) {
            Ok(clean) => hear(clean),
            Err(error) => tracing::warn!("Sound could not be cleaned: {error}"),
        }
    }
}

/// Records from a device, or what it plays if it is one that plays.
fn record(device: &Device, to: SyncSender<Frame>, broken: &Arc<AtomicBool>, input: bool) -> Result<Stream> {
    let config = if input { device.default_input_config() } else { device.default_output_config() }?;
    let format = config.sample_format();
    let config = StreamConfig { buffer_size: BufferSize::Default, ..config.config() };
    match format {
        SampleFormat::F32 => record_as::<f32>(device, config, to, broken),
        SampleFormat::I16 => record_as::<i16>(device, config, to, broken),
        SampleFormat::I24 => record_as::<cpal::I24>(device, config, to, broken),
        SampleFormat::I32 => record_as::<i32>(device, config, to, broken),
        other => Err(AudioError::Device(format!("it records as {other}"))),
    }
}

fn record_as<T: SizedSample + Send + 'static>(
    device: &Device,
    config: StreamConfig,
    to: SyncSender<Frame>,
    broken: &Arc<AtomicBool>,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let mut pieces = Pieces::new(config.sample_rate, config.channels)?;
    let mut sound = Vec::new();
    let broken = broken.clone();
    let hear = move |recorded: &[T], _: &cpal::InputCallbackInfo| {
        sound.clear();
        sound.extend(recorded.iter().map(|x| f32::from_sample_(*x)));
        // When nobody is quick enough to take it, it is lost.
        pieces.push(&sound, |piece| _ = to.try_send(piece));
    };
    Ok(device.build_input_stream(config, hear, move |error| crate::failed(&broken, &error), None)?)
}
