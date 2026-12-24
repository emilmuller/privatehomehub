//! Divides texts into the pieces that a model knows, exactly like it was done while it learned.

use std::collections::HashMap;

use serde::Deserialize;
use spm_precompiled::Precompiled;
use tokenizers::{EncodeOptions, Tokenizer};

pub enum Divider {
    Pairs(Box<Tokenizer>),
    Likely(Box<Likely>),
}

impl Divider {
    /// From the file `tokenizer.json` of a model with a BPE vocabulary.
    pub fn pairs(file: &[u8]) -> Option<Self> {
        Some(Self::Pairs(Box::new(tokenizers::from_bytes(file).ok()?)))
    }

    /// From that of a model with a unigram vocabulary.
    pub fn likely(file: &[u8]) -> Option<Self> {
        Some(Self::Likely(Box::new(Likely::new(file)?)))
    }

    /// Begins and ends with the tokens that say so. What is too long loses its end.
    pub fn tokens(&self, text: &str, most: usize) -> Vec<i32> {
        let mut tokens: Vec<i32> = match self {
            Self::Pairs(tokenizer) => {
                let read = tokenizer.encode(text, &EncodeOptions::default()).wait().unwrap_or_default();
                read.iter().flat_map(|read| read.ids()).map(|id| id.cast_signed()).collect()
            }
            Self::Likely(likely) => likely.tokens(text),
        };
        if tokens.len() > most
            && let Some(end) = tokens.pop()
        {
            tokens.truncate(most - 1);
            tokens.push(end);
        }
        tokens
    }
}

const BEGIN: i32 = 0;
const END: i32 = 2;
/// Stands before every word instead of a space.
const SPACE: char = '▁';
/// How much less likely than the rarest piece something is that is not in the vocabulary.
const UNKNOWN: f64 = 10.0;

/// The way of XLM-RoBERTa. The crate `tokenizers` does the same with twenty times the memory, a quarter of a gigabyte.
pub struct Likely {
    /// The number of each piece, and the logarithm of how likely it is.
    pieces: HashMap<Box<str>, (i32, f64)>,
    /// In characters.
    longest: usize,
    unknown: (i32, f64),
    /// Pieces that count wherever they are, and whether they swallow the space before them.
    fixed: Vec<(String, i32, bool)>,
    /// Writes letters that look the same in the same way.
    letters: Precompiled,
}

#[derive(Deserialize)]
struct File {
    added_tokens: Vec<Added>,
    normalizer: Normalizer,
    model: Vocabulary,
}

#[derive(Deserialize)]
struct Added {
    id: i32,
    content: String,
    lstrip: bool,
}

#[derive(Deserialize)]
struct Normalizer {
    normalizers: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    precompiled_charsmap: Option<String>,
}

#[derive(Deserialize)]
struct Vocabulary {
    unk_id: i32,
    vocab: Vec<(Box<str>, f64)>,
}

impl Likely {
    fn new(file: &[u8]) -> Option<Self> {
        let File { added_tokens, normalizer, model } = serde_json::from_slice(file).ok()?;
        let letters = normalizer.normalizers.into_iter().find_map(|step| step.precompiled_charsmap)?;
        let letters = data_encoding::BASE64.decode(letters.as_bytes()).ok()?;
        let rarest = model.vocab.iter().map(|(_, likely)| *likely).fold(f64::INFINITY, f64::min);
        Some(Self {
            longest: model.vocab.iter().map(|(piece, _)| piece.chars().count()).max()?,
            pieces: (0..).zip(model.vocab).map(|(id, (piece, likely))| (piece, (id, likely))).collect(),
            unknown: (model.unk_id, rarest - UNKNOWN),
            fixed: added_tokens.into_iter().map(|added| (added.content, added.id, added.lstrip)).collect(),
            letters: Precompiled::from(&letters).ok()?,
        })
    }

    fn tokens(&self, text: &str) -> Vec<i32> {
        let mut tokens = vec![BEGIN];
        let mut rest = text;
        loop {
            let fixed = self.fixed.iter().filter_map(|fixed| Some((rest.find(&fixed.0)?, fixed)));
            let Some((at, (piece, id, swallows))) = fixed.min_by_key(|(at, _)| *at) else { break };
            let before = &rest[..at];
            self.divide(if *swallows { before.trim_end() } else { before }, &mut tokens);
            tokens.push(*id);
            rest = &rest[at + piece.len()..];
        }
        self.divide(rest, &mut tokens);
        tokens.push(END);
        tokens
    }

    fn divide(&self, text: &str, tokens: &mut Vec<i32>) {
        let text = self.letters.normalize_string(text);
        if text.is_empty() {
            return;
        }
        let mut words = String::with_capacity(text.len() + 16);
        if !text.starts_with([' ', SPACE]) {
            words.push(SPACE);
        }
        let mut was_space = false;
        for letter in text.chars() {
            if letter != ' ' {
                words.push(letter);
            } else if !was_space {
                words.push(SPACE);
            }
            was_space = letter == ' ';
        }
        let mut from = 0;
        for (at, _) in words.match_indices(SPACE).skip(1).chain([(words.len(), "")]) {
            self.word(&words[from..at], tokens);
            from = at;
        }
    }

    /// Finds the most likely way to put the word together.
    fn word(&self, word: &str, tokens: &mut Vec<i32>) {
        #[derive(Clone, Copy)]
        struct Way {
            likely: f64,
            /// The last piece of it, and where that begins.
            id: i32,
            from: usize,
        }
        let mut ways: Vec<Option<Way>> = vec![None; word.len() + 1];
        for (from, letter) in word.char_indices() {
            let so_far = if from == 0 { 0.0 } else { ways[from].map_or(0.0, |way| way.likely) };
            let mut add = |to: usize, (id, likely): (i32, f64)| {
                let likely = so_far + likely;
                if ways[to].is_none_or(|known| likely > known.likely) {
                    ways[to] = Some(Way { likely, id, from });
                }
            };
            let alone = from + letter.len_utf8();
            let mut is_known = false;
            for (n, letter) in word[from..].char_indices().take(self.longest) {
                let to = from + n + letter.len_utf8();
                if let Some(piece) = self.pieces.get(&word[from..to]) {
                    is_known |= to == alone;
                    add(to, *piece);
                }
            }
            if !is_known {
                add(alone, self.unknown);
            }
        }
        let first = tokens.len();
        let mut at = word.len();
        while at > 0
            && let Some(way) = ways[at]
        {
            // Several unknown letters in a row are one unknown piece.
            if way.id != self.unknown.0 || tokens.len() == first || tokens.last() != Some(&way.id) {
                tokens.push(way.id);
            }
            at = way.from;
        }
        tokens[first..].reverse();
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, path::Path};

    use super::*;
    use crate::{SMALL, STRONG};

    #[test]
    #[ignore = "needs the models, see tests/reference.py"]
    fn divides_like_the_original() {
        let folder = std::env::var("HUB_TEST_MEANING").unwrap();
        let read = |name: &str| std::fs::read(Path::new(&folder).join(name)).unwrap();
        let texts: Vec<String> = serde_json::from_slice(&read("texts.json")).unwrap();
        let expected: HashMap<String, Vec<Vec<i32>>> = serde_json::from_slice(&read("tokens.json")).unwrap();
        for (kind, divider) in [(&SMALL, Divider::pairs as fn(&[u8]) -> _), (&STRONG, Divider::likely)] {
            let divider = divider(&read(kind.tokenizer.name)).unwrap();
            for (text, expected) in texts.iter().zip(&expected[kind.tokenizer.name]) {
                assert_eq!(divider.tokens(text, usize::MAX), *expected, "{}: {text:?}", kind.name);
            }
            assert_eq!(divider.tokens(&"hei ".repeat(5000), 100).len(), 100);
        }
    }
}
