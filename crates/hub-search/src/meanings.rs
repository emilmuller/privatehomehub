//! What texts mean, as directions in a space where those that mean the same point the same way.
//!
//! Each number takes a byte in the file, and only its sign is kept in memory. The signs of a hundred thousand pieces fit
//! into 5 MB and are compared in about a millisecond, which is enough to know what is worth a closer look.

use std::{
    collections::HashSet,
    hash::{BuildHasherDefault, Hasher},
    sync::Arc,
};

use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition, WriteTransaction};

use crate::Result;

/// Turns texts into numbers.
pub trait Model: Send + Sync {
    /// Meanings that different models made cannot be compared, so they remember the name.
    fn name(&self) -> &str;

    /// What each of these texts means. Some models read what somebody looks for in another way. The shelves expect a model
    /// that counts from the middle, see [`Centered`](crate::Centered).
    fn read(&self, texts: &[&str], is_question: bool) -> Result<Vec<Vec<f32>>>;

    /// Somebody is typing, so there will be a question to read. A good moment to load what that needs. It must not take any
    /// time itself.
    fn get_ready(&self) {}
}

impl<M: Model + ?Sized> Model for Arc<M> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn read(&self, texts: &[&str], is_question: bool) -> Result<Vec<Vec<f32>>> {
        (**self).read(texts, is_question)
    }

    fn get_ready(&self) {
        (**self).get_ready();
    }
}

/// By the model that made them and the number of the text.
const MEANINGS: TableDefinition<(u32, u64), &[u8]> = TableDefinition::new("meanings");
const SIGNS: TableDefinition<(u32, u64), &[u8]> = TableDefinition::new("signs");
/// Texts that the newest model has not read, the newest first.
const WAITING: TableDefinition<Place, ()> = TableDefinition::new("waiting");
/// The models by their number. The first one answers questions, and if there is a second, it is reading everything to take
/// over.
const MODELS: TableDefinition<u32, &str> = TableDefinition::new("models");

/// Where a text stands in the list, and which one it is.
pub type Place = (u64, u64);

/// Many texts by their numbers. These come from a good hash already, and there can be a million of them.
pub type Texts = HashSet<u64, BuildHasherDefault<AsItIs>>;

#[derive(Default)]
pub struct AsItIs(u64);

impl Hasher for AsItIs {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(*byte);
        }
    }

    fn write_u64(&mut self, number: u64) {
        self.0 = number;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

type Done<T = ()> = Result<T, redb::Error>;

/// What a text is called here: the same number for the same text.
pub fn number_of(text: &str) -> u64 {
    let hash = blake3::hash(text.as_bytes());
    hash.as_bytes().first_chunk().map_or(0, |first| u64::from_le_bytes(*first))
}

/// Makes the tables, because reading one that was never written is an error.
pub fn prepare(write: &WriteTransaction) -> Done {
    write.open_table(MEANINGS)?;
    write.open_table(SIGNS)?;
    write.open_table(WAITING)?;
    write.open_table(MODELS)?;
    Ok(())
}

/// The model that answers questions, with its number.
pub fn in_use(book: &Database) -> Done<Option<(u32, String)>> {
    let models = book.begin_read()?.open_table(MODELS)?;
    Ok(models.first()?.map(|(number, name)| (number.value(), name.value().to_owned())))
}

/// The model that reads what is new.
pub fn newest(book: &Database) -> Done<Option<String>> {
    let models = book.begin_read()?.open_table(MODELS)?;
    Ok(models.last()?.map(|(_, name)| name.value().to_owned()))
}

/// Lets the model read these when it has time.
pub fn wait_for(write: &WriteTransaction, texts: impl IntoIterator<Item = u64>) -> Done {
    let models = write.open_table(MODELS)?;
    let model = models.last()?.map_or(0, |(number, _)| number.value());
    let known = write.open_table(SIGNS)?;
    let mut waiting = write.open_table(WAITING)?;
    let newest = waiting.first()?.map_or(u64::MAX, |(first, _)| first.value().0);
    // The first of them goes first.
    let texts: Vec<u64> = texts.into_iter().collect();
    let place = newest.saturating_sub(texts.len() as u64);
    for (n, text) in texts.into_iter().enumerate() {
        if known.get((model, text))?.is_none() {
            waiting.insert((place + n as u64, text), ())?;
        }
    }
    Ok(())
}

/// Some texts that nobody has read yet.
pub fn waiting(book: &Database, most: usize) -> Done<Vec<Place>> {
    let waiting = book.begin_read()?.open_table(WAITING)?;
    let mut some = Vec::new();
    for entry in waiting.iter()?.take(most) {
        some.push(entry?.0.value());
    }
    Ok(some)
}

pub fn count_waiting(book: &Database) -> Done<u64> {
    Ok(book.begin_read()?.open_table(WAITING)?.len()?)
}

/// Makes sure that this model reads everything. If another one did until now, that one goes on answering questions until
/// this one is done. `texts` says what there is to read.
pub fn begin_with(book: &Database, model: &str, texts: impl FnOnce() -> Result<Vec<u64>>) -> Result<()> {
    if newest(book)?.is_some_and(|known| known == model) {
        return Ok(());
    }
    let texts = texts()?;
    let begin = || -> Done {
        let write = book.begin_write()?;
        {
            let mut models = write.open_table(MODELS)?;
            let first = models.first()?.map(|(number, name)| (number.value(), name.value() == model));
            let last = models.last()?.map(|(number, _)| number.value());
            // One that was to take over and is not wanted any more, now that there is another one.
            if let (Some((first, _)), Some(last)) = (first, last)
                && first < last
            {
                models.remove(last)?;
                forget_model(&write, last)?;
            }
            write.open_table(WAITING)?.retain(|_, ()| false)?;
            // Somebody may have changed their mind and gone back.
            if !first.is_some_and(|(_, is_it)| is_it) {
                models.insert(last.map_or(1, |last| last + 1), model)?;
            }
        }
        wait_for(&write, texts)?;
        Ok(write.commit()?)
    };
    Ok(begin()?)
}

fn forget_model(write: &WriteTransaction, model: u32) -> Done {
    write.open_table(MEANINGS)?.retain(|(of, _), _| of != model)?;
    write.open_table(SIGNS)?.retain(|(of, _), _| of != model)?;
    Ok(())
}

/// Keeps what the newest model said, or only takes those off the list whose text is gone. When nothing is left to read, it
/// takes over. Says whether it did.
pub fn keep(book: &Database, read: &[(Place, Option<Vec<f32>>)]) -> Done<bool> {
    let write = book.begin_write()?;
    let mut took_over = false;
    {
        let mut models = write.open_table(MODELS)?;
        let model = models.last()?.map_or(0, |(number, _)| number.value());
        let mut waiting = write.open_table(WAITING)?;
        {
            let mut meanings = write.open_table(MEANINGS)?;
            let mut signs = write.open_table(SIGNS)?;
            for (place, meaning) in read {
                waiting.remove(*place)?;
                if let Some(meaning) = meaning {
                    meanings.insert((model, place.1), in_bytes(meaning).as_slice())?;
                    signs.insert((model, place.1), sign_bytes(meaning).as_slice())?;
                }
            }
        }
        let first = models.first()?.map_or(0, |(number, _)| number.value());
        if waiting.is_empty()? && first < model {
            models.remove(first)?;
            forget_model(&write, first)?;
            took_over = true;
        }
    }
    write.commit()?;
    Ok(took_over)
}

/// Forgets what texts meant that are not there any more.
pub fn forget_all_but(book: &Database, there: impl Fn(u64) -> bool) -> Done {
    let write = book.begin_write()?;
    write.open_table(MEANINGS)?.retain(|(_, text), _| there(text))?;
    write.open_table(SIGNS)?.retain(|(_, text), _| there(text))?;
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
    /// Those of the model that answers questions.
    pub fn load(book: &Database) -> Done<Self> {
        let mut all = Self::default();
        let Some((model, _)) = in_use(book)? else { return Ok(all) };
        let table = book.begin_read()?.open_table(SIGNS)?;
        all.texts.reserve(table.len()? as usize);
        for entry in table.range((model, 0)..=(model, u64::MAX))? {
            let (key, signs) = entry?;
            all.add(key.value().1, signs.value());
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

/// How close these texts are to the question, from -1 to 1. `None` for those the model has not read, or never will.
pub fn closeness(book: &Database, question: &[f32], texts: &[Option<u64>]) -> Done<Vec<Option<f32>>> {
    let Some((model, _)) = in_use(book)? else { return Ok(vec![None; texts.len()]) };
    let question = in_bytes(question);
    let table = book.begin_read()?.open_table(MEANINGS)?;
    let mut all = Vec::with_capacity(texts.len());
    for text in texts {
        let meaning = text.map(|text| table.get((model, text))).transpose()?.flatten();
        all.push(meaning.map(|meaning| cosine(&question, meaning.value())));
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
