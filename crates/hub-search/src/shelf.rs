//! One index in a folder of its own.
//!
//! It can always be made again from what it is about, so a folder that cannot be read, or that an older hub has written,
//! begins anew instead of being repaired.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use jiff::Timestamp;
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};
use tantivy::{
    DocId, Index, IndexReader, IndexWriter, ReloadPolicy, Score, Searcher, SegmentReader, TantivyDocument, Term,
    collector::{Collector, DocSetCollector, SegmentCollector},
    columnar::Column,
    merge_policy::NoMergePolicy,
    query::{AllQuery, Query, TermQuery, TermSetQuery},
    schema::{
        FAST, Field, INDEXED, IndexRecordOption, STRING, Schema, TantivyDocument as Document, TextFieldIndexing,
        TextOptions, Value,
    },
    tokenizer::TextAnalyzer,
};
use uuid::Uuid;

use crate::{
    Key, Model, Part, Result, Thing,
    meanings::{self, Signs, Texts},
    pieces::{pieces, with_its_place},
    words::Reader,
};

/// Another one when what is written, or how, has changed. Older shelves are made again.
const FORMAT: &str = "4";

/// What tantivy takes at least while it writes.
const MEMORY_TO_WRITE: usize = 15_000_000;
const MEMORY_TO_READ: usize = 8_000_000;

/// What the model reads in one go.
const AT_ONCE: usize = 16;

/// The version of every thing that stands here.
const THINGS: TableDefinition<&str, u64> = TableDefinition::new("things");

#[derive(Clone, Copy)]
pub(crate) struct Fields {
    pub key: Field,
    pub kind: Field,
    pub at: Field,
    pub labels: Field,
    pub with: Field,
    pub text: Field,
    pub title: Field,
    pub words: Field,
    pub groups: Field,
    card: Field,
}

/// What is kept of each piece, to show it and to look closer.
#[derive(Serialize, Deserialize)]
pub(crate) struct Card {
    #[serde(rename = "k")]
    pub key: String,
    #[serde(rename = "s")]
    pub kind: String,
    #[serde(rename = "t")]
    pub title: String,
    #[serde(rename = "w", default, skip_serializing_if = "String::is_empty")]
    pub within: String,
    #[serde(rename = "p")]
    pub part: Part,
    #[serde(rename = "a", default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(rename = "l", default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(rename = "o", default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<Uuid>,
}

/// See [`Shelf::name_of`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub kind: String,
    pub title: String,
    pub labels: Vec<String>,
}

impl Card {
    pub fn when(&self) -> Option<Timestamp> {
        self.at.and_then(|at| Timestamp::from_second(at).ok())
    }

    fn id(&self) -> Option<Uuid> {
        Some(Key::from_text(&self.key)?.id)
    }

    /// Whether it has to do with one of these, or is one of them.
    pub fn is_with(&self, any: &[Uuid]) -> bool {
        self.id().is_some_and(|id| any.contains(&id)) || self.with.iter().any(|id| any.contains(id))
    }

    /// Under which its meaning is kept, if it has one.
    pub fn number(&self) -> Option<u64> {
        (!self.part.only_words).then(|| meanings::number_of(&self.text()))
    }

    /// What the model reads for it.
    pub fn text(&self) -> String {
        let name = self.part.name.as_deref().unwrap_or_default();
        with_its_place(&self.title, &self.within, name, &self.part.text)
    }
}

/// Everything that the same people may see, ready to be searched.
pub struct Shelf {
    pub(crate) fields: Fields,
    pub(crate) book: Database,
    reader: IndexReader,
    index: Index,
    writer: Mutex<Option<IndexWriter>>,
    signs: Mutex<Option<Arc<Signs>>>,
    /// Something was taken away and is still in the files.
    is_untidy: Mutex<bool>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing is left half done in there.
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shelf {
    /// Nobody else may have this folder open.
    pub fn open(folder: &Path) -> Result<Self> {
        let format = folder.join("format");
        if fs::read_to_string(&format).is_ok_and(|known| known == FORMAT) {
            match Self::open_files(folder) {
                Ok(shelf) => return Ok(shelf),
                Err(error) => tracing::warn!("An index has to be made again: {error}"),
            }
        }
        if folder.exists() {
            fs::remove_dir_all(folder)?;
        }
        fs::create_dir_all(folder.join("words"))?;
        let shelf = Self::open_files(folder)?;
        fs::write(format, FORMAT)?;
        Ok(shelf)
    }

    fn open_files(folder: &Path) -> Result<Self> {
        let (schema, fields) = schema();
        let words: PathBuf = folder.join("words");
        let directory = tantivy::directory::MmapDirectory::open(words).map_err(tantivy::TantivyError::from)?;
        let index = Index::open_or_create(directory, schema)?;
        for in_groups in [false, true] {
            index.tokenizers().register(tokenizer(in_groups), TextAnalyzer::from(Reader { in_groups }));
        }
        let reader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into()?;
        let book = Database::builder()
            .set_cache_size(MEMORY_TO_READ)
            .create(folder.join("book.redb"))
            .map_err(redb::Error::from)?;
        let begin = || -> Result<(), redb::Error> {
            let write = book.begin_write()?;
            write.open_table(THINGS)?;
            meanings::prepare(&write)?;
            Ok(write.commit()?)
        };
        begin()?;
        Ok(Self {
            fields,
            book,
            reader,
            index,
            writer: Mutex::default(),
            signs: Mutex::default(),
            // Nobody knows whether there was time to tidy before the hub was stopped.
            is_untidy: Mutex::new(true),
        })
    }

    pub(crate) fn searcher(&self) -> Searcher {
        self.reader.searcher()
    }

    /// What stands here from this source, and in which version.
    pub fn known(&self, source: &str) -> Result<HashMap<Uuid, u64>> {
        let read = || -> Result<_, redb::Error> {
            let things = self.book.begin_read()?.open_table(THINGS)?;
            // The next letter after the slash ends the range.
            let (from, to) = (format!("{source}/"), format!("{source}0"));
            let mut known = HashMap::new();
            for entry in things.range(from.as_str()..to.as_str())? {
                let (key, version) = entry?;
                if let Some(key) = Key::from_text(key.value()) {
                    known.insert(key.id, version.value());
                }
            }
            Ok(known)
        };
        Ok(read()?)
    }

    /// Which version of this stands here.
    pub fn version(&self, key: &Key) -> Result<Option<u64>> {
        let read = || -> Result<_, redb::Error> {
            let things = self.book.begin_read()?.open_table(THINGS)?;
            Ok(things.get(key.to_text().as_str())?.map(|version| version.value()))
        };
        Ok(read()?)
    }

    pub fn count(&self) -> Result<u64> {
        let read = || -> Result<_, redb::Error> { Ok(self.book.begin_read()?.open_table(THINGS)?.len()?) };
        Ok(read()?)
    }

    /// Takes these in, also when they are here already, and takes the others away. All of it can be found, or cannot be
    /// found any more, when this returns.
    pub fn change(&self, things: &[Thing], gone: &[Key]) -> Result<()> {
        if things.is_empty() && gone.is_empty() {
            return Ok(());
        }
        let mut texts = Vec::new();
        self.write(|writer| {
            for key in things.iter().map(|thing| &thing.key).chain(gone) {
                writer.delete_term(Term::from_field_text(self.fields.key, &key.to_text()));
            }
            for thing in things {
                for piece in pieces(thing) {
                    let card = Card {
                        key: thing.key.to_text(),
                        kind: thing.kind.clone().into_owned(),
                        title: thing.title.clone(),
                        within: thing.within.clone(),
                        part: Part { text: piece.text.to_owned(), ..piece.part.clone() },
                        at: thing.at.map(Timestamp::as_second),
                        labels: thing.labels.iter().map(|label| label.clone().into_owned()).collect(),
                        with: thing.with.clone(),
                    };
                    let text = card.number();
                    writer.add_document(self.document(&card, text))?;
                    texts.extend(text);
                }
            }
            Ok(())
        })?;
        // If the hub is stopped here, the next comparison finds an older version and does it again.
        let note = || -> Result<(), redb::Error> {
            let write = self.book.begin_write()?;
            {
                let mut known = write.open_table(THINGS)?;
                for key in gone {
                    known.remove(key.to_text().as_str())?;
                }
                for thing in things {
                    known.insert(thing.key.to_text().as_str(), thing.version)?;
                }
            }
            meanings::wait_for(&write, texts)?;
            Ok(write.commit()?)
        };
        note()?;
        *lock(&self.is_untidy) = true;
        Ok(())
    }

    fn document(&self, card: &Card, text: Option<u64>) -> Document {
        let Fields { key, kind, at, labels, with, text: number, title, words, groups, card: whole } = self.fields;
        let mut document = Document::new();
        document.add_text(key, &card.key);
        document.add_text(kind, &card.kind);
        if let Some(when) = card.at {
            document.add_i64(at, when);
        }
        for id in card.with.iter().copied().chain(card.id()) {
            document.add_text(with, id.to_string());
        }
        for label in &card.labels {
            document.add_text(labels, label);
        }
        if let Some(text) = text {
            document.add_u64(number, text);
        }
        document.add_text(title, &card.title);
        let name = card.part.name.as_deref().unwrap_or_default();
        for text in [&card.within, name, &card.part.text] {
            document.add_text(words, text);
        }
        for text in [&card.title, &card.within, name, &card.part.text] {
            document.add_text(groups, text);
        }
        document.add_bytes(whole, serde_json::to_vec(card).unwrap_or_default().as_slice());
        document
    }

    fn write(&self, change: impl FnOnce(&mut IndexWriter) -> Result<()>) -> Result<()> {
        let mut writer = lock(&self.writer);
        let open = match writer.take() {
            Some(open) => open,
            None => self.index.writer_with_num_threads(1, MEMORY_TO_WRITE)?,
        };
        // If something goes wrong, the writer is dropped with what it was about to do.
        let mut open = open;
        change(&mut open)?;
        open.commit()?;
        self.reader.reload()?;
        *writer = Some(open);
        Ok(())
    }

    /// Lets the model read some of what it has not read yet, the newest first. Says how much is left. If another model did
    /// this until now, that one answers questions until this one has read everything.
    pub fn read_some(&self, model: &dyn Model) -> Result<u64> {
        meanings::begin_with(&self.book, model.name(), || Ok(self.texts()?.into_iter().collect()))?;
        let waiting = meanings::waiting(&self.book, AT_ONCE)?;
        let mut found: HashMap<u64, String> = HashMap::new();
        if !waiting.is_empty() {
            for (_, card) in self.cards(waiting.iter().map(|(_, text)| *text))? {
                let text = card.text();
                found.insert(meanings::number_of(&text), text);
            }
        }
        let texts: Vec<&str> = waiting.iter().filter_map(|(_, text)| found.get(text)).map(String::as_str).collect();
        let mut read = if texts.is_empty() { Vec::new() } else { model.read(&texts, false)? }.into_iter();
        let read: Vec<_> = waiting
            .into_iter()
            .map(|place| (place, found.contains_key(&place.1).then(|| read.next()).flatten()))
            .collect();
        let took_over = meanings::keep(&self.book, &read)?;
        let is_in_use = self.model()?.is_some_and(|name| name == model.name());
        let mut signs = lock(&self.signs);
        if took_over || !is_in_use {
            *signs = signs.take().filter(|_| !took_over);
        } else if let Some(signs) = signs.as_mut() {
            let signs = Arc::make_mut(signs);
            for ((_, text), meaning) in &read {
                if let Some(meaning) = meaning {
                    signs.add_meaning(*text, meaning);
                }
            }
        }
        Ok(meanings::count_waiting(&self.book)?)
    }

    /// The name of the model that has read what is here. Questions have to be read by the same one.
    pub fn model(&self) -> Result<Option<String>> {
        Ok(meanings::in_use(&self.book)?.map(|(_, name)| name))
    }

    /// How many pieces the model has not read yet.
    pub fn waiting(&self) -> Result<u64> {
        Ok(meanings::count_waiting(&self.book)?)
    }

    /// How many pieces this model has not read yet, and how many there are.
    pub fn progress(&self, model: &str) -> Result<(u64, u64)> {
        let all = self.searcher().num_docs();
        let has_begun = meanings::newest(&self.book)?.is_some_and(|name| name == model);
        // Several pieces with the same text are read once.
        Ok((if has_begun { self.waiting()?.min(all) } else { all }, all))
    }

    /// The numbers of all texts that stand here.
    fn texts(&self) -> Result<Texts> {
        self.texts_of(&AllQuery)
    }

    /// The numbers of the texts that belong to pieces for which this is true.
    pub(crate) fn texts_of(&self, query: &dyn Query) -> Result<Texts> {
        Ok(self.searcher().search(query, &TextCollector)?)
    }

    /// The pieces with these texts.
    pub(crate) fn cards(&self, texts: impl IntoIterator<Item = u64>) -> Result<Vec<(tantivy::DocAddress, Card)>> {
        let terms: Vec<Term> = texts.into_iter().map(|text| Term::from_field_u64(self.fields.text, text)).collect();
        let searcher = self.searcher();
        let found = searcher.search(&TermSetQuery::new(terms), &DocSetCollector)?;
        found.into_iter().map(|address| Ok((address, self.card(&searcher, address)?))).collect()
    }

    pub(crate) fn card(&self, searcher: &Searcher, address: tantivy::DocAddress) -> Result<Card> {
        let document: TantivyDocument = searcher.doc(address)?;
        let bytes = document.get_first(self.fields.card).and_then(|value| value.as_bytes()).unwrap_or_default();
        serde_json::from_slice(bytes).map_err(|error| crate::SearchError::File(error.into()))
    }

    /// All pieces of these.
    pub(crate) fn pieces_of(&self, keys: &[&Key]) -> Result<Vec<(tantivy::DocAddress, Card)>> {
        let terms = keys.iter().map(|key| Term::from_field_text(self.fields.key, &key.to_text()));
        let searcher = self.searcher();
        let found = searcher.search(&TermSetQuery::new(terms), &DocSetCollector)?;
        found.into_iter().map(|address| Ok((address, self.card(&searcher, address)?))).collect()
    }

    /// The whole of something, in its order.
    pub fn read(&self, key: &Key) -> Result<Vec<Part>> {
        let searcher = self.searcher();
        let term = Term::from_field_text(self.fields.key, &key.to_text());
        let found = searcher.search(&TermQuery::new(term, IndexRecordOption::Basic), &DocSetCollector)?;
        // Pieces of one thing are written together, in their order.
        let found: BTreeSet<_> = found.into_iter().map(|at| (at.segment_ord, at.doc_id)).collect();
        let addresses = found.into_iter().map(|(segment, doc)| tantivy::DocAddress::new(segment, doc));
        addresses.map(|address| Ok(self.card(&searcher, address)?.part)).collect()
    }

    /// What is left to say about something that is gone, as long as it still stands here.
    pub fn name_of(&self, key: &Key) -> Result<Option<Name>> {
        let searcher = self.searcher();
        let term = Term::from_field_text(self.fields.key, &key.to_text());
        let found = searcher.search(&TermQuery::new(term, IndexRecordOption::Basic), &DocSetCollector)?;
        let card = found.into_iter().next().map(|address| self.card(&searcher, address)).transpose()?;
        Ok(card.map(|card| Name { kind: card.kind, title: card.title, labels: card.labels }))
    }

    pub(crate) fn signs(&self) -> Result<Arc<Signs>> {
        let mut signs = lock(&self.signs);
        if let Some(signs) = &*signs {
            return Ok(signs.clone());
        }
        Ok(signs.insert(Arc::new(Signs::load(&self.book)?)).clone())
    }

    /// Frees the memory that is only needed while somebody writes or searches.
    pub fn rest(&self) {
        *lock(&self.writer) = None;
        *lock(&self.signs) = None;
    }

    /// Takes what is gone out of the files as well. Until then it cannot be found, but its words are still on the disk.
    pub fn tidy(&self) -> Result<()> {
        if !std::mem::take(&mut *lock(&self.is_untidy)) {
            return Ok(());
        }
        let done = self.take_out();
        if done.is_err() {
            *lock(&self.is_untidy) = true;
        }
        done
    }

    fn take_out(&self) -> Result<()> {
        {
            let mut place = lock(&self.writer);
            // It may still be putting segments together in the background, and then the ones there are now are gone soon.
            if let Some(writer) = place.take() {
                writer.wait_merging_threads()?;
            }
            let mut writer: IndexWriter = self.index.writer_with_num_threads(1, MEMORY_TO_WRITE)?;
            writer.set_merge_policy(Box::new(NoMergePolicy));
            for segment in self.index.searchable_segment_metas()? {
                if segment.has_deletes() {
                    // One at a time, so that a large index is not written again because of one small thing.
                    writer.merge(&[segment.id()]).wait()?;
                }
            }
            self.reader.reload()?;
            writer.garbage_collect_files().wait()?;
            writer.wait_merging_threads()?;
        }
        let there = self.texts()?;
        meanings::forget_all_but(&self.book, |text| there.contains(&text))?;
        *lock(&self.signs) = None;
        Ok(())
    }
}

/// Finds the numbers of texts without reading the pieces themselves.
struct TextCollector;

struct SegmentTexts {
    numbers: Column<u64>,
    all: Texts,
}

impl Collector for TextCollector {
    type Fruit = Texts;
    type Child = SegmentTexts;

    fn for_segment(&self, _: u32, segment: &SegmentReader) -> tantivy::Result<SegmentTexts> {
        Ok(SegmentTexts { numbers: segment.fast_fields().u64("text")?, all: Texts::default() })
    }

    fn requires_scoring(&self) -> bool {
        false
    }

    fn merge_fruits(&self, segments: Vec<Texts>) -> tantivy::Result<Texts> {
        let mut segments = segments.into_iter();
        let mut all = segments.next().unwrap_or_default();
        segments.for_each(|others| all.extend(others));
        Ok(all)
    }
}

impl SegmentCollector for SegmentTexts {
    type Fruit = Texts;

    fn collect(&mut self, piece: DocId, _: Score) {
        self.all.extend(self.numbers.first(piece));
    }

    fn harvest(self) -> Texts {
        self.all
    }
}

const fn tokenizer(in_groups: bool) -> &'static str {
    if in_groups { "groups" } else { "words" }
}

fn schema() -> (Schema, Fields) {
    let mut schema = Schema::builder();
    // Where in a text a word is does not matter for the order, and to remember it would take a lot of room.
    let read = |in_groups| {
        let how = TextFieldIndexing::default().set_tokenizer(tokenizer(in_groups));
        TextOptions::default().set_indexing_options(how.set_index_option(IndexRecordOption::WithFreqs))
    };
    let fields = Fields {
        key: schema.add_text_field("key", STRING),
        kind: schema.add_text_field("kind", STRING),
        at: schema.add_i64_field("at", FAST | INDEXED),
        labels: schema.add_text_field("labels", STRING),
        with: schema.add_text_field("with", STRING),
        text: schema.add_u64_field("text", FAST | INDEXED),
        title: schema.add_text_field("title", read(false)),
        words: schema.add_text_field("words", read(false)),
        groups: schema.add_text_field("groups", read(true)),
        card: schema.add_bytes_field("card", tantivy::schema::STORED),
    };
    (schema.build(), fields)
}
