//! Understands what texts mean, on the hub itself.
//!
//! A model turns each text into a list of numbers. The closer two texts are in what they say, the closer their lists are,
//! in whatever words or language they say it. `hub-search` finds things with that. Nothing leaves the hub: only the
//! model is downloaded, once.

mod divide;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use divide::Divider;
use hub_models::{Download, Loaded, ModelError};
use hub_search::SearchError;
use rten::{Model, ModelOptions, NodeId, RunOptions, ThreadPool};
use rten_tensor::{NdTensor, prelude::*};

#[derive(Debug, thiserror::Error)]
pub enum MeaningError {
    #[error(transparent)]
    Missing(#[from] ModelError),
    #[error("the model for meanings cannot be used: {0}")]
    Model(String),
    #[error("the model crashed")]
    Crashed(#[from] tokio::task::JoinError),
}

pub type Result<T, E = MeaningError> = std::result::Result<T, E>;

/// A model that can be chosen.
pub struct Kind {
    /// Stored with everything it reads. Numbers of different models cannot be compared.
    pub name: &'static str,
    /// How much there is to download.
    pub bytes: u64,
    /// How close two texts are that have nothing to do with each other, and two that say the same.
    range: (f32, f32),
    summary: Summary,
    vocabulary: Vocabulary,
    /// Arranges the weights for the processor once instead of for every text. That takes half as much memory again, and
    /// makes a model of whole numbers answer in a third of the time.
    arranged: bool,
    model: Download,
    tokenizer: Download,
}

impl Kind {
    /// How much of it is in this folder, from 0 to 1. Less than 1 while it is being downloaded.
    pub async fn downloaded(&self, folder: &Path) -> f32 {
        let mut there = 0;
        for file in [&self.model, &self.tokenizer] {
            match tokio::fs::metadata(folder.join(file.name)).await {
                Ok(whole) => there += whole.len(),
                Err(_) => there += tokio::fs::metadata(file.partial(folder)).await.map_or(0, |part| part.len()),
            }
        }
        (there as f32 / self.bytes as f32).min(1.0)
    }
}

/// How the numbers of all tokens become those of the text.
enum Summary {
    Mean,
    /// The first token stands for all of them.
    First,
}

enum Vocabulary {
    /// Joins letters to pieces, the most frequent pairs first.
    Pairs,
    /// Looks for the most likely pieces.
    Likely,
}

/// bekko-embedding-v1-a25m by Yuichi Tateno, from mmBERT. MIT licence. Reads Norwegian and English about as well as models
/// ten times its size, and runs on anything. Only its table of words is in whole numbers, which nobody can tell from the
/// original.
pub const SMALL: Kind = Kind {
    name: "bekko-embedding-v1-a25m",
    bytes: 234_000_000,
    range: (0.15, 0.6),
    summary: Summary::Mean,
    vocabulary: Vocabulary::Pairs,
    arranged: false,
    model: Download {
        name: "bekko-embedding-v1-a25m.onnx",
        url: "https://huggingface.co/hotchpotch/bekko-embedding-v1-a25m/resolve/44f0b8af0f487acd0ccf1a7cb7ae7a29a6dfc09c/onnx/model.onnx",
        sha256: "d676a3d4f769e63de4bf6778068761eced1721f29b1b6909e94b3f9544e2edd3",
    },
    tokenizer: Download {
        name: "bekko-embedding-v1-a25m.tokenizer.json",
        url: "https://huggingface.co/hotchpotch/bekko-embedding-v1-a25m/resolve/44f0b8af0f487acd0ccf1a7cb7ae7a29a6dfc09c/tokenizer.json",
        sha256: "8bd47075711f75a143d1b78e01a41cc65c1c591b00d3cfeffc23db07adce1392",
    },
};

/// BGE-M3 by the Beijing Academy of Artificial Intelligence, in whole numbers by onnx-community. MIT licence. Finds the
/// right text first more often, and takes several times as long and five times the memory.
pub const STRONG: Kind = Kind {
    name: "bge-m3-int8",
    bytes: 586_000_000,
    range: (0.32, 0.65),
    summary: Summary::First,
    vocabulary: Vocabulary::Likely,
    arranged: true,
    model: Download {
        name: "bge-m3-int8.onnx",
        url: "https://huggingface.co/onnx-community/bge-m3-ONNX/resolve/25b9af8e87a38eb120cfe87125383677b9cd309e/onnx/model_int8.onnx",
        sha256: "2237f770aad5c71bbc1fc2d361a57f9a37400574cc9eff32626f0cdb49234730",
    },
    tokenizer: Download {
        name: "bge-m3.tokenizer.json",
        url: "https://huggingface.co/BAAI/bge-m3/resolve/5617a9f61b028005a4858fdac845db406aefb181/tokenizer.json",
        sha256: "21106b6d7dab2952c1d496fb21d5dc9db75c28ed361a05f5020bbba27810dd08",
    },
};

/// `hub-search` cuts texts into pieces of about 300 tokens. This leaves room for languages that need more of them.
const LONGEST: usize = 1024;

/// What somebody looks for is short. More threads would wait for each other longer than they work.
const FOR_QUESTIONS: usize = 4;

/// A model on this computer, ready to use. Cheap to clone.
#[derive(Clone)]
pub struct Local(Arc<Inner>);

struct Inner {
    kind: &'static Kind,
    folder: PathBuf,
    divider: Divider,
    network: Loaded<Network>,
    for_questions: Arc<ThreadPool>,
    /// Each reads a text of its own, which is a good deal faster than all of them reading one together.
    readers: Mutex<Vec<Arc<ThreadPool>>>,
    questions: Questions,
}

impl Local {
    /// Downloads what is missing into `folder`, which takes a while the first time. Reads with half of the processor.
    pub async fn open(kind: &'static Kind, folder: &Path) -> Result<Self> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
        Self::open_with(kind, folder, threads).await
    }

    /// Reads with this many threads.
    pub async fn open_with(kind: &'static Kind, folder: &Path, threads: usize) -> Result<Self> {
        let tokenizer = kind.tokenizer.read(folder).await?;
        kind.model.fetch(folder).await?;
        let folder = folder.to_owned();
        tokio::task::spawn_blocking(move || {
            let divider = match kind.vocabulary {
                Vocabulary::Pairs => Divider::pairs(&tokenizer),
                Vocabulary::Likely => Divider::likely(&tokenizer),
            }
            .ok_or(ModelError::Damaged(kind.tokenizer.name))?;
            let threads = threads.max(1);
            let pool = |threads| Arc::new(ThreadPool::with_num_threads(threads));
            Ok(Self(Arc::new(Inner {
                kind,
                folder,
                divider,
                network: Loaded::default(),
                for_questions: pool(threads.min(FOR_QUESTIONS)),
                readers: Mutex::new((0..threads).map(|_| pool(1)).collect()),
                questions: Questions::default(),
            })))
        })
        .await?
    }

    pub fn kind(&self) -> &'static Kind {
        self.0.kind
    }

    /// Loads the model, so that the first question does not have to wait for it.
    pub async fn expect(&self) -> Result<()> {
        let this = self.0.clone();
        tokio::task::spawn_blocking(move || this.network().map(drop)).await?
    }

    /// Frees the memory of the model if nobody has used it for this long. It is loaded again when needed.
    pub fn release(&self, unused: Duration) {
        self.0.network.release(unused);
    }
}

/// Blocks, for seconds if there is much to read.
impl hub_search::Model for Local {
    fn name(&self) -> &str {
        self.0.kind.name
    }

    fn read(&self, texts: &[&str], is_question: bool) -> hub_search::Result<Vec<Vec<f32>>> {
        let read = if is_question { self.0.answer(texts) } else { self.0.read(texts) };
        read.map_err(|error| SearchError::Model(error.to_string()))
    }

    fn range(&self) -> (f32, f32) {
        self.0.kind.range
    }

    fn get_ready(&self) {
        let this = self.0.clone();
        std::thread::spawn(move || {
            if let Err(error) = this.network() {
                tracing::warn!("The model for meanings cannot be loaded: {error}");
            }
        });
    }
}

impl Inner {
    fn network(&self) -> Result<Arc<Network>> {
        self.network.get(|| Network::load(self.kind, &self.folder))
    }

    fn answer(&self, questions: &[&str]) -> Result<Vec<Vec<f32>>> {
        let _asking = self.questions.ask();
        let network = self.network()?;
        questions.iter().map(|text| network.read(&self.divider.tokens(text, LONGEST), &self.for_questions)).collect()
    }

    fn read(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        let network = self.network()?;
        let mut waiting: Vec<(usize, Vec<i32>)> =
            texts.iter().map(|text| self.divider.tokens(text, LONGEST)).enumerate().collect();
        // The longest first, so that nobody begins with one when all others are done.
        waiting.sort_by_key(|(_, tokens)| std::cmp::Reverse(tokens.len()));
        let next = AtomicUsize::new(0);
        let work = |reader: &Arc<ThreadPool>| {
            let mut read = Vec::new();
            while let Some((place, tokens)) = waiting.get(next.fetch_add(1, Ordering::Relaxed)) {
                self.questions.wait();
                read.push((*place, network.read(tokens, reader)?));
            }
            Ok(read)
        };
        // Held until everything is read, so that never more threads read than there should be.
        let readers = lock(&self.readers);
        let read: Result<Vec<_>> = std::thread::scope(|scope| {
            let readers: Vec<_> = readers.iter().take(texts.len()).map(|reader| scope.spawn(|| work(reader))).collect();
            readers
                .into_iter()
                .map(|reader| reader.join().unwrap_or_else(|_| Err(MeaningError::Model("it crashed".into()))))
                .collect()
        });
        let mut read: Vec<(usize, Vec<f32>)> = read?.into_iter().flatten().collect();
        read.sort_by_key(|(place, _)| *place);
        Ok(read.into_iter().map(|(_, numbers)| numbers).collect())
    }
}

/// Somebody waits for the answer to a question, and nobody for what is read in the background.
#[derive(Default)]
struct Questions {
    asked: Mutex<usize>,
    answered: Condvar,
}

struct Asking<'a>(&'a Questions);

impl Questions {
    fn ask(&self) -> Asking<'_> {
        *lock(&self.asked) += 1;
        Asking(self)
    }

    fn wait(&self) {
        let _none = self.answered.wait_while(lock(&self.asked), |asked| *asked > 0);
    }
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        *lock(&self.0.asked) -= 1;
        self.0.answered.notify_all();
    }
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

fn failed(error: impl std::fmt::Display) -> MeaningError {
    MeaningError::Model(error.to_string())
}

struct Network {
    model: Model,
    tokens: NodeId,
    /// Which tokens count. All of them do, because every text is read on its own.
    counts: NodeId,
    summary: &'static Summary,
}

impl Network {
    fn load(kind: &'static Kind, folder: &Path) -> Result<Self> {
        let mut options = ModelOptions::with_all_ops();
        options.prepack_weights(kind.arranged);
        let model = options.load_file(folder.join(kind.model.name)).map_err(failed)?;
        let input = |name| model.node_id(name).map_err(failed);
        let (tokens, counts) = (input("input_ids")?, input("attention_mask")?);
        Ok(Self { model, tokens, counts, summary: &kind.summary })
    }

    fn read(&self, tokens: &[i32], threads: &Arc<ThreadPool>) -> Result<Vec<f32>> {
        let shape = [1, tokens.len()];
        let input = vec![
            (self.tokens, NdTensor::from_data(shape, tokens.to_vec()).into()),
            (self.counts, NdTensor::<i32, 2>::full(shape, 1).into()),
        ];
        let options = RunOptions::default().with_thread_pool(Some(threads.clone()));
        let output = *self.model.output_ids().first().ok_or_else(|| failed("it says nothing"))?;
        let [read] = self.model.run_n(input, [output], Some(options)).map_err(failed)?;
        let read: NdTensor<f32, 3> = read.try_into().map_err(failed)?;
        let (count, width) = match self.summary {
            Summary::Mean => (read.size(1), read.size(2)),
            Summary::First => (1, read.size(2)),
        };
        let mut numbers = vec![0.0; width];
        for token in 0..count {
            for (n, sum) in numbers.iter_mut().enumerate() {
                *sum += read[[0, token, n]];
            }
        }
        let length = numbers.iter().map(|number| number * number).sum::<f32>().sqrt();
        if !length.is_finite() || length == 0.0 {
            return Err(failed("it made something that is not a number"));
        }
        numbers.iter_mut().for_each(|number| *number /= length);
        Ok(numbers)
    }
}
