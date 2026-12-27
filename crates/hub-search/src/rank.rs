//! Puts what the words find and what the meaning finds in one order.
//!
//! Both only suggest pieces. How good a piece is, is worked out afterwards, in the same way for all of them, and does not
//! depend on what else was found. So one number tells what is worth showing, whichever shelf it stands on.

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    sync::Arc,
};

use futures::future::{try_join, try_join_all};
use jiff::Timestamp;

use crate::{
    Hit, Hits, Key, Model, Question, Result, Shelf, common, meanings,
    shelf::{Card, read_with},
    shown::{LONG, SHORT, Text, Wanted, around},
    suggest::Vocabulary,
    words,
};

/// What counts how much. The numbers come from trying them on questions whose answers are known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    /// How much a word counts that is in the title, and one that is in what goes for all of it. In the text it counts 1.
    pub title: f32,
    pub within: f32,
    /// What is added when the title has nothing but the words of the question.
    pub whole_title: f32,
    /// How close a question is to a text that has nothing to do with it, and to one that answers it. It is about the same
    /// for every model that counts from the middle.
    pub apart: f32,
    pub close: f32,
    /// How much the words can say, and how much the meaning.
    pub words: f32,
    pub meaning: f32,
    /// What is added for something from today, and half of it for something that is a year away.
    pub recent: f32,
    /// Worse hits are left out, and also those that are so much worse than the best one.
    pub least: f32,
    pub least_of_best: f32,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            title: 1.0,
            within: 0.9,
            whole_title: 0.1,
            apart: 0.05,
            close: 0.5,
            words: 0.9,
            meaning: 0.94,
            recent: 0.02,
            least: 0.2,
            least_of_best: 0.5,
        }
    }
}

/// Whoever looks for “Road trip” wants the album and a few of its photos, but not hundreds of them before everything else
/// that has to do with it. So many of what is only found because of where it belongs keep their place.
const MOST_WITHIN: usize = 3;

/// Who wants the newest first wants only what is about it, and not something newer that has a little to do with it. This
/// much of the best has to fit.
const LEAST_OF_NEWEST: f32 = 0.7;

/// Something longer is a text and not a question. Its first words have to do.
const MOST_WORDS: usize = 32;

/// Looks on all of these shelves, the best first. Each shelf needs the model that has read it. Without it only words count.
pub async fn search(shelves: &[&Shelf], question: &Question<'_>, models: &[Arc<dyn Model>]) -> Result<Hits> {
    search_with(&Weights::default(), shelves, question, models).await
}

pub async fn search_with(
    weights: &Weights,
    shelves: &[&Shelf],
    question: &Question<'_>,
    models: &[Arc<dyn Model>],
) -> Result<Hits> {
    let mut asked = Vec::new();
    for word in words::asked(question.text) {
        if !asked.contains(&word) && asked.len() < MOST_WORDS {
            asked.push(word);
        }
    }
    if asked.is_empty() {
        return newest(shelves, question).await;
    }

    // How rare something is counts everything that is searched, and nothing else.
    let known = try_join_all(shelves.iter().map(|shelf| shelf.vocabulary(&asked))).await?;
    let last = asked.len() - 1;
    let ends_open = question.is_typing && question.text.ends_with(char::is_alphanumeric);
    let (mut wanted, mut worth) = (Vec::new(), Vec::new());
    for (n, word) in asked.into_iter().enumerate() {
        let with = known.iter().map(|shelf| shelf.with(&word)).sum();
        worth.push(how_telling(&word, with, known.iter().map(|shelf| shelf.pieces).sum()));
        wanted.push(Wanted::new(word, ends_open && n == last, with == 0));
    }

    // While somebody types, nobody can tell what they mean, and nobody wants to wait.
    let meant =
        if question.is_typing { vec![None; shelves.len()] } else { read(question.text, shelves, models).await? };
    let look = Look { weights, question, wanted: &wanted, worth: &worth };
    let each = shelves.iter().zip(&known).zip(&meant).enumerate();
    let found = try_join_all(each.map(|(n, ((shelf, known), meant))| look.on(n, shelf, known, meant.as_ref()))).await?;
    let mut best: HashMap<(usize, Key), Found> = HashMap::new();
    for found in found.into_iter().flatten() {
        match best.entry((found.shelf, found.card.key())) {
            Entry::Vacant(place) => _ = place.insert(found),
            Entry::Occupied(mut known) if known.get().score < found.score => _ = known.insert(found),
            Entry::Occupied(_) => {}
        }
    }

    let mut best: Vec<Found> = best.into_values().collect();
    best.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.card.key().cmp(&b.card.key())));
    let least_of_best = if question.is_newest_first { LEAST_OF_NEWEST } else { weights.least_of_best };
    let least = best.first().map_or(0.0, |first| weights.least.max(first.score * least_of_best));
    best.retain(|found| found.score >= least);
    if question.is_newest_first {
        by_time(&mut best);
        return Ok(page(best, question, &wanted, &worth));
    }
    let mut many: HashMap<(usize, String), usize> = HashMap::new();
    let (mut best, others): (Vec<Found>, Vec<Found>) = best.into_iter().partition(|found| {
        if !found.is_like_the_others {
            return true;
        }
        let count = many.entry((found.shelf, found.card.within.clone())).or_default();
        *count += 1;
        *count <= MOST_WITHIN
    });
    best.extend(others);
    Ok(page(best, question, &wanted, &worth))
}

fn page(best: Vec<Found>, question: &Question, wanted: &[Wanted], worth: &[f32]) -> Hits {
    let total = best.len();
    let some = best.into_iter().skip(question.skip).take(question.most);
    Hits { hits: some.map(|found| found.show(wanted, worth, question.is_long)).collect(), total }
}

/// What somebody looks for on every shelf.
struct Look<'a> {
    weights: &'a Weights,
    question: &'a Question<'a>,
    wanted: &'a [Wanted],
    worth: &'a [f32],
}

impl Look<'_> {
    /// What fits on this shelf. `meant` is what the question means to the model that has read it.
    async fn on(&self, n: usize, shelf: &Shelf, known: &Vocabulary, meant: Option<&Meaning>) -> Result<Vec<Found>> {
        let Self { weights, question, wanted, worth } = *self;
        let words = shelf.meant(wanted, worth, known).await?;
        let by_words = shelf.by_words(question, &words, known.pieces);
        let by_meaning = async {
            match meant {
                Some((number, meaning)) => shelf.by_meaning(question, *number, meaning).await,
                None => Ok(Vec::new()),
            }
        };
        let (mut suggested, by_meaning) = try_join(by_words, by_meaning).await?;
        if question.is_newest_first {
            // There can be so many with these words that the newest are not among the best.
            suggested.extend(shelf.newest_with(question, &words, known.pieces, pieces_for(question)).await?);
        }
        suggested.extend(by_meaning);
        let seen: HashMap<&Key, f32> =
            question.suggested.iter().filter(|(of, ..)| *of == n).map(|(_, key, fits)| (key, *fits)).collect();
        if !seen.is_empty() {
            // Somebody may ask for something else, so not all of them have to be in there.
            let keys: Vec<&Key> = seen.keys().copied().collect();
            suggested.extend(shelf.pieces_of(question, &keys).await?);
        }

        let mut known = HashSet::new();
        suggested.retain(|card| known.insert(card.id));
        let close: HashMap<i64, f32> = match meant {
            Some((number, meaning)) => {
                let texts: Vec<i64> = suggested.iter().filter_map(|card| card.text).collect();
                meanings::closeness(&shelf.pool, *number, meaning, &texts).await?.into_iter().collect()
            }
            None => HashMap::new(),
        };
        let judge = |card: Card| {
            let close = card.text.and_then(|text| close.get(&text));
            let meaning = close.map_or(0.0, |close| how_close(weights, *close));
            let meaning = seen.get(&card.key()).map_or(meaning, |fits| meaning.max(fits * SAME));
            let (words, own) = how_well(weights, &card, wanted, worth);
            let mut score = together(weights, words, meaning, card.when());
            if is_called(&card.title, wanted) {
                score = CALLED + (1.0 - CALLED) * score;
            }
            Found { shelf: n, score, words, meaning, is_like_the_others: own < words / 2.0, card }
        };
        Ok(suggested.into_iter().map(judge).collect())
    }
}

/// The number of a model on a shelf, and what the question means to it.
type Meaning = (i32, Arc<Vec<f32>>);

/// What the question means to the model of each shelf, if that model is here.
async fn read(question: &str, shelves: &[&Shelf], models: &[Arc<dyn Model>]) -> Result<Vec<Option<Meaning>>> {
    let mut known: HashMap<String, Arc<Vec<f32>>> = HashMap::new();
    let mut all = Vec::with_capacity(shelves.len());
    for in_use in try_join_all(shelves.iter().map(|shelf| meanings::in_use(&shelf.pool))).await? {
        let model = in_use.and_then(|(number, name)| Some((number, models.iter().find(|model| model.name() == name)?)));
        let Some((number, model)) = model else {
            all.push(None);
            continue;
        };
        if !known.contains_key(model.name()) {
            let read = read_with(model.clone(), vec![question.to_owned()], true).await?;
            known.extend(read.into_iter().next().map(|read| (model.name().to_owned(), Arc::new(read))));
        }
        all.push(known.get(model.name()).map(|meaning| (number, meaning.clone())));
    }
    Ok(all)
}

/// How much it says about a piece that it has this word, which so many of all have.
fn how_telling(word: &str, with: u64, all: u64) -> f32 {
    let (with, all) = (with as f32, all as f32);
    let rare = (1.0 + (all - with + 0.5).max(0.0) / (with + 0.5)).ln();
    // With few pieces, everything is rare.
    if common::is_common(word) { 0.1 * rare.min(3.0) } else { 1.0 + rare }
}

struct Found {
    shelf: usize,
    card: Card,
    score: f32,
    words: f32,
    meaning: f32,
    /// The words are mostly in what goes for everything around it, and hardly in the thing itself.
    is_like_the_others: bool,
}

impl Found {
    fn show(self, wanted: &[Wanted], worth: &[f32], is_long: bool) -> Hit {
        let Self { shelf, card, score, words, meaning, .. } = self;
        let (text, marks) = around(&card.content, wanted, worth, if is_long { LONG } else { SHORT });
        Hit {
            whole: card.whole(),
            shelf,
            key: card.key(),
            at: card.when(),
            part: card.part_with(text),
            kind: card.kind,
            title: card.title,
            within: card.within,
            labels: card.labels,
            marks,
            score,
            words,
            meaning,
        }
    }
}

/// How much two texts mean the same when a model finds them as close as texts that say the same.
const SAME: f32 = 0.85;

/// How well a text fits to a question, from 0 if it has nothing to do with it to 1. All that are very close fit, but one
/// can still be closer than another: of all the notes about somebody, the one that answers the question.
fn how_close(weights: &Weights, close: f32) -> f32 {
    let Weights { apart: low, close: high, .. } = *weights;
    if close <= high {
        return ((close - low) / (high - low)).max(0.0) * SAME;
    }
    SAME + (1.0 - SAME) * ((close - high) / (1.0 - high)).min(1.0)
}

/// How good something is that a model finds so close to a question, on the same scale as [`Hit::score`]. For what stands on
/// no shelf and wants to be compared with what does.
pub fn how_good(close: f32) -> f32 {
    let weights = Weights::default();
    together(&weights, 0.0, how_close(&weights, close), None)
}

/// How much of the question the words of a piece answer, from 0 to 1, with and without where it belongs.
fn how_well(weights: &Weights, card: &Card, wanted: &[Wanted], worth: &[f32]) -> (f32, f32) {
    let title = Text::new(&card.title);
    let in_title = title.fits(wanted);
    let within = Text::new(&card.within).fits(wanted);
    let name = Text::new(card.name()).fits(wanted);
    let text = Text::new(&card.content).fits(wanted);
    let (mut fits, mut own) = (0.0, 0.0);
    for (n, worth) in worth.iter().enumerate() {
        let fit = text[n].fit.max(name[n].fit * weights.within).max(in_title[n].fit * weights.title);
        own += worth * fit;
        fits += worth * fit.max(within[n].fit * weights.within);
    }
    // A title that says only what somebody looks for is about nothing else.
    let used: HashSet<usize> = in_title.iter().filter(|word| word.fit > 0.5).map(|word| word.at).collect();
    let whole = used.len() as f32 / title.count().max(1) as f32;
    let all = worth.iter().sum::<f32>().max(f32::MIN_POSITIVE);
    let part = |fits: f32| (fits / all * (1.0 - weights.whole_title + weights.whole_title * whole)).min(1.0);
    (part(fits), part(own))
}

/// Something with exactly the name that somebody looks for comes before all that is only close to it.
const CALLED: f32 = 0.95;

/// Whether all words of the question are in the title and one of them has a number in it, such as “scan0121” or “invoice
/// 4711”. To a model for meanings, all numbers are about the same.
fn is_called(title: &str, wanted: &[Wanted]) -> bool {
    let has_number = |word: &Wanted| word.word.contains(|c: char| c.is_ascii_digit());
    wanted.iter().any(has_number) && Text::new(title).fits(wanted).iter().all(|word| word.fit == 1.0)
}

/// One of the two is enough, and both are better.
fn together(weights: &Weights, words: f32, meaning: f32, at: Option<Timestamp>) -> f32 {
    let either = 1.0 - (1.0 - weights.words * words) * (1.0 - weights.meaning * meaning);
    let years = at.map_or(f32::INFINITY, |at| Timestamp::now().duration_since(at).as_secs_f32().abs() / 31_557_600.0);
    (either + weights.recent / (1.0 + years)).min(1.0)
}

/// Some things have many pieces.
fn pieces_for(question: &Question) -> i64 {
    ((question.skip + question.most) * 5).max(50) as i64
}

/// The newest first.
fn by_time(found: &mut [Found]) {
    found.sort_by(|a, b| b.card.at.cmp(&a.card.at).then_with(|| a.card.key().cmp(&b.card.key())));
}

/// What there is of these kinds and from this time, when somebody asks for nothing else.
async fn newest(shelves: &[&Shelf], question: &Question<'_>) -> Result<Hits> {
    if question.kinds.is_empty() && question.from.is_none() && question.until.is_none() && question.with.is_empty() {
        return Ok(Hits::default());
    }
    let each = try_join_all(shelves.iter().map(|shelf| shelf.newest(question, pieces_for(question)))).await?;
    let mut known = HashSet::new();
    let mut all = Vec::new();
    for (shelf, cards) in each.into_iter().enumerate() {
        for card in cards {
            if known.insert((shelf, card.key())) {
                all.push(Found { shelf, card, score: 1.0, words: 0.0, meaning: 0.0, is_like_the_others: false });
            }
        }
    }
    by_time(&mut all);
    Ok(page(all, question, &[], &[]))
}
