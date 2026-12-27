//! The networks of one model. The encoder looks at a whole part of the sound at once, and the decoder goes along what it
//! found and writes a piece of a word wherever one is said.

use std::{path::Path, sync::Arc};

use rten::{Model, NodeId, RunOptions, ThreadPool, Value, ValueOrView};
use rten_tensor::{NdTensor, NdTensorView, prelude::*};

use crate::{
    HearingError, Kind, Result,
    sound::Part,
    words::{Piece, Vocabulary, Word},
};

/// Seconds between two places where the decoder can write.
const STEP: f32 = 0.08;
/// So many steps at most lie between two pieces.
const LONGEST_STEP: usize = 5;
/// As many pieces fit in one place.
const MOST_AT_ONCE: usize = 10;

pub(crate) struct Network {
    ear: Model,
    encoder: Model,
    decoder: Model,
    vocabulary: Vocabulary,
    threads: Arc<ThreadPool>,
}

fn failed(error: impl std::fmt::Display) -> HearingError {
    HearingError::Model(error.to_string())
}

fn input(model: &Model, name: &str) -> Result<NodeId> {
    model.find_node(name).ok_or_else(|| failed(format!("it has no {name}")))
}

fn numbers<const N: usize>(value: Option<Value>) -> Result<NdTensor<f32, N>> {
    value.ok_or_else(|| failed("no answer"))?.try_into().map_err(failed)
}

impl Network {
    /// The files must be there. Blocks for a second or more.
    pub fn open(kind: &Kind, folder: &Path, threads: Arc<ThreadPool>) -> Result<Self> {
        let open = |name: &str| Model::load_file(folder.join(name)).map_err(failed);
        let vocabulary = std::fs::read_to_string(folder.join(kind.vocabulary.name)).map_err(failed)?;
        Ok(Self {
            ear: open(kind.ear.name)?,
            encoder: open(kind.encoder.name)?,
            decoder: open(kind.decoder.name)?,
            vocabulary: Vocabulary::read(&vocabulary).ok_or_else(|| failed("its vocabulary is damaged"))?,
            threads,
        })
    }

    fn run<'a>(
        &self,
        model: &Model,
        inputs: Vec<(&str, ValueOrView<'a>)>,
        outputs: &[&str],
    ) -> Result<std::vec::IntoIter<Value>> {
        let options = RunOptions::default().with_thread_pool(Some(self.threads.clone()));
        let inputs = inputs.into_iter().map(|(name, value)| Ok((input(model, name)?, value))).collect::<Result<_>>()?;
        let outputs = outputs.iter().map(|name| input(model, name)).collect::<Result<Vec<_>>>()?;
        Ok(model.run(inputs, &outputs, Some(options)).map_err(failed)?.into_iter())
    }

    /// The words of a part that are its own. Blocks for seconds.
    pub fn hear(&self, part: &Part) -> Result<Vec<Word>> {
        let sound = NdTensorView::from_data([1, part.samples.len()], &part.samples[..]);
        let length = NdTensor::from_data([1], vec![part.samples.len() as i32]);
        let inputs = vec![("waveforms", sound.into()), ("waveforms_lens", length.into())];
        let mut looks = self.run(&self.ear, inputs, &["features", "features_lens"])?;
        let (looks, length) = looks.next().zip(looks.next()).ok_or_else(|| failed("no answer"))?;
        let inputs = vec![("audio_signal", looks.into()), ("length", length.into())];
        let mut found = self.run(&self.encoder, inputs, &["outputs", "encoded_lengths"])?;
        let places = numbers::<3>(found.next())?;
        let length: NdTensor<i32, 1> = found.next().ok_or_else(|| failed("no answer"))?.try_into().map_err(failed)?;
        // One place after the other, instead of one feature after the other.
        let places = places.permuted([0, 2, 1]).to_tensor();
        let count = (length[[0]] as usize).min(places.size(1));
        let pieces = self.write(places.view(), count, part.at)?;
        let mut words = self.vocabulary.words(&pieces);
        words.retain(|word| part.own.contains(&word.begins));
        Ok(words)
    }

    fn write(&self, places: NdTensorView<f32, 3>, count: usize, at: f32) -> Result<Vec<Piece>> {
        let states = |name: &str| {
            let shape = self.decoder.node_info(input(&self.decoder, name)?).and_then(|about| about.shape());
            let size = |n: usize| match shape.as_ref()?.get(n)? {
                rten::Dimension::Fixed(size) => Some(*size),
                rten::Dimension::Symbolic(_) => None,
            };
            let (layers, wide) = size(0).zip(size(2)).ok_or_else(|| failed("a decoder of another kind"))?;
            Ok::<_, HearingError>(NdTensor::<f32, 3>::zeros([layers, 1, wide]))
        };
        let (mut first, mut second) = (states("input_states_1")?, states("input_states_2")?);
        let wide = places.size(2);
        let mut pieces = Vec::new();
        let (mut place, mut last, mut here) = (0, self.vocabulary.nothing(), 0);
        while place < count {
            let what = places.slice((.., place, ..)).to_vec();
            let what = NdTensor::from_data([1, wide, 1], what);
            let inputs = vec![
                ("encoder_outputs", what.into()),
                ("targets", NdTensor::from_data([1, 1], vec![last as i32]).into()),
                ("target_length", NdTensor::from_data([1], vec![1]).into()),
                ("input_states_1", first.view().into()),
                ("input_states_2", second.view().into()),
            ];
            let mut answer = self.run(&self.decoder, inputs, &["outputs", "output_states_1", "output_states_2"])?;
            let scores = numbers::<4>(answer.next())?.to_vec();
            if scores.len() != self.vocabulary.len() + LONGEST_STEP {
                return Err(failed("a decoder of another kind"));
            }
            let (which, how_far) = scores.split_at(self.vocabulary.len());
            let (piece, step) = (highest(which), highest(how_far));
            let is_said = piece != self.vocabulary.nothing();
            if is_said {
                (first, second) = (numbers(answer.next())?, numbers(answer.next())?);
                last = piece;
                here += 1;
                let begins = at + place as f32 * STEP;
                let ends = begins + step.max(1) as f32 * STEP;
                pieces.push(Piece { id: piece, begins, ends, sure: share(which, piece) });
            }
            // It stays in a place for as long as there is more to write, but not forever.
            if step > 0 || !is_said || here == MOST_AT_ONCE {
                place += step.max(1);
                here = 0;
            }
        }
        Ok(pieces)
    }
}

fn highest(scores: &[f32]) -> usize {
    scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(index, _)| index)
}

/// How likely one of them is among all of them.
fn share(scores: &[f32], which: usize) -> f32 {
    let most = scores[which];
    1. / scores.iter().map(|score| f32::exp(score - most)).sum::<f32>()
}
