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
use hub_extras::{Extra, Files, Needed, needed};
use hub_sound::{Clean, Cleaner, FRAME, Frame, Noise, RATE, Timeline, Wanted};

use crate::{AudioError, Pair, Result, device, pieces::Pieces};

/// Records for as long as it exists. The system shows people that a microphone is on.
pub struct Microphone {
    _streams: Vec<Stream>,
    /// While the filter for noise is being downloaded.
    _filter: Option<Needed>,
    broken: Arc<AtomicBool>,
    wishes: mpsc::Sender<Wish>,
    /// It records from one and takes out the echo of the other.
    pub of: Pair,
}

/// Something that changes while it records.
enum Wish {
    Want(Wanted),
    FilterWith(Box<Noise>),
}

/// More pieces than this never wait. If the computer is that busy, old sound is worth nothing.
const MOST: usize = 20;

/// 10 ms of sound from a device, with when it began and when the system handed it over. In seconds, by a clock that is
/// the same for all devices.
struct Piece {
    sound: Frame,
    began: f64,
    came: f64,
}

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
        let (wishes, wished) = mpsc::channel();
        let filter = filter_noise(&wishes);
        thread::Builder::new()
            .name("microphone".into())
            .spawn(move || clean(&to_clean, &to_remove, &wished, hear))
            .map_err(|error| AudioError::Device(error.to_string()))?;
        for stream in &streams {
            stream.play()?;
        }
        Ok(Self { _streams: streams, _filter: filter, broken, wishes, of })
    }

    /// Whether to let only voices through or everything, such as an instrument.
    pub fn want(&self, wanted: Wanted) {
        _ = self.wishes.send(Wish::Want(wanted));
    }

    /// Somebody pulled the plug. Open another one.
    pub fn is_broken(&self) -> bool {
        self.broken.load(Relaxed)
    }
}

/// Brings the filter for noise, at once if this computer has it. Otherwise it is downloaded, and until then others hear
/// the noise as well, which is better than to hear nothing.
fn filter_noise(wishes: &mpsc::Sender<Wish>) -> Option<Needed> {
    let wishes = wishes.clone();
    let open = move |files: &Files| {
        let network = files.read("noise.onnx").map_err(|error| error.to_string());
        match network.and_then(|network| Noise::new(network).map_err(|error| error.to_string())) {
            // Nobody records any more if nobody wants it.
            Ok(noise) => _ = wishes.send(Wish::FilterWith(Box::new(noise))),
            Err(error) => tracing::warn!("Noise can't be taken out: {error}"),
        }
    };
    if let Some(files) = Extra::NOISE_CANCELLATION.files() {
        open(&files);
        return None;
    }
    let (needed, need) = needed();
    thread::spawn(move || {
        if let Some(files) = Extra::NOISE_CANCELLATION.wait(need) {
            open(&files);
        }
    });
    Some(needed)
}

fn clean(
    to_clean: &Receiver<Piece>,
    to_remove: &Receiver<Piece>,
    wished: &mpsc::Receiver<Wish>,
    mut hear: impl FnMut(Clean),
) {
    let (mut cleaner, mut timeline) = (Cleaner::new(), Timeline::default());
    // Ends when the microphone is dropped.
    while let Ok(said) = to_clean.recv() {
        for wish in wished.try_iter() {
            match wish {
                Wish::Want(wanted) => cleaner.wanted = wanted,
                Wish::FilterWith(noise) => cleaner.filter_with(*noise),
            }
        }
        for played in to_remove.try_iter() {
            timeline.played(&played.sound, played.began, played.came);
        }
        if let Err(error) = cleaner.played(&timeline.during(said.began, said.came)) {
            tracing::debug!("The echo could not be learned: {error}");
        }
        match cleaner.clean(&said.sound) {
            Ok(clean) => hear(clean),
            Err(error) => tracing::warn!("Sound could not be cleaned: {error}"),
        }
    }
}

/// Records from a device, or what it plays if it is one that plays.
fn record(device: &Device, to: SyncSender<Piece>, broken: &Arc<AtomicBool>, input: bool) -> Result<Stream> {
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
    to: SyncSender<Piece>,
    broken: &Arc<AtomicBool>,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let mut pieces = Pieces::new(config.sample_rate, config.channels)?;
    let samples_a_second = f64::from(config.sample_rate) * f64::from(config.channels);
    let mut sound = Vec::new();
    let broken = broken.clone();
    let hear = move |recorded: &[T], info: &cpal::InputCallbackInfo| {
        sound.clear();
        sound.extend(recorded.iter().map(|x| f32::from_sample_(*x)));
        let [recorded, came] =
            [info.timestamp().capture, info.timestamp().callback].map(|at| at.as_nanos() as f64 / 1e9);
        // Windows hands over what the speakers play 10 ms before they do. And not every device knows the time.
        let knows = (-0.1..1.).contains(&(came - recorded));
        let recorded = if knows { recorded } else { came - sound.len() as f64 / samples_a_second };
        let mut began = recorded - pieces.waiting();
        pieces.push(&sound, |sound| {
            // When nobody is quick enough to take it, it is lost.
            _ = to.try_send(Piece { sound, began, came });
            began += FRAME as f64 / RATE as f64;
        });
    };
    Ok(device.build_input_stream(config, hear, move |error| crate::failed(&broken, &error), None)?)
}
