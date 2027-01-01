//! Writes down what is said in recordings and videos, on the hub itself.
//!
//! A model listens to half a minute at a time and gives the words with when they are said. Nothing leaves the hub: only
//! the models are downloaded, once there is something to listen to.

mod network;
mod sound;
mod words;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hub_models::{Download, Loaded, ModelError};
use hub_tasks::in_background;
use rten::ThreadPool;
use tokio::sync::Semaphore;

pub use sound::{Sound, Whole};
pub use words::Word;

use network::Network;
use sound::Part;
use words::sure;

#[derive(Debug, thiserror::Error)]
pub enum HearingError {
    #[error(transparent)]
    Missing(#[from] ModelError),
    #[error("the model for speech cannot be used: {0}")]
    Model(String),
    #[error("the model crashed")]
    Crashed(#[from] tokio::task::JoinError),
}

pub type Result<T, E = HearingError> = std::result::Result<T, E>;

/// A model that understands some languages.
pub struct Kind {
    pub name: &'static str,
    /// How much there is to download.
    pub bytes: u64,
    encoder: Download,
    decoder: Download,
    /// Makes of the sound what the encoder looks at.
    ear: Download,
    vocabulary: Download,
}

macro_rules! kind {
    ($name:literal, $folder:literal, $bytes:literal, $encoder:literal, $decoder:literal, $ear:literal) => {
        Kind {
            name: $name,
            bytes: $bytes,
            encoder: kind!($name, $folder, "encoder-model.int8.onnx", $encoder),
            decoder: kind!($name, $folder, "decoder_joint-model.int8.onnx", $decoder),
            ear: kind!($name, $folder, "nemo128.onnx", $ear),
            // They all write with the same pieces of words.
            vocabulary: kind!(
                $name,
                $folder,
                "vocab.txt",
                "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"
            ),
        }
    };
    ($name:literal, $folder:literal, $file:literal, $sha256:expr) => {
        Download {
            name: concat!($name, ".", $file),
            url: concat!("https://huggingface.co/", $folder, "/", $file),
            sha256: $sha256,
        }
    };
}

/// Parakeet TDT 0.6B v3 by NVIDIA, in whole numbers by Ilya Stupakov. Understands 25 languages of Europe and finds out
/// by itself which one it hears. Norwegian is not among them.
pub const EUROPEAN: Kind = kind!(
    "parakeet-tdt-0.6b-v3",
    "istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/676e7dfc730a954fba4463b3c03611ab513fa273",
    670_619_706,
    "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09",
    "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70",
    "a9fde1486ebfcc08f328d75ad4610c67835fea58c73ba57e3209a6f6cf019e9f"
);

/// Pianissimo by Klang AI is Parakeet after many more hours of one language. This one knows Norwegian.
pub const NORWEGIAN: Kind = kind!(
    "pianissimo-no",
    "KlangAI/pianissimo-no-onnx/resolve/787efb7be7493f05df20fa8693772d68ce1f3304",
    702_026_503,
    "dda868690225e5348ac1c2cc31957959afe1970119bd6542559f6845a111309a",
    "073abf9dfd0ce7b6599dd601d42282b2f080da10afae634f2c7989b153295314",
    "5b4a84c52eeaa615dc46d781cc7e4598f9b432184831d57493c48adcd01371a9"
);

pub const SWEDISH: Kind = kind!(
    "pianissimo-sv",
    "KlangAI/pianissimo-sv-onnx/resolve/63730c6021234f26b9bbae9a07a04fec39e7a52e",
    660_572_380,
    "13288a5f4f009bf6bf8a3260044d098f6922e8caf1c564521d4962fa5749f66c",
    "0f9213242acd8874f2717c5e3cdb888d4e7673ddf3abb9ee3a2fd2eaf0acdd03",
    "5b4a84c52eeaa615dc46d781cc7e4598f9b432184831d57493c48adcd01371a9"
);

pub const DANISH: Kind = kind!(
    "pianissimo-da",
    "KlangAI/pianissimo-da-onnx/resolve/07f0f281017b06158012e463a60ee0e9b4817cab",
    684_186_493,
    "c24b31ad20d0ca17f7fda376edd36f2c3384fe3da2d55f25986a5cb190c7753d",
    "90035d9a36a8fb3aacb6ae5ce8bf03c1505566fae0b35ec5306d36bc9078655a",
    "5b4a84c52eeaa615dc46d781cc7e4598f9b432184831d57493c48adcd01371a9"
);

impl Kind {
    /// The one for what people speak in a country.
    pub fn spoken_in(country: Option<&str>) -> &'static Self {
        match country {
            Some("NO" | "SJ") => &NORWEGIAN,
            Some("SE" | "AX") => &SWEDISH,
            Some("DK" | "FO" | "GL") => &DANISH,
            _ => &EUROPEAN,
        }
    }

    /// How much of it is in this folder, from 0 to 1. Less than 1 while it is being downloaded.
    pub async fn downloaded(&self, folder: &Path) -> f32 {
        let mut there = 0;
        for file in [&self.encoder, &self.decoder, &self.ear, &self.vocabulary] {
            match tokio::fs::metadata(folder.join(file.name)).await {
                Ok(whole) => there += whole.len(),
                Err(_) => there += tokio::fs::metadata(file.partial(folder)).await.map_or(0, |part| part.len()),
            }
        }
        (there as f32 / self.bytes as f32).min(1.)
    }
}

/// How sure a model is of nearly everything in the language that it knows best. Below that, another one may know the language
/// better. Of 25 sentences each from FLEURS, the Norwegian model was less sure of no Norwegian one, of 14 in English and of
/// 21 in Swedish. With this and [`SURER`], 5% of the Norwegian words are wrong, 8% of the English and 23% of the Swedish
/// ones, and with only the Norwegian model it is 58% of the Swedish ones (`examples/score.rs`).
const CLEAR: f32 = 0.95;
/// So much surer another model has to be. The one for Europe takes Norwegian for bad Swedish and is quite sure of it, so
/// for somebody who mumbles in Norwegian, the one for Norwegian still has to win.
const SURER: f32 = 0.02;
/// As many parts are listened to before somebody else gets their turn. Two minutes of sound.
const AT_A_TIME: usize = 4;

/// Listens with the model for what people at home speak, and to what that one does not understand with the one for all
/// of Europe. Cheap to clone.
#[derive(Clone)]
pub struct Hearing(Arc<Inner>);

struct Inner {
    folder: PathBuf,
    first: Ear,
    other: Option<Ear>,
    threads: Arc<ThreadPool>,
    /// The models are large, so that there is only ever one in memory, and one sound that is listened to.
    turn: Semaphore,
}

struct Ear {
    kind: &'static Kind,
    network: Arc<Loaded<Network>>,
}

/// What was said in a sound, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    pub words: Vec<Word>,
    /// There is more, which was not listened to.
    pub is_cut: bool,
}

impl Hearing {
    /// Downloads nothing yet.
    pub fn new(folder: impl Into<PathBuf>, first: &'static Kind) -> Self {
        Self::with(folder.into(), first, (first.name != EUROPEAN.name).then_some(&EUROPEAN))
    }

    /// Asks no other model when this one is unsure, to measure how good it is by itself.
    pub fn only(folder: impl Into<PathBuf>, kind: &'static Kind) -> Self {
        Self::with(folder.into(), kind, None)
    }

    fn with(folder: PathBuf, first: &'static Kind, other: Option<&'static Kind>) -> Self {
        let ear = |kind| Ear { kind, network: Arc::default() };
        // Everything else that the computer does comes first.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
        let threads = Arc::new(in_background(|| ThreadPool::with_num_threads(threads)));
        let turn = Semaphore::new(1);
        Self(Arc::new(Inner { folder, first: ear(first), other: other.map(ear), threads, turn }))
    }

    /// Goes with everything that was heard, to listen again to what an older model did not understand.
    pub fn name(&self) -> &'static str {
        self.0.first.kind.name
    }

    /// Writes down what is said in about the first `seconds`. That takes some seconds a minute.
    pub async fn listen(&self, sound: Sound, seconds: f32) -> Result<Heard> {
        let mut parts = sound.parts();
        let mut heard = Heard::default();
        // The one for home always comes first, also after a minute in another language: the other one would be sure enough
        // of what it takes for Swedish.
        let first = &self.0.first;
        loop {
            let _turn = self.0.turn.acquire().await;
            let next: Vec<Part>;
            (parts, next) = tokio::task::spawn_blocking(move || {
                let next = parts.by_ref().take(AT_A_TIME).collect();
                (parts, next)
            })
            .await?;
            let all = next.len();
            let next: Vec<_> = next.into_iter().take_while(|part| part.own.start < seconds).map(Arc::new).collect();
            heard.is_cut = next.len() < all;
            let mut said = self.0.hear(first, next.clone()).await?;
            if let Some(another) = &self.0.other {
                let is_unclear = |said: &[Word]| sure(said) < CLEAR;
                let unclear: Vec<usize> = (0..said.len()).filter(|part| is_unclear(&said[*part])).collect();
                if !unclear.is_empty() {
                    first.network.release(Duration::ZERO);
                    let again = unclear.iter().map(|part| next[*part].clone()).collect();
                    for (part, again) in unclear.into_iter().zip(self.0.hear(another, again).await?) {
                        if sure(&again) > sure(&said[part]) + SURER {
                            said[part] = again;
                        }
                    }
                    another.network.release(Duration::ZERO);
                }
            }
            heard.words.extend(said.into_iter().flatten());
            if all < AT_A_TIME || heard.is_cut {
                return Ok(heard);
            }
        }
    }

    /// Lets go of the models if nobody has needed them for this long.
    pub fn release(&self, unused: Duration) {
        for ear in [Some(&self.0.first), self.0.other.as_ref()].into_iter().flatten() {
            ear.network.release(unused);
        }
    }
}

impl Inner {
    /// The words of each part.
    async fn hear(&self, ear: &Ear, parts: Vec<Arc<Part>>) -> Result<Vec<Vec<Word>>> {
        let kind = ear.kind;
        for file in [&kind.encoder, &kind.decoder, &kind.ear, &kind.vocabulary] {
            file.fetch(&self.folder).await?;
        }
        let (network, folder, threads) = (ear.network.clone(), self.folder.clone(), self.threads.clone());
        tokio::task::spawn_blocking(move || {
            let network = network.get(|| Network::open(kind, &folder, threads))?;
            parts.iter().map(|part| network.hear(part)).collect()
        })
        .await?
    }
}

impl Heard {
    /// The words in paragraphs, each with when it begins, in seconds. A pause begins another, and so does the first
    /// sentence after enough words.
    pub fn paragraphs(&self) -> Vec<(f32, String)> {
        /// Seconds in which nobody says anything.
        const PAUSE: f32 = 2.;
        const LONG: usize = 400;
        let mut paragraphs: Vec<(f32, String)> = Vec::new();
        let mut last: Option<&Word> = None;
        for word in &self.words {
            let ends = last.is_some_and(|last| {
                let is_sentence = last.text.ends_with(['.', '?', '!']);
                let is_long = paragraphs.last().is_some_and(|(_, text)| text.len() > LONG);
                word.begins - last.ends > PAUSE || is_sentence && is_long
            });
            match paragraphs.last_mut() {
                Some((_, text)) if !ends => {
                    text.push(' ');
                    text.push_str(&word.text);
                }
                _ => paragraphs.push((word.begins, word.text.clone())),
            }
            last = Some(word);
        }
        paragraphs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_become_paragraphs() {
        let word = |text: &str, begins: f32| Word { text: text.into(), begins, ends: begins + 0.4, sure: 1. };
        let mut words = vec![word("Hei", 0.), word("du.", 0.5), word("Er", 4.), word("du", 4.5), word("der?", 5.)];
        let heard = |words: &[Word]| Heard { words: words.to_vec(), is_cut: false }.paragraphs();
        assert_eq!(heard(&words), [(0., "Hei du.".to_owned()), (4., "Er du der?".to_owned())]);
        words = (0..300).map(|n| word(if n % 10 == 9 { "end." } else { "word" }, n as f32 / 2.)).collect();
        let long = heard(&words);
        assert!(long.len() == 4 && long[0].1.ends_with("end.") && long[1].1.starts_with("word"), "{long:?}");
        assert!(heard(&[]).is_empty());
    }
}
