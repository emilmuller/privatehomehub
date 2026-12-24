//! What texts mean, as directions in a space where those that mean the same point the same way.
//!
//! Each number takes a byte in the file, and only its sign is kept in memory. The signs of a hundred thousand pieces fit
//! into 5 MB and are compared in about a millisecond, which is enough to know what is worth a closer look.

use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition, WriteTransaction};

use crate::Result;

/// Turns texts into numbers.
pub trait Model: Send + Sync {
    /// Meanings that different models made cannot be compared, so they remember the name.
    fn name(&self) -> &str;

    /// What each of these texts means. Some models read what somebody looks for in another way.
    fn read(&self, texts: &[&str], is_question: bool) -> Result<Vec<Vec<f32>>>;

    /// How close two texts are that have nothing to do with each other, and two that say the same.
    fn range(&self) -> (f32, f32);
}

/// By the number of the text.
const MEANINGS: TableDefinition<u64, &[u8]> = TableDefinition::new("meanings");
const SIGNS: TableDefinition<u64, &[u8]> = TableDefinition::new("signs");
/// Texts the model has not read, the newest first.
const WAITING: TableDefinition<(u64, u64), ()> = TableDefinition::new("waiting");
const ABOUT: TableDefinition<&str, &str> = TableDefinition::new("about");
const MODEL: &str = "model";

/// What a text is called here: the same number for the same text.
pub fn number_of(text: &str) -> u64 {
    let hash = blake3::hash(text.as_bytes());
    hash.as_bytes().first_chunk().map_or(0, |first| u64::from_le_bytes(*first))
}

/// Makes the tables, because reading one that was never written is an error.
pub fn prepare(write: &WriteTransaction) -> Result<(), redb::Error> {
    write.open_table(MEANINGS)?;
    write.open_table(SIGNS)?;
    write.open_table(WAITING)?;
    write.open_table(ABOUT)?;
    Ok(())
}

/// Lets the model read these when it has time.
pub fn wait_for(write: &WriteTransaction, texts: impl IntoIterator<Item = u64>) -> Result<(), redb::Error> {
    let known = write.open_table(SIGNS)?;
    let mut waiting = write.open_table(WAITING)?;
    let newest = waiting.first()?.map_or(u64::MAX, |(first, _)| first.value().0);
    // The first of them goes first.
    let texts: Vec<u64> = texts.into_iter().collect();
    let place = newest.saturating_sub(texts.len() as u64);
    for (n, text) in texts.into_iter().enumerate() {
        if known.get(text)?.is_none() {
            waiting.insert((place + n as u64, text), ())?;
        }
    }
    Ok(())
}

/// Some texts that nobody has read yet.
pub fn waiting(book: &Database, most: usize) -> Result<Vec<Place>, redb::Error> {
    let waiting = book.begin_read()?.open_table(WAITING)?;
    let mut some = Vec::new();
    for entry in waiting.iter()?.take(most) {
        some.push(entry?.0.value());
    }
    Ok(some)
}

pub fn count_waiting(book: &Database) -> Result<u64, redb::Error> {
    Ok(book.begin_read()?.open_table(WAITING)?.len()?)
}

/// Where a text stands in the list, and which one it is.
pub type Place = (u64, u64);

/// Keeps what the model said, or only takes those off the list whose text is gone.
pub fn keep(book: &Database, read: &[(Place, Option<Vec<f32>>)]) -> Result<(), redb::Error> {
    let write = book.begin_write()?;
    {
        let mut meanings = write.open_table(MEANINGS)?;
        let mut signs = write.open_table(SIGNS)?;
        let mut waiting = write.open_table(WAITING)?;
        for (place, meaning) in read {
            waiting.remove(*place)?;
            if let Some(meaning) = meaning {
                meanings.insert(place.1, in_bytes(meaning).as_slice())?;
                signs.insert(place.1, sign_bytes(meaning).as_slice())?;
            }
        }
    }
    Ok(write.commit()?)
}

/// Whether everything was read by this model. If not, all of it has to be read again, and `texts` says what there is.
pub fn begin_with(book: &Database, model: &str, texts: impl FnOnce() -> Result<Vec<u64>>) -> Result<bool> {
    let read = || -> Result<bool, redb::Error> {
        let about = book.begin_read()?.open_table(ABOUT)?;
        Ok(about.get(MODEL)?.is_some_and(|known| known.value() == model))
    };
    if read()? {
        return Ok(true);
    }
    let texts = texts()?;
    let begin = || -> Result<(), redb::Error> {
        let write = book.begin_write()?;
        write.delete_table(MEANINGS)?;
        write.delete_table(SIGNS)?;
        write.delete_table(WAITING)?;
        prepare(&write)?;
        write.open_table(ABOUT)?.insert(MODEL, model)?;
        wait_for(&write, texts)?;
        Ok(write.commit()?)
    };
    begin()?;
    Ok(false)
}

/// Forgets what texts meant that are not there any more.
pub fn forget_all_but(book: &Database, there: impl Fn(u64) -> bool) -> Result<(), redb::Error> {
    let write = book.begin_write()?;
    write.open_table(MEANINGS)?.retain(|text, _| there(text))?;
    write.open_table(SIGNS)?.retain(|text, _| there(text))?;
    write.open_table(WAITING)?.retain(|(_, text), ()| there(text))?;
    Ok(write.commit()?)
}

/// The signs of everything, in memory while somebody searches.
#[derive(Clone, Default)]
pub struct Signs {
    texts: Vec<u64>,
    /// The same number for each text, one after the other.
    signs: Vec<u64>,
}

impl Signs {
    pub fn load(book: &Database) -> Result<Self, redb::Error> {
        let table = book.begin_read()?.open_table(SIGNS)?;
        let mut all = Self::default();
        all.texts.reserve(table.len()? as usize);
        for entry in table.iter()? {
            let (text, signs) = entry?;
            all.add(text.value(), signs.value());
        }
        Ok(all)
    }

    fn add(&mut self, text: u64, signs: &[u8]) {
        self.texts.push(text);
        self.signs.extend(signs.chunks(8).map(|eight| {
            let mut whole = [0; 8];
            whole[..eight.len()].copy_from_slice(eight);
            u64::from_le_bytes(whole)
        }));
    }

    pub fn add_meaning(&mut self, text: u64, meaning: &[f32]) {
        self.add(text, &sign_bytes(meaning));
    }

    /// The texts that agree with the question in the most signs. `may` says which ones count.
    pub fn closest(&self, question: &[f32], most: usize, may: impl Fn(u64) -> bool) -> Vec<u64> {
        let mut wanted = Self::default();
        wanted.add_meaning(0, question);
        let width = wanted.signs.len();
        if width == 0 || self.signs.len() != self.texts.len() * width {
            return Vec::new();
        }
        let mut all: Vec<(u32, u64)> = self
            .signs
            .chunks_exact(width)
            .zip(&self.texts)
            .filter(|(_, text)| may(**text))
            .map(|(signs, text)| {
                let differ = signs.iter().zip(&wanted.signs).map(|(a, b)| (a ^ b).count_ones()).sum();
                (differ, *text)
            })
            .collect();
        if all.len() > most {
            all.select_nth_unstable(most);
            all.truncate(most);
        }
        all.into_iter().map(|(_, text)| text).collect()
    }
}

/// How close these texts are to the question, from -1 to 1. `None` for those the model has not read.
pub fn closeness(book: &Database, question: &[f32], texts: &[u64]) -> Result<Vec<Option<f32>>, redb::Error> {
    let question = in_bytes(question);
    let table = book.begin_read()?.open_table(MEANINGS)?;
    let mut all = Vec::with_capacity(texts.len());
    for text in texts {
        all.push(table.get(*text)?.map(|meaning| cosine(&question, meaning.value())));
    }
    Ok(all)
}

fn in_bytes(meaning: &[f32]) -> Vec<u8> {
    let largest = meaning.iter().fold(f32::MIN_POSITIVE, |largest, number| largest.max(number.abs()));
    meaning.iter().map(|number| ((number / largest * 127.0).round() as i8).cast_unsigned()).collect()
}

fn sign_bytes(meaning: &[f32]) -> Vec<u8> {
    let byte = |eight: &[f32]| eight.iter().enumerate().fold(0, |all, (n, number)| all | u8::from(*number > 0.0) << n);
    meaning.chunks(8).map(byte).collect()
}

fn cosine(a: &[u8], b: &[u8]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let product = |a: &[u8], b: &[u8]| -> i32 {
        a.iter().zip(b).map(|(a, b)| i32::from(a.cast_signed()) * i32::from(b.cast_signed())).sum()
    };
    let lengths = (product(a, a) as f32 * product(b, b) as f32).sqrt();
    if lengths == 0.0 { 0.0 } else { product(a, b) as f32 / lengths }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_find_what_points_the_same_way() {
        let mut signs = Signs::default();
        let toward = |angle: f32| -> Vec<f32> { (0..384).map(|n| (angle + n as f32 * 1.618).sin()).collect() };
        for n in 0..50 {
            signs.add_meaning(n, &toward(n as f32 * 0.1));
        }
        let near = signs.closest(&toward(1.0), 5, |_| true);
        assert!([9, 10, 11].iter().all(|n| near.contains(n)), "{near:?}");
        assert!(!signs.closest(&toward(1.02), 3, |text| text != 10).contains(&10));
        assert!(cosine(&in_bytes(&toward(1.0)), &in_bytes(&toward(1.02))) > 0.99);
    }
}
