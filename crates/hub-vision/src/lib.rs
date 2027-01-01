//! Understands pictures and words, on the hub itself.
//!
//! A model turns a picture into a list of numbers, and a text into another. The better the text describes the picture,
//! the closer the two lists are. That is all it takes to find photos of anything in any language, without anyone
//! having to tag them. Nothing leaves the hub: only the model is downloaded, once.

mod faces;
mod model;
mod tokenizer;
mod vector;
mod weights;
mod words;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hub_models::{Download, Loaded, ModelError};
use hub_tasks::comes_last;
use image::{DynamicImage, imageops::FilterType};
use parking_lot::Mutex;
use sysinfo::{MemoryRefreshKind, RefreshKind, System};

pub use faces::{Faces, Seen, find_faces};
use model::{ImageTower, TextTower};
pub use vector::Vector;
use weights::Weights;
pub use words::{Line, Words, text_of};

#[derive(Debug, thiserror::Error)]
pub enum VisionError {
    #[error("the model cannot be used: {0}")]
    Model(#[from] candle_core::Error),
    #[error("the model's file cannot be read: {0}")]
    File(#[from] std::io::Error),
    #[error(transparent)]
    Missing(#[from] ModelError),
    #[error("{0} is damaged or not what it should be")]
    Damaged(&'static str),
    #[error("the model for faces cannot be used: {0}")]
    Faces(String),
    #[error("the model for writing cannot be used: {0}")]
    Words(String),
    #[error("the model crashed")]
    Crashed(#[from] tokio::task::JoinError),
}

pub type Result<T, E = VisionError> = std::result::Result<T, E>;

/// A size of the model. Vectors of different kinds cannot be compared, so each remembers which one made it.
pub struct Kind {
    /// Stored with every vector.
    pub name: &'static str,
    /// Pictures are looked at as squares with sides this long.
    resolution: u32,
    heads: usize,
    /// How well a picture and a text must match at least. Lower values are mostly noise.
    pub relevant: f32,
    /// Where half of the pictures show what the text says, and how fast that share grows from there.
    half: (f32, f32),
    /// From here on, two pictures of the same moment show the same.
    pub same: f32,
    weights: Download,
    vocabulary: Download,
}

const VOCABULARY: Download = Download {
    name: "gemma_tokenizer.model",
    url: "https://storage.googleapis.com/big_vision/gemma_tokenizer.model",
    sha256: "6969e64047744a44bb3abfb5c50f8de0f7ed8b571d5444426ef931f651d1a0ef",
};

/// SigLIP 2 by Google DeepMind, base size. Apache 2.0, trained on 109 languages. Runs on anything.
pub const SIGLIP2_BASE: Kind = Kind {
    name: "siglip2-b16-256",
    resolution: 256,
    heads: 12,
    relevant: 0.08,
    half: (0.0883, 88.0),
    same: 0.90,
    weights: Download {
        name: "siglip2_b16_256.npz",
        url: "https://storage.googleapis.com/big_vision/siglip2/siglip2_b16_256.npz",
        sha256: "24c2c48f69f40ab4635fcb6fb5adf17eefbd1f26198aabf298640230d711b873",
    },
    vocabulary: VOCABULARY,
};

/// The same with three times as many numbers. It takes about four times as long for a picture and a download of
/// 4.5 GB, and is much better with smaller languages. Among 800 photos, the right one is one of the first five for 92%
/// of Norwegian descriptions instead of 80%, and for 96% instead of 87% of Danish ones.
pub const SIGLIP2_LARGE: Kind = Kind {
    name: "siglip2-so400m16-256",
    resolution: 256,
    heads: 16,
    relevant: 0.07,
    half: (0.0805, 79.0),
    same: 0.90,
    weights: Download {
        name: "siglip2_so400m16_256.npz",
        url: "https://storage.googleapis.com/big_vision/siglip2/siglip2_so400m16_256.npz",
        sha256: "32c1a028eafb128e6d1a69326c688834869256f8ced0aff2f4fe8246164e3c4e",
    },
    vocabulary: VOCABULARY,
};

impl Kind {
    /// How likely it is that a picture shows what a text says when they are this similar, from 0 to 1. Measured with
    /// 80 things on hundreds of photos of COCO.
    pub fn sure(&self, similarity: f32) -> f32 {
        let (half, slope) = self.half;
        1.0 / (1.0 + (slope * (half - similarity)).exp())
    }

    /// The best one that this computer runs without anybody noticing.
    pub fn for_this_computer() -> &'static Self {
        const ENOUGH_MEMORY: u64 = 24 << 30;
        const ENOUGH_CORES: usize = 8;
        let memory = System::new_with_specifics(RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()))
            .map_or(0, |system| system.total_memory());
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        // What the computer uses for itself is not counted, so what is sold as 24 GB has a little less.
        if memory > ENOUGH_MEMORY / 10 * 9 && cores >= ENOUGH_CORES { &SIGLIP2_LARGE } else { &SIGLIP2_BASE }
    }
}

/// The model, ready to use. Cheap to clone.
#[derive(Clone)]
pub struct Vision(Arc<Inner>);

struct Inner {
    kind: &'static Kind,
    folder: PathBuf,
    /// Pictures are looked at in the background, so they only get half of the processor.
    background: rayon::ThreadPool,
    images: Loaded<ImageTower>,
    texts: Loaded<TextTower>,
    /// Whose text is being read.
    turn: tokio::sync::Mutex<()>,
    /// What the last searches were for, because people open one again or go through its results.
    recent: Mutex<VecDeque<(String, Vector)>>,
}

const RECENT: usize = 50;

impl Vision {
    /// Downloads what is missing into `folder`, which takes a while the first time.
    pub async fn open(kind: &'static Kind, folder: &Path) -> Result<Self> {
        tokio::fs::create_dir_all(folder).await?;
        for file in [&kind.vocabulary, &kind.weights] {
            file.fetch(folder).await?;
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
        let background = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|n| format!("vision-{n}"))
            .start_handler(|_| comes_last())
            .build()
            .map_err(std::io::Error::other)?;
        let (images, texts) = (Loaded::default(), Loaded::default());
        Ok(Self(Arc::new(Inner {
            kind,
            folder: folder.into(),
            background,
            images,
            texts,
            turn: Default::default(),
            recent: Mutex::default(),
        })))
    }

    pub fn kind(&self) -> &'static Kind {
        self.0.kind
    }

    /// What a picture shows. It should be upright.
    pub async fn picture(&self, picture: DynamicImage) -> Result<Vector> {
        let this = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let tower = this.images.get(|| ImageTower::load(&this.weights()?, this.kind.heads))?;
            let side = this.kind.resolution;
            // Squeezed into a square, like the pictures the model learned from.
            let pixels = picture.to_rgb8();
            let pixels = if pixels.dimensions() == (side, side) {
                pixels
            } else {
                image::imageops::resize(&pixels, side, side, FilterType::Triangle)
            };
            this.background.install(|| tower.look(&pixels))
        })
        .await?
    }

    /// What a text describes.
    pub async fn text(&self, text: &str) -> Result<Vector> {
        let (this, text) = (self.0.clone(), text.to_lowercase());
        // Somebody who looks in several places at once asks the same several times. The first one does the work.
        let _turn = self.0.turn.lock().await;
        let recent = || self.0.recent.lock();
        if let Some((_, vector)) = recent().iter().find(|(known, _)| *known == text) {
            return Ok(vector.clone());
        }
        let (text, vector) = tokio::task::spawn_blocking(move || {
            let vector = this.text_tower()?.read(&text)?;
            Ok::<_, VisionError>((text, vector))
        })
        .await??;
        let mut recent = recent();
        recent.truncate(RECENT - 1);
        recent.push_front((text, vector.clone()));
        Ok(vector)
    }

    /// Loads what texts need, so that the first one does not have to wait for it.
    pub async fn expect_text(&self) -> Result<()> {
        let this = self.0.clone();
        tokio::task::spawn_blocking(move || this.text_tower().map(drop)).await?
    }

    /// Frees the memory of what nobody has used for this long. It is loaded again when needed.
    pub fn release(&self, unused: Duration) {
        self.0.images.release(unused);
        self.0.texts.release(unused);
    }
}

impl Inner {
    fn text_tower(&self) -> Result<Arc<TextTower>> {
        self.texts.get(|| {
            let vocabulary = std::fs::read(self.folder.join(self.kind.vocabulary.name))?;
            TextTower::load(self.weights()?, &vocabulary, self.kind.heads)
        })
    }

    fn weights(&self) -> Result<Weights> {
        Weights::open(&self.folder.join(self.kind.weights.name))
    }
}
