//! From the microphone to something worth sending.

use sonora::{
    AudioProcessing, AudioProcessingBuilder, Config, StreamConfig,
    config::{AdaptiveDigital, EchoCanceller, EchoCanceller3Config, GainController2, MaxProcessingRate, Pipeline},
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

fn builder(config: Config) -> AudioProcessingBuilder {
    let pipeline = Pipeline { maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz, ..Pipeline::default() };
    AudioProcessing::builder()
        .config(Config { pipeline, ..config })
        .capture_config(StreamConfig::new(RATE as u32, 1))
        .render_config(StreamConfig::new(RATE as u32, 1))
}

/// The usual settings are careful: whenever both people talk, they turn down the one here so far that the other one
/// hardly understands anything. What matters more is what the filter leaves over, and that is little in a room at home.
/// Each value was chosen by measuring recordings of two people in rooms (`examples/clean_score.rs`): with speakers of
/// normal loudness, a voice comes through at 2.4 instead of 1.5 (PESQ), and the echo alone is still 45 dB quieter.
fn without_echo() -> AudioProcessing {
    let mut echo = EchoCanceller3Config::default();
    // 120 ms of what a room does to a sound, instead of 52.
    echo.filter.refined.length_blocks = 30;
    echo.filter.coarse.length_blocks = 30;
    // It may believe that the filter works as well as it does.
    (echo.erle.max_l, echo.erle.max_h) = (100., 30.);
    let suppressor = &mut echo.suppressor;
    for mask in [&mut suppressor.nearend_tuning.mask_lf, &mut suppressor.nearend_tuning.mask_hf] {
        mask.enr_transparent *= 30.;
        mask.enr_suppress *= 30.;
    }
    // While only the other side talks, everything that is left goes away.
    for mask in [&mut suppressor.normal_tuning.mask_lf, &mut suppressor.normal_tuning.mask_hf] {
        mask.enr_transparent *= 0.7;
        mask.enr_suppress *= 0.7;
    }
    builder(Config { echo_canceller: Some(EchoCanceller::default()), ..Config::default() })
        .echo_canceller3_config(echo)
        .build()
}

fn failed(error: impl std::fmt::Debug) -> SoundError {
    SoundError::Echo(format!("{error:?}"))
}

impl Cleaner {
    pub fn new() -> Result<Self> {
        Ok(Self {
            echo: without_echo(),
            noise: Noise::new()?,
            volume: builder(Config {
                gain_controller2: Some(GainController2 {
                    adaptive_digital: Some(AdaptiveDigital { initial_gain_db: 6., ..AdaptiveDigital::default() }),
                    ..GainController2::default()
                }),
                ..Config::default()
            })
            .build(),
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
        self.echo = without_echo();
    }
}
