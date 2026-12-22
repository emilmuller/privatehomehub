//! Understands pictures and words, on the hub itself.
//!
//! A model turns a picture into a list of numbers, and a text into another. The better the text describes the picture,
//! the closer the two lists are. That is all it takes to find photos of anything in any language, without anyone
//! having to tag them. Nothing leaves the hub: only the model is downloaded, once.

mod model;
mod tokenizer;
mod vector;
mod weights;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aws_lc_rs::digest;
use futures::StreamExt;
use image::{DynamicImage, imageops::FilterType};
use tokio::io::AsyncWriteExt;

use model::{ImageTower, TextTower};
pub use vector::Vector;
use weights::Weights;

#[derive(Debug, thiserror::Error)]
pub enum VisionError {
    #[error("the model cannot be used: {0}")]
    Model(#[from] candle_core::Error),
    #[error("the model's file cannot be read: {0}")]
    File(#[from] std::io::Error),
    #[error("the model cannot be downloaded: {0}")]
    Download(#[from] reqwest::Error),
    #[error("{0} is damaged or not what it should be")]
    Damaged(&'static str),
    #[error("the model crashed")]
    Crashed(#[from] tokio::task::JoinError),
}

pub type Result<T, E = VisionError> = std::result::Result<T, E>;

/// A file that has to be there, and what must be in it.
struct Download {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
}

/// A size of the model. Vectors of different kinds cannot be compared, so each remembers which one made it.
pub struct Kind {
    /// Stored with every vector.
    pub name: &'static str,
    /// Pictures are looked at as squares with sides this long.
    resolution: u32,
    heads: usize,
    /// How well a picture and a text must match at least. Lower values are mostly noise.
    pub relevant: f32,
    weights: Download,
    vocabulary: Download,
}

/// SigLIP 2 by Google DeepMind, base size. Apache 2.0, trained on 109 languages.
pub const SIGLIP2_BASE: Kind = Kind {
    name: "siglip2-b16-256",
    resolution: 256,
    heads: 12,
    relevant: 0.08,
    weights: Download {
        name: "siglip2_b16_256.npz",
        url: "https://storage.googleapis.com/big_vision/siglip2/siglip2_b16_256.npz",
        sha256: "24c2c48f69f40ab4635fcb6fb5adf17eefbd1f26198aabf298640230d711b873",
    },
    vocabulary: Download {
        name: "gemma_tokenizer.model",
        url: "https://storage.googleapis.com/big_vision/gemma_tokenizer.model",
        sha256: "6969e64047744a44bb3abfb5c50f8de0f7ed8b571d5444426ef931f651d1a0ef",
    },
};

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
}

/// Something large that is loaded when needed and leaves memory again when nobody has used it for a while.
struct Loaded<T>(Mutex<Option<(Arc<T>, Instant)>>);

impl<T> Loaded<T> {
    fn get(&self, load: impl FnOnce() -> Result<T>) -> Result<Arc<T>> {
        let mut loaded = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let value = match loaded.take() {
            Some((value, _)) => value,
            None => Arc::new(load()?),
        };
        *loaded = Some((value.clone(), Instant::now()));
        Ok(value)
    }

    fn release(&self, unused: Duration) {
        let mut loaded = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.as_ref().is_some_and(|(_, used)| used.elapsed() >= unused) {
            *loaded = None;
        }
    }
}

impl Vision {
    /// Downloads what is missing into `folder`, which takes a while the first time.
    pub async fn open(kind: &'static Kind, folder: &Path) -> Result<Self> {
        tokio::fs::create_dir_all(folder).await?;
        for file in [&kind.vocabulary, &kind.weights] {
            fetch(file, folder).await?;
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
        let background = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|n| format!("vision-{n}"))
            .build()
            .map_err(std::io::Error::other)?;
        let (images, texts) = (Loaded(Mutex::default()), Loaded(Mutex::default()));
        Ok(Self(Arc::new(Inner { kind, folder: folder.into(), background, images, texts })))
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
        tokio::task::spawn_blocking(move || {
            let tower = this.texts.get(|| {
                let vocabulary = std::fs::read(this.folder.join(this.kind.vocabulary.name))?;
                TextTower::load(this.weights()?, &vocabulary, this.kind.heads)
            })?;
            tower.read(&text)
        })
        .await?
    }

    /// Frees the memory of what nobody has used for this long. It is loaded again when needed.
    pub fn release(&self, unused: Duration) {
        self.0.images.release(unused);
        self.0.texts.release(unused);
    }
}

impl Inner {
    fn weights(&self) -> Result<Weights> {
        Weights::open(&self.folder.join(self.kind.weights.name))
    }
}

/// The name only appears once the content is complete and checked, so whatever has it can be trusted.
async fn fetch(file: &Download, folder: &Path) -> Result<()> {
    let path = folder.join(file.name);
    if tokio::fs::try_exists(&path).await? {
        return Ok(());
    }
    tracing::info!("Downloading {}", file.name);
    let partial = folder.join(format!("{}.part", file.name));
    let mut out = tokio::fs::File::create(&partial).await?;
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut content = reqwest::get(file.url).await?.error_for_status()?.bytes_stream();
    while let Some(bytes) = content.next().await {
        let bytes = bytes?;
        hash.update(&bytes);
        out.write_all(&bytes).await?;
    }
    out.sync_all().await?;
    drop(out);
    if data_encoding::HEXLOWER.encode(hash.finish().as_ref()) != file.sha256 {
        tokio::fs::remove_file(&partial).await?;
        return Err(VisionError::Damaged(file.name));
    }
    tokio::fs::rename(&partial, &path).await?;
    Ok(())
}
