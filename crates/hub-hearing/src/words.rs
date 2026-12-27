//! Puts the pieces that a model writes together to words.

/// A word with what follows it, such as a comma.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    /// In seconds from the start of the sound.
    pub begins: f32,
    pub ends: f32,
    /// How sure the model is, up to 1.
    pub sure: f32,
}

/// What a model wrote at one moment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Piece {
    pub id: usize,
    pub begins: f32,
    pub ends: f32,
    pub sure: f32,
}

/// All the pieces that a model can write.
pub(crate) struct Vocabulary(Vec<String>);

/// Stands before the pieces that begin a word.
const BEGINS: char = '▁';

impl Vocabulary {
    /// Each line has a piece and its number. The last one means that nothing is said.
    pub fn read(file: &str) -> Option<Self> {
        let mut pieces = Vec::new();
        for line in file.lines().filter(|line| !line.is_empty()) {
            let (piece, id) = line.rsplit_once(' ')?;
            if id.parse() != Ok(pieces.len()) {
                return None;
            }
            pieces.push(piece.to_owned());
        }
        (pieces.last()? == "<blk>").then_some(Self(pieces))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The number of the piece that means that nothing is said.
    pub fn nothing(&self) -> usize {
        self.0.len() - 1
    }

    pub fn words(&self, pieces: &[Piece]) -> Vec<Word> {
        let mut words: Vec<Word> = Vec::new();
        // How sure it is of each word, as the sum of logarithms, and of how many pieces.
        let (mut sure, mut count) = (0., 0.);
        for piece in pieces {
            let Some(text) = self.0.get(piece.id).filter(|text| !text.starts_with('<')) else { continue };
            let letters = text.trim_start_matches(BEGINS);
            let is_mark = !letters.is_empty() && letters.chars().all(|c| ",.;:!?%)}]".contains(c));
            let begins = text.starts_with(BEGINS) && !is_mark;
            let is_waiting = words.last().is_none_or(|word: &Word| word.text.is_empty());
            if words.is_empty() || begins && !is_waiting {
                words.push(Word { text: String::new(), begins: piece.begins, ends: piece.ends, sure: 1. });
                (sure, count) = (0., 0.);
            }
            let Some(word) = words.last_mut() else { continue };
            if word.text.is_empty() {
                word.begins = piece.begins;
            }
            word.text.push_str(letters);
            word.ends = piece.ends;
            sure += piece.sure.max(1e-6).ln();
            count += 1.;
            word.sure = f32::exp(sure / count);
        }
        words.retain(|word| !word.text.is_empty());
        words
    }
}

/// How sure a model is of all of it. Long words count for more.
pub(crate) fn sure(words: &[Word]) -> f32 {
    let letters = |word: &Word| word.text.chars().count() as f32;
    let all: f32 = words.iter().map(letters).sum();
    if all == 0. { 1. } else { words.iter().map(|word| word.sure * letters(word)).sum::<f32>() / all }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_become_words() {
        let vocabulary = Vocabulary::read("<unk> 0\n▁ 1\n▁hus 2\net 3\n, 4\n▁er 5\n▁. 6\nrødt 7\n<blk> 8\n").unwrap();
        assert_eq!((vocabulary.len(), vocabulary.nothing()), (9, 8));
        let ids = [2, 3, 4, 5, 1, 7, 6];
        let piece = |(n, id): (usize, &usize)| {
            let begins = n as f32;
            Piece { id: *id, begins, ends: begins + 1., sure: if *id == 3 { 0.25 } else { 1. } }
        };
        let words = vocabulary.words(&ids.iter().enumerate().map(piece).collect::<Vec<_>>());
        let texts: Vec<_> = words.iter().map(|word| (word.text.as_str(), word.begins, word.ends)).collect();
        assert_eq!(texts, [("huset,", 0., 3.), ("er", 3., 4.), ("rødt.", 5., 7.)]);
        assert!((words[0].sure - 0.63).abs() < 0.01 && words[1].sure == 1.);
        assert!(Vocabulary::read("a 0\nb 2\n<blk> 3").is_none());
        assert!(sure(&words) < 1. && sure(&[]) == 1.);
    }
}
