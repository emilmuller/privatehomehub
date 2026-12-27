//! Compares what somebody looks for with things that the hub does not keep, such as the pages of an app.

use std::{collections::HashMap, sync::Arc};

use hub_search::{Model, SearchError};
use parking_lot::Mutex;

use crate::Index;

/// How many texts can come along with one question. An app has less than a thousand.
const MOST: usize = 3_000;
/// How many letters of each text count.
const LONGEST: usize = 300;
/// An app brings the same texts along every time, so what they mean is kept. This is enough for several versions of it.
const KEPT: usize = 10_000;

/// What a model has said about texts, by its name and the text.
#[derive(Default)]
pub struct Known(Mutex<HashMap<(Arc<str>, String), Arc<[f32]>>>);

impl Known {
    /// Asks the model only about what is new.
    fn read(&self, model: &dyn Model, texts: &[&str]) -> hub_search::Result<HashMap<String, Arc<[f32]>>> {
        let name: Arc<str> = model.name().into();
        let mut all = HashMap::new();
        let mut new = Vec::new();
        let known = self.0.lock();
        for text in texts {
            match known.get(&(name.clone(), (*text).to_owned())) {
                Some(meaning) => drop(all.insert((*text).to_owned(), meaning.clone())),
                None => new.push(*text),
            }
        }
        drop(known);
        new.sort_unstable();
        new.dedup();
        if new.is_empty() {
            return Ok(all);
        }
        let read: Vec<Arc<[f32]>> = model.read(&new, false)?.into_iter().map(Arc::from).collect();
        let mut known = self.0.lock();
        if known.len() + new.len() > KEPT {
            known.clear();
        }
        for (text, meaning) in new.into_iter().zip(read) {
            known.insert((name.clone(), text.to_owned()), meaning.clone());
            all.insert(text.to_owned(), meaning);
        }
        Ok(all)
    }
}

/// How good the closest of these names is for a question.
fn best(question: &[f32], names: &[&str], meanings: &HashMap<String, Arc<[f32]>>) -> f32 {
    let meanings = names.iter().filter_map(|name| meanings.get(*name));
    let close = meanings.map(|meaning| question.iter().zip(&**meaning).map(|(a, b)| a * b).sum::<f32>());
    hub_search::how_good(close.fold(0.0, f32::max))
}

impl Index {
    /// How well each of these things fits to the text, see [`Closest`](hub_protocol::search::Closest). Empty while there is no
    /// model that answers: whoever is in charge sees what is wrong with it in the settings.
    pub async fn closest(&self, text: String, among: Vec<Vec<String>>) -> anyhow::Result<Vec<f32>> {
        // While a new model takes over, the one before it has read everything that there is, and is in memory.
        let Some(model) = self.models().pop() else { return Ok(Vec::new()) };
        let this = self.clone();
        let close = tokio::task::spawn_blocking(move || {
            let cut = |text: &str| text.char_indices().nth(LONGEST).map_or(text.len(), |(end, _)| end);
            let mut room = MOST;
            let among: Vec<Vec<&str>> = among
                .iter()
                .map(|names| {
                    let names: Vec<_> = names.iter().take(room).map(|name| &name[..cut(name)]).collect();
                    room -= names.len();
                    names
                })
                .collect();
            let question = model.read(&[&text[..cut(&text)]], true)?.pop().unwrap_or_default();
            let meanings = this.0.known.read(&*model, &among.concat())?;
            let close = among.iter().map(|names| best(&question, names, &meanings));
            Ok::<Vec<f32>, SearchError>(close.collect())
        });
        match close.await? {
            Err(SearchError::Model(_)) => Ok(Vec::new()),
            close => Ok(close?),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Knows only how often each vowel is in a text, and counts what it reads.
    #[derive(Default)]
    struct Vowels(AtomicUsize);

    impl Model for Vowels {
        fn name(&self) -> &str {
            "vowels"
        }

        fn read(&self, texts: &[&str], _: bool) -> hub_search::Result<Vec<Vec<f32>>> {
            self.0.fetch_add(texts.len(), Ordering::Relaxed);
            let read = |text: &&str| {
                let counts = ['a', 'e', 'i', 'o', 'u'].map(|vowel| text.matches(vowel).count() as f32);
                let length = counts.iter().map(|count| count * count).sum::<f32>().sqrt().max(1.0);
                counts.map(|count| count / length).to_vec()
            };
            Ok(texts.iter().map(read).collect())
        }
    }

    #[tokio::test]
    async fn the_closest_name_counts_and_is_read_once() {
        let (index, model) = (Index::new(), Arc::new(Vowels::default()));
        let things =
            || -> Vec<Vec<String>> { vec![vec!["banana".into(), "igloo".into()], vec!["tent".into()], vec![]] };
        assert!(index.closest("papaya".into(), things()).await.unwrap().is_empty(), "there is no model");

        index.read_with(Some(model.clone()), None);
        let good = hub_search::how_good(1.0);
        assert_eq!(index.closest("papaya".into(), things()).await.unwrap(), [good, 0.0, 0.0]);
        assert_eq!(index.closest("eleven".into(), things()).await.unwrap(), [0.0, good, 0.0]);
        assert_eq!(model.0.load(Ordering::Relaxed), 3 + 2, "three names once, and two questions");
    }
}
