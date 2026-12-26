//! Puts what the words find and what the meaning finds in one order.
//!
//! Both only suggest pieces. How good a piece is, is worked out afterwards, in the same way for all of them, and does not
//! depend on what else was found. So one number tells what is worth showing, whichever shelf it stands on.

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    ops::Bound,
};

use jiff::Timestamp;
use tantivy::{
    DocAddress, Order, Searcher, Term,
    collector::TopDocs,
    query::{
        AllQuery, Bm25StatisticsProvider, BooleanQuery, BoostQuery, ConstScoreQuery, Occur, Query, RangeQuery,
        TermQuery, TermSetQuery,
    },
    schema::{Field, IndexRecordOption},
};

use crate::{
    Hit, Hits, Key, Model, Part, Question, Result, Shelf, common, meanings,
    shelf::Card,
    shown::{LONG, SHORT, Text, Wanted, around},
    words::{groups, words, written},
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

/// How many pieces the words suggest from every shelf, and how many the meaning does.
const BY_WORDS: usize = 200;
const BY_MEANING: usize = 100;

/// Whoever looks for “Road trip” wants the album and a few of its photos, but not hundreds of them before everything else
/// that has to do with it. So many of what is only found because of where it belongs keep their place.
const MOST_WITHIN: usize = 3;

/// Who wants the newest first wants only what is about it, and not something newer that has a little to do with it. This
/// much of the best has to fit.
const LEAST_OF_NEWEST: f32 = 0.7;

/// Something longer is a text and not a question. Its first words have to do.
const MOST_WORDS: usize = 32;

/// Shorter than this, the beginning of a word is the beginning of too many.
const SHORTEST_BEGINNING: usize = 2;
const MOST_ENDINGS: usize = 50;

/// Looks on all of these shelves, the best first. Each shelf needs the model that has read it. Without it only words count.
pub fn search(shelves: &[&Shelf], question: &Question, models: &[&dyn Model]) -> Result<Hits> {
    search_with(&Weights::default(), shelves, question, models)
}

pub fn search_with(weights: &Weights, shelves: &[&Shelf], question: &Question, models: &[&dyn Model]) -> Result<Hits> {
    let readers: Vec<Searcher> = shelves.iter().map(|shelf| shelf.searcher()).collect();
    let mut asked = Vec::new();
    for word in words(question.text) {
        if !asked.contains(&word) && asked.len() < MOST_WORDS {
            asked.push(word);
        }
    }
    if asked.is_empty() {
        return newest(shelves, &readers, question);
    }

    let last = asked.len() - 1;
    let ends_open = question.is_typing && question.text.ends_with(char::is_alphanumeric);
    let all = All { shelves, readers: &readers };
    let (mut wanted, mut worth) = (Vec::new(), Vec::new());
    for (n, word) in asked.into_iter().enumerate() {
        let known = all.with(&word)?;
        worth.push(all.worth(&word, known)?);
        wanted.push(Wanted::new(word, ends_open && n == last, known == 0));
    }

    let mut meant: HashMap<&str, Vec<f32>> = HashMap::new();

    let mut best: HashMap<String, Found> = HashMap::new();
    for (n, (shelf, reader)) in shelves.iter().zip(&readers).enumerate() {
        let mut suggested: HashMap<DocAddress, Card> = HashMap::new();
        let query = by_words(shelf, reader, question, &wanted)?;
        let collector = TopDocs::with_limit(BY_WORDS).order_by_score();
        for (_, address) in reader.search_with_statistics_provider(&query, &collector, &all)? {
            suggested.insert(address, shelf.card(reader, address)?);
        }
        if question.is_newest_first {
            // There can be so many with these words that the newest are not among the best.
            let collector = TopDocs::with_limit(pieces_for(question)).order_by_fast_field::<i64>("at", Order::Desc);
            for (_, address) in reader.search(&by_all_words(shelf, reader, question, &wanted)?, &collector)? {
                suggested.insert(address, shelf.card(reader, address)?);
            }
        }
        // While somebody types, nobody can tell what they mean, and nobody wants to wait.
        let model = if question.is_typing { None } else { shelf.model()? };
        let model = model.and_then(|name| models.iter().find(|model| model.name() == name));
        let meant = match model {
            Some(model) => match meant.entry(model.name()) {
                Entry::Occupied(known) => Some(&*known.into_mut()),
                Entry::Vacant(place) => {
                    model.read(&[question.text], true)?.into_iter().next().map(|read| &*place.insert(read))
                }
            },
            None => None,
        };
        let seen: HashMap<String, f32> = question
            .suggested
            .iter()
            .filter(|(of, ..)| *of == n)
            .map(|(_, key, fits)| (key.to_text(), *fits))
            .collect();
        if !seen.is_empty() {
            let keys: Vec<&Key> =
                question.suggested.iter().filter(|(of, ..)| *of == n).map(|(_, key, _)| key).collect();
            for (address, card) in shelf.pieces_of(&keys)? {
                // Somebody may ask for something else.
                if question.is_about(&card) {
                    suggested.insert(address, card);
                }
            }
        }
        if let Some(meant) = meant {
            for (address, card) in by_meaning(shelf, reader, question, meant)? {
                suggested.insert(address, card);
            }
        }
        let cards: Vec<Card> = suggested.into_values().collect();
        let numbers: Vec<Option<u64>> = cards.iter().map(Card::number).collect();
        let close = match meant {
            Some(meant) => meanings::closeness(&shelf.book, meant, &numbers)?,
            None => vec![None; cards.len()],
        };
        for (card, close) in cards.into_iter().zip(close) {
            let meaning = close.map_or(0.0, |close| how_close(weights, close));
            let meaning = seen.get(&card.key).map_or(meaning, |fits| meaning.max(fits * SAME));
            let (words, own) = how_well(weights, &card, &wanted, &worth);
            let mut score = together(weights, words, meaning, card.when());
            if is_called(&card.title, &wanted) {
                score = CALLED + (1.0 - CALLED) * score;
            }
            let found = Found { shelf: n, score, words, meaning, is_like_the_others: own < words / 2.0, card };
            match best.entry(format!("{n}/{}", found.card.key)) {
                Entry::Vacant(place) => _ = place.insert(found),
                Entry::Occupied(mut known) if known.get().score < found.score => _ = known.insert(found),
                Entry::Occupied(_) => {}
            }
        }
    }

    let mut best: Vec<Found> = best.into_values().collect();
    best.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.card.key.cmp(&b.card.key)));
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
    Hits { hits: some.filter_map(|found| found.show(wanted, worth, question.is_long)).collect(), total }
}

impl Question<'_> {
    fn is_about(&self, card: &Card) -> bool {
        let at = card.when();
        (self.kinds.is_empty() || self.kinds.contains(&card.kind.as_str()))
            && self.from.is_none_or(|from| at.is_some_and(|at| at >= from))
            && self.until.is_none_or(|until| at.is_some_and(|at| at <= until))
            && self.with.iter().all(|any| card.is_with(any))
            && !card.labels.iter().any(|label| self.without.contains(&label.as_str()))
            && !card.key.split_once('/').is_some_and(|(source, _)| self.without_sources.contains(&source))
            && !self.except.iter().any(|key| key.to_text() == card.key)
    }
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
    fn show(self, wanted: &[Wanted], worth: &[f32], is_long: bool) -> Option<Hit> {
        let Self { shelf, card, score, words, meaning, .. } = self;
        let (text, marks) = around(&card.part.text, wanted, worth, if is_long { LONG } else { SHORT });
        Some(Hit {
            whole: card.text(),
            shelf,
            key: Key::from_text(&card.key)?,
            at: card.when(),
            kind: card.kind,
            title: card.title,
            within: card.within,
            labels: card.labels,
            part: Part { text, ..card.part },
            marks,
            score,
            words,
            meaning,
        })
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

/// How much of the question the words of a piece answer, from 0 to 1, with and without where it belongs.
fn how_well(weights: &Weights, card: &Card, wanted: &[Wanted], worth: &[f32]) -> (f32, f32) {
    let title = Text::new(&card.title);
    let in_title = title.fits(wanted);
    let within = Text::new(&card.within).fits(wanted);
    let name = Text::new(card.part.name.as_deref().unwrap_or_default()).fits(wanted);
    let text = Text::new(&card.part.text).fits(wanted);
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

/// How rare something is counts everything that is searched, and nothing else.
struct All<'a> {
    shelves: &'a [&'a Shelf],
    readers: &'a [Searcher],
}

impl All<'_> {
    fn sum(&self, count: impl Fn(&Shelf, &Searcher) -> tantivy::Result<u64>) -> tantivy::Result<u64> {
        self.shelves.iter().zip(self.readers).map(|(shelf, reader)| count(shelf, reader)).sum()
    }

    /// How many pieces have this word.
    fn with(&self, word: &str) -> Result<u64> {
        let with = |field: fn(&Shelf) -> Field| {
            self.sum(|shelf, reader| reader.doc_freq(&Term::from_field_text(field(shelf), word)))
        };
        Ok(with(|shelf| shelf.fields.words)?.max(with(|shelf| shelf.fields.title)?))
    }

    /// How much it says about a piece that it has this word, which so many have.
    fn worth(&self, word: &str, with: u64) -> Result<f32> {
        let with = with as f32;
        let pieces = self.total_num_docs()? as f32;
        let rare = (1.0 + (pieces - with + 0.5).max(0.0) / (with + 0.5)).ln();
        // With few pieces, everything is rare.
        Ok(if common::is_common(word) { 0.1 * rare.min(3.0) } else { 1.0 + rare })
    }
}

impl Bm25StatisticsProvider for All<'_> {
    fn total_num_tokens(&self, field: Field) -> tantivy::Result<u64> {
        self.sum(|_, reader| Bm25StatisticsProvider::total_num_tokens(reader, field))
    }

    fn total_num_docs(&self) -> tantivy::Result<u64> {
        // It must not be zero, because there is something to divide.
        Ok(self.sum(|_, reader| Bm25StatisticsProvider::total_num_docs(reader))?.max(1))
    }

    fn doc_freq(&self, term: &Term) -> tantivy::Result<u64> {
        self.sum(|_, reader| reader.doc_freq(term))
    }
}

/// Limits what is found to what somebody asked for.
fn only(shelf: &Shelf, question: &Question) -> Option<Box<dyn Query>> {
    let mut limits: Vec<Box<dyn Query>> = Vec::new();
    if !question.kinds.is_empty() {
        let kinds = question.kinds.iter().map(|kind| Term::from_field_text(shelf.fields.kind, kind));
        limits.push(Box::new(TermSetQuery::new(kinds)));
    }
    if question.from.is_some() || question.until.is_some() {
        let at = |at: Option<Timestamp>| {
            let term = |at: Timestamp| Bound::Included(Term::from_field_i64(shelf.fields.at, at.as_second()));
            at.map_or(Bound::Unbounded, term)
        };
        limits.push(Box::new(RangeQuery::new(at(question.from), at(question.until))));
    }
    for any in question.with {
        let any = any.iter().map(|id| Term::from_field_text(shelf.fields.with, &id.to_string()));
        limits.push(Box::new(TermSetQuery::new(any)));
    }
    let without = question.without.iter().map(|label| Term::from_field_text(shelf.fields.labels, label));
    let except = question.except.iter().map(|key| Term::from_field_text(shelf.fields.key, &key.to_text()));
    let not: Vec<Term> = without.chain(except).collect();
    if !not.is_empty() {
        limits.push(Box::new(BooleanQuery::new(vec![
            (Occur::Must, Box::new(AllQuery)),
            (Occur::MustNot, Box::new(TermSetQuery::new(not))),
        ])));
    }
    if !question.without_sources.is_empty() {
        // Keys begin with the source, and `0` comes right after the slash behind it.
        let all_of = |source: &&str| -> (Occur, Box<dyn Query>) {
            let at = |end: char| Term::from_field_text(shelf.fields.key, &format!("{source}{end}"));
            (Occur::MustNot, Box::new(RangeQuery::new(Bound::Included(at('/')), Bound::Excluded(at('0')))))
        };
        let all: (Occur, Box<dyn Query>) = (Occur::Must, Box::new(AllQuery));
        let but = question.without_sources.iter().map(all_of);
        limits.push(Box::new(BooleanQuery::new(std::iter::once(all).chain(but).collect())));
    }
    (!limits.is_empty()).then(|| Box::new(BooleanQuery::intersection(limits)) as Box<dyn Query>)
}

fn limited(query: Box<dyn Query>, shelf: &Shelf, question: &Question) -> Box<dyn Query> {
    match only(shelf, question) {
        // It says yes or no and nothing about how good something is.
        Some(only) => Box::new(BooleanQuery::new(vec![
            (Occur::Must, query),
            (Occur::Must, Box::new(ConstScoreQuery::new(only, 0.0))),
        ])),
        None => query,
    }
}

fn by_words(shelf: &Shelf, reader: &Searcher, question: &Question, wanted: &[Wanted]) -> Result<Box<dyn Query>> {
    let fields = shelf.fields;
    let term = |field, word: &str, boost: f32| -> Box<dyn Query> {
        let query = TermQuery::new(Term::from_field_text(field, word), IndexRecordOption::WithFreqs);
        Box::new(BoostQuery::new(Box::new(query), boost))
    };
    let mut any: Vec<Box<dyn Query>> = Vec::new();
    for word in wanted {
        let whole = if common::is_common(&word.word) { 0.1 } else { 1.0 };
        any.push(term(fields.title, &word.word, 2.0 * whole));
        any.push(term(fields.words, &word.word, whole));
        // The groups of a long word together count as much as the word.
        let groups: Vec<String> = groups(&word.word).map(|group| written(group).collect()).collect();
        let each = whole / groups.len() as f32;
        any.extend(groups.iter().map(|group| term(fields.groups, group, each)));
        if word.is_open && word.word.chars().count() >= SHORTEST_BEGINNING {
            for (field, boost) in [(fields.title, 2.0), (fields.words, 1.0)] {
                any.extend(endings(reader, field, &word.word)?.iter().map(|word| term(field, word, boost)));
            }
        }
    }
    Ok(limited(Box::new(BooleanQuery::union(any)), shelf, question))
}

/// What has all of the words that say something.
fn by_all_words(shelf: &Shelf, reader: &Searcher, question: &Question, wanted: &[Wanted]) -> Result<Box<dyn Query>> {
    let is_any_rare = wanted.iter().any(|word| !common::is_common(&word.word));
    let mut all: Vec<Box<dyn Query>> = Vec::new();
    for word in wanted.iter().filter(|word| !is_any_rare || !common::is_common(&word.word)) {
        let mut any = vec![word.word.clone()];
        let mut terms = Vec::new();
        for field in [shelf.fields.title, shelf.fields.words] {
            if word.is_open && word.word.chars().count() >= SHORTEST_BEGINNING {
                any.extend(endings(reader, field, &word.word)?);
            }
            terms.extend(any.iter().map(|word| Term::from_field_text(field, word)));
        }
        all.push(Box::new(TermSetQuery::new(terms)));
    }
    Ok(limited(Box::new(BooleanQuery::intersection(all)), shelf, question))
}

/// Words that begin like this one.
fn endings(reader: &Searcher, field: Field, beginning: &str) -> Result<Vec<String>> {
    let mut words = HashSet::new();
    for segment in reader.segment_readers() {
        let index = segment.inverted_index(field)?;
        let mut stream = index.terms().range().ge(beginning).into_stream()?;
        let mut count = 0;
        while stream.advance() && count < MOST_ENDINGS {
            let Some(word) = std::str::from_utf8(stream.key()).ok().filter(|word| word.starts_with(beginning)) else {
                break;
            };
            words.insert(word.to_owned());
            count += 1;
        }
    }
    words.remove(beginning);
    Ok(words.into_iter().collect())
}

fn by_meaning(shelf: &Shelf, reader: &Searcher, question: &Question, meant: &[f32]) -> Result<Vec<(DocAddress, Card)>> {
    let signs = shelf.signs()?;
    let only = only(shelf, question);
    let near = match &only {
        Some(only) => {
            let may = shelf.texts_of(only)?;
            signs.closest(meant, BY_MEANING, |text| may.contains(&text))
        }
        None => signs.closest(meant, BY_MEANING, |_| true),
    };
    if near.is_empty() {
        return Ok(Vec::new());
    }
    let texts = TermSetQuery::new(near.into_iter().map(|text| Term::from_field_u64(shelf.fields.text, text)));
    let query = limited(Box::new(texts), shelf, question);
    let found = reader.search(&query, &tantivy::collector::DocSetCollector)?;
    found.into_iter().map(|address| Ok((address, shelf.card(reader, address)?))).collect()
}

/// Some things have many pieces.
fn pieces_for(question: &Question) -> usize {
    ((question.skip + question.most) * 5).max(50)
}

/// The newest first.
fn by_time(found: &mut [Found]) {
    found.sort_by(|a, b| b.card.at.cmp(&a.card.at).then_with(|| a.card.key.cmp(&b.card.key)));
}

/// What there is of these kinds and from this time, when somebody asks for nothing else.
fn newest(shelves: &[&Shelf], readers: &[Searcher], question: &Question) -> Result<Hits> {
    let mut all: HashMap<String, Found> = HashMap::new();
    if question.kinds.is_empty() && question.from.is_none() && question.until.is_none() && question.with.is_empty() {
        return Ok(Hits::default());
    }
    for (n, (shelf, reader)) in shelves.iter().zip(readers).enumerate() {
        let Some(query) = only(shelf, question) else { continue };
        let most = TopDocs::with_limit(pieces_for(question));
        for (_, address) in reader.search(&query, &most.order_by_fast_field::<i64>("at", Order::Desc))? {
            let card = shelf.card(reader, address)?;
            let key = format!("{n}/{}", card.key);
            all.entry(key).or_insert(Found {
                shelf: n,
                card,
                score: 1.0,
                words: 0.0,
                meaning: 0.0,
                is_like_the_others: false,
            });
        }
    }
    let mut all: Vec<Found> = all.into_values().collect();
    by_time(&mut all);
    Ok(page(all, question, &[], &[]))
}
