//! Takes everything out of a recording that is not a voice.
//!
//! This is DeepFilterNet3 (Schröter and others, MIT or Apache-2.0) in the version that does not wait for what comes
//! next, so it adds 10 ms and no more. `tools/make_noise_filter.py` made the file with the network, which is
//! in `hub-extras`, and `examples/noise_score.rs` compares filters. The network says two things about each piece of sound: how loud each of
//! 32 bands should stay, and, below 5 kHz where voices are, how to put every frequency together from its last five
//! pieces. The second is what brings a voice back that noise had covered.

use std::{borrow::Cow, collections::VecDeque, f32::consts::FRAC_PI_2, sync::Arc};

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex32};
use rten::{Model, NodeId, RunOptions, ThreadPool, Value};
use rten_tensor::{NdTensor, prelude::*};

use crate::{FRAME, Frame, Result, SoundError};

const WINDOW: usize = 2 * FRAME;
const FREQUENCIES: usize = FRAME + 1;
const BANDS: usize = 32;
/// Frequencies that are put together from several pieces.
const FINE: usize = 96;
/// How many pieces.
const PIECES: usize = 5;

/// How quickly the filter gets used to a room: about a second.
const KEEP: f32 = 0.99;

/// Below this many decibels between voice and noise there is no voice, and above this many no noise.
const NO_VOICE: f32 = -15.;
const NO_NOISE: f32 = 35.;

/// Quieter than anything a microphone hears. Nothing has to be worked out then.
const SILENT: f32 = 1e-7;
const SILENT_PIECES: usize = 5;

pub struct Noise {
    network: Model,
    inputs: [NodeId; 2],
    outputs: Vec<NodeId>,
    /// What the network remembers, with the place where it goes in.
    memory: Vec<(NodeId, Value)>,
    beginning: Vec<(NodeId, Value)>,
    threads: Arc<ThreadPool>,

    forward: Arc<dyn RealToComplex<f32>>,
    backward: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    widths: [usize; BANDS],
    before: Frame,
    rest: Frame,
    loudness: [f32; BANDS],
    size: [f32; FINE],
    /// The last pieces as they were recorded, oldest first.
    recorded: VecDeque<Vec<Complex32>>,
    silent: usize,
}

fn failed(error: impl std::fmt::Display) -> SoundError {
    SoundError::Noise(error.to_string())
}

impl Noise {
    /// `network` is the file that `tools/make_noise_filter.py` made.
    pub fn new(network: Cow<'static, [u8]>) -> Result<Self> {
        let network = match network {
            Cow::Borrowed(network) => Model::load_static_slice(network),
            Cow::Owned(network) => Model::load(network),
        };
        let network = network.map_err(failed)?;
        let node = |name: &str| network.node_id(name).map_err(failed);
        let inputs = [node("bands")?, node("spectrum")?];
        let mut outputs = vec![node("gains")?, node("filters")?, node("clearness")?];
        let mut memory = Vec::new();
        for &id in network.input_ids().iter().filter(|id| !inputs.contains(id)) {
            let info = network.node_info(id).ok_or_else(|| failed("an input without a description"))?;
            let name = info.name().and_then(|name| name.strip_suffix("_in")).ok_or_else(|| failed("an odd input"))?;
            let shape = info.shape().ok_or_else(|| failed("an input without a shape"))?;
            let shape = shape.iter().map(|side| match side {
                rten::Dimension::Fixed(length) => Ok(*length),
                rten::Dimension::Symbolic(_) => Err(failed("an input of unknown size")),
            });
            let shape = shape.collect::<Result<Vec<_>>>()?;
            outputs.push(node(&format!("{name}_out"))?);
            memory.push((id, rten_tensor::Tensor::<f32>::zeros(&shape).into()));
        }
        let mut planner = RealFftPlanner::new();
        let mut this = Self {
            network,
            inputs,
            outputs,
            beginning: memory.clone(),
            memory,
            // Pieces are too small to share the work.
            threads: Arc::new(ThreadPool::with_num_threads(1)),
            forward: planner.plan_fft_forward(WINDOW),
            backward: planner.plan_fft_inverse(WINDOW),
            window: window(),
            widths: widths(),
            before: [0.; FRAME],
            rest: [0.; FRAME],
            loudness: [0.; BANDS],
            size: [0.; FINE],
            recorded: VecDeque::new(),
            silent: 0,
        };
        this.forget();
        Ok(this)
    }

    /// Starts again, as after changing the microphone.
    pub fn forget(&mut self) {
        self.memory = self.beginning.clone();
        self.loudness = std::array::from_fn(|n| -60. - 30. * n as f32 / (BANDS - 1) as f32);
        self.size = std::array::from_fn(|n| 0.001 - 0.0009 * n as f32 / (FINE - 1) as f32);
        self.recorded = vec![vec![Complex32::ZERO; FREQUENCIES]; PIECES].into();
        (self.before, self.rest, self.silent) = ([0.; FRAME], [0.; FRAME], 0);
    }

    /// Filters the next piece in place. It comes out one piece later than it went in. Returns how many decibels the
    /// voice is louder than the noise, from -15 for no voice at all to 35 for a voice in a silent room.
    pub fn filter(&mut self, sound: &mut Frame) -> Result<f32> {
        let power = sound.iter().map(|x| x * x).sum::<f32>() / FRAME as f32;
        self.silent = if power < SILENT { self.silent + 1 } else { 0 };
        if self.silent > SILENT_PIECES {
            self.before.copy_from_slice(sound);
            sound.copy_from_slice(&self.rest);
            self.rest = [0.; FRAME];
            return Ok(-15.);
        }

        let recorded = self.hear(sound)?;
        let mut answers = self.ask(&recorded)?;
        let clearness = answers.clearness;
        let mut kept = recorded.clone();
        self.recorded.pop_front();
        self.recorded.push_back(recorded);
        if clearness < NO_VOICE {
            kept.fill(Complex32::ZERO);
        } else if clearness <= NO_NOISE {
            let mut bins = kept.iter_mut();
            for (&width, gain) in self.widths.iter().zip(answers.gains) {
                bins.by_ref().take(width).for_each(|bin| *bin *= gain);
            }
            for (frequency, (bin, filter)) in
                kept.iter_mut().zip(answers.filters.as_chunks::<{ 2 * PIECES }>().0).enumerate()
            {
                let parts = self.recorded.iter().zip(filter.as_chunks::<2>().0);
                *bin = parts.map(|(piece, &[re, im])| piece[frequency] * Complex32::new(re, im)).sum();
            }
        }
        answers.filters.clear();
        self.speak(&mut kept, sound)?;
        Ok(clearness)
    }

    /// The frequencies in this piece and the one before.
    fn hear(&mut self, sound: &Frame) -> Result<Vec<Complex32>> {
        let mut both = [0.; WINDOW];
        both[..FRAME].copy_from_slice(&self.before);
        both[FRAME..].copy_from_slice(sound);
        self.before.copy_from_slice(sound);
        both.iter_mut().zip(&self.window).for_each(|(x, w)| *x *= w / WINDOW as f32);
        let mut frequencies = vec![Complex32::ZERO; FREQUENCIES];
        self.forward.process(&mut both, &mut frequencies).map_err(failed)?;
        Ok(frequencies)
    }

    fn speak(&mut self, frequencies: &mut [Complex32], sound: &mut Frame) -> Result<()> {
        // A real sound has nothing else there.
        frequencies[0].im = 0.;
        frequencies[FREQUENCIES - 1].im = 0.;
        let mut both = [0.; WINDOW];
        self.backward.process(frequencies, &mut both).map_err(failed)?;
        both.iter_mut().zip(&self.window).for_each(|(x, w)| *x *= w);
        for (n, x) in sound.iter_mut().enumerate() {
            *x = both[n] + self.rest[n];
        }
        self.rest.copy_from_slice(&both[FRAME..]);
        Ok(())
    }

    fn ask(&mut self, recorded: &[Complex32]) -> Result<Answers> {
        let mut bands = NdTensor::<f32, 4>::zeros([1, 1, 1, BANDS]);
        let mut bins = recorded.iter();
        for (n, &width) in self.widths.iter().enumerate() {
            let power = bins.by_ref().take(width).map(|bin| bin.norm_sqr()).sum::<f32>() / width as f32;
            let loud = 10. * (power + 1e-10).log10();
            self.loudness[n] = loud * (1. - KEEP) + self.loudness[n] * KEEP;
            bands[[0, 0, 0, n]] = (loud - self.loudness[n]) / 40.;
        }
        let mut spectrum = NdTensor::<f32, 4>::zeros([1, 2, 1, FINE]);
        for (n, bin) in recorded.iter().take(FINE).enumerate() {
            self.size[n] = bin.norm() * (1. - KEEP) + self.size[n] * KEEP;
            let usual = self.size[n].sqrt();
            spectrum[[0, 0, 0, n]] = bin.re / usual;
            spectrum[[0, 1, 0, n]] = bin.im / usual;
        }

        let places: Vec<NodeId> = self.memory.iter().map(|(id, _)| *id).collect();
        let mut input = vec![(self.inputs[0], bands.into()), (self.inputs[1], spectrum.into())];
        input.extend(std::mem::take(&mut self.memory).into_iter().map(|(id, value)| (id, value.into())));
        let options = RunOptions::default().with_thread_pool(Some(self.threads.clone()));
        let answers = self.network.run(input, &self.outputs, Some(options));
        let mut answers = answers.inspect_err(|_| self.memory = self.beginning.clone()).map_err(failed)?.into_iter();
        let mut next = || -> Result<Vec<f32>> {
            let answer: rten_tensor::Tensor<f32> =
                answers.next().ok_or_else(|| failed("an answer is missing"))?.try_into().map_err(failed)?;
            Ok(answer.to_vec())
        };
        let (gains, filters, clearness) = (next()?, next()?, next()?);
        self.memory = places.into_iter().zip(answers).collect();
        let clearness = *clearness.first().ok_or_else(|| failed("an empty answer"))?;
        Ok(Answers { gains, filters, clearness })
    }
}

struct Answers {
    gains: Vec<f32>,
    filters: Vec<f32>,
    clearness: f32,
}

/// Two of these on top of each other, half a window apart, add up to one (the window of Vorbis).
fn window() -> Vec<f32> {
    let slope = |n: usize| (FRAC_PI_2 * (n as f32 + 0.5) / FRAME as f32).sin();
    (0..WINDOW).map(|n| (FRAC_PI_2 * slope(n) * slope(n)).sin()).collect()
}

/// How many frequencies are in each band. Bands are as wide as the ear tells sounds apart, but at least two.
fn widths() -> [usize; BANDS] {
    const EAR: f32 = 9.265;
    const NARROW: f32 = 24.7;
    let highest = EAR * (24_000. / (NARROW * EAR)).ln_1p();
    let (mut from, mut owed) = (0, 0);
    let mut widths = std::array::from_fn(|n| {
        let hertz = NARROW * EAR * ((highest * (n + 1) as f32 / BANDS as f32 / EAR).exp() - 1.);
        let to = (hertz / 50.).round() as i32;
        let width = to - from - owed;
        owed = (2 - width).max(0);
        from = to;
        width.max(2) as usize
    });
    let others: usize = widths[..BANDS - 1].iter().sum();
    widths[BANDS - 1] = FREQUENCIES - others;
    widths
}
