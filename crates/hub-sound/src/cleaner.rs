//! From the microphone to something worth sending.

use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{AdaptiveDigital, EchoCanceller, GainController2, MaxProcessingRate, Pipeline},
};

use crate::{Frame, Noise, RATE, Result, SILENCE, SoundError};

/// What the person wants others to hear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wanted {
    /// Voices, and nothing else.
    #[default]
    Voices,
    /// Everything in the room, such as an instrument. Only the echo is taken out.
    Everything,
}

/// One piece of sound after cleaning.
pub struct Clean {
    /// Without echo, for a computer that listens. Taking out noise makes it harder for them to understand.
    pub plain: Frame,
    /// Without echo and noise and with even volume, for people. One piece later than `plain`.
    pub voice: Frame,
    /// How many decibels the voice is louder than the noise, from -15 to 35.
    pub clearness: f32,
}

pub struct Cleaner {
    echo: AudioProcessing,
    noise: Noise,
    volume: AudioProcessing,
    pub wanted: Wanted,
}

fn part(config: Config) -> AudioProcessing {
    let pipeline = Pipeline { maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz, ..Pipeline::default() };
    AudioProcessing::builder()
        .config(Config { pipeline, ..config })
        .capture_config(StreamConfig::new(RATE as u32, 1))
        .render_config(StreamConfig::new(RATE as u32, 1))
        .build()
}

fn failed(error: impl std::fmt::Debug) -> SoundError {
    SoundError::Echo(format!("{error:?}"))
}

impl Cleaner {
    pub fn new() -> Result<Self> {
        Ok(Self {
            echo: part(Config { echo_canceller: Some(EchoCanceller::default()), ..Config::default() }),
            noise: Noise::new()?,
            volume: part(Config {
                gain_controller2: Some(GainController2 {
                    adaptive_digital: Some(AdaptiveDigital { initial_gain_db: 6., ..AdaptiveDigital::default() }),
                    ..GainController2::default()
                }),
                ..Config::default()
            }),
            wanted: Wanted::default(),
        })
    }

    /// Everything the speakers play has to come through here before the microphone hears it, also what other programs
    /// play. Otherwise it comes back to the others as an echo.
    pub fn played(&mut self, sound: &Frame) -> Result<()> {
        let mut ignored = SILENCE;
        self.echo.process_render_f32(&[sound], &mut [&mut ignored]).map_err(failed)
    }

    pub fn clean(&mut self, microphone: &Frame) -> Result<Clean> {
        let mut plain = SILENCE;
        self.echo.process_capture_f32(&[microphone], &mut [&mut plain]).map_err(failed)?;
        let mut quiet = plain;
        let clearness = self.noise.filter(&mut quiet)?;
        let voice = match self.wanted {
            Wanted::Voices => {
                let mut voice = SILENCE;
                self.volume.process_capture_f32(&[&quiet], &mut [&mut voice]).map_err(failed)?;
                voice
            }
            Wanted::Everything => plain,
        };
        Ok(Clean { plain, voice, clearness })
    }

    /// The microphone or the speakers are other ones now.
    pub fn forget(&mut self) {
        self.noise.forget();
        self.echo = part(Config { echo_canceller: Some(EchoCanceller::default()), ..Config::default() });
    }
}
