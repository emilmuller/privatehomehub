//! What the same people may see, in a database that only they can open.
//!
//! It can always be made again from what it is about, so a shelf that an older hub has written begins anew instead of being
//! changed.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use jiff::Timestamp;
use serde::Serialize;
use sqlx::{AssertSqlSafe, FromRow, PgConnection, PgPool, types::Json};
use uuid::Uuid;

use crate::{
    Key, Model, Part, Result, SearchError, Thing, meanings,
    pieces::{pieces, with_its_place},
    words::words,
};

/// Another one when what is written, or how, has changed. Older shelves are made again.
const FORMAT: &str = "5";

const SCHEMA: &str = include_str!("schema.sql");

/// What the model reads in one go.
const AT_ONCE: usize = 16;

/// How many pieces are written with one statement.
const PIECES: usize = 200;

/// A piece as it is shown and looked at more closely.
#[derive(FromRow)]
pub(crate) struct Card {
    pub id: i64,
    pub source: String,
    pub thing: Uuid,
    pub kind: String,
    pub title: String,
    pub within: String,
    pub at: Option<i64>,
    pub labels: Vec<String>,
    part: Json<Part>,
    pub content: String,
    /// Under which its meaning is kept, if it has one.
    pub text: Option<i64>,
}

/// The columns that a [`Card`] is made of, from `search.pieces p`.
pub(crate) const CARD: &str =
    "p.id, p.source, p.thing, p.kind, p.title, p.within, p.at, p.labels, p.part, p.content, p.text";

impl Card {
    pub fn key(&self) -> Key {
        Key::new(self.source.clone(), self.thing)
    }

    pub fn when(&self) -> Option<Timestamp> {
        self.at.and_then(|at| Timestamp::from_second(at).ok())
    }

    pub fn name(&self) -> &str {
        self.part.name.as_deref().unwrap_or_default()
    }

    /// What the model reads for it.
    pub fn whole(&self) -> String {
        with_its_place(&self.title, &self.within, self.name(), &self.content)
    }

    /// The part with this text instead of its own.
    pub fn part_with(&self, text: String) -> Part {
        Part { text, ..self.part.0.clone() }
    }

    fn into_part(self) -> Part {
        Part { text: self.content, ..self.part.0 }
    }
}

/// A piece on its way into the database.
#[derive(Serialize)]
struct NewPiece<'a> {
    source: &'a str,
    thing: Uuid,
    kind: Cow<'a, str>,
    title: Cow<'a, str>,
    within: Cow<'a, str>,
    at: Option<i64>,
    labels: Vec<Cow<'a, str>>,
    concerns: Vec<Uuid>,
    part: Part,
    content: Cow<'a, str>,
    text: Option<i64>,
    title_words: Vec<String>,
    words: Vec<String>,
}

/// PostgreSQL keeps every character but this one, which some files are full of.
fn clean(text: &str) -> Cow<'_, str> {
    if text.contains('\0') { text.replace('\0', " ").into() } else { text.into() }
}

fn new_pieces(thing: &Thing) -> impl Iterator<Item = NewPiece<'_>> {
    let mut concerns = thing.with.clone();
    concerns.push(thing.key.id);
    let title_words = words(&thing.title);
    pieces(thing).into_iter().map(move |piece| {
        let name = piece.part.name.as_deref().map(clean);
        let (title, within, content) = (clean(&thing.title), clean(&thing.within), clean(piece.text));
        let name_text = name.as_deref().unwrap_or_default();
        let mut all = title_words.clone();
        all.extend([&*within, name_text, &*content].into_iter().flat_map(words));
        let text = with_its_place(&title, &within, name_text, &content);
        NewPiece {
            source: &thing.key.source,
            thing: thing.key.id,
            kind: clean(&thing.kind),
            at: thing.at.map(Timestamp::as_second),
            labels: thing.labels.iter().map(|label| clean(label)).collect(),
            concerns: concerns.clone(),
            text: (!piece.part.only_words).then(|| meanings::number_of(&text)),
            part: Part {
                name: name.map(Cow::into_owned),
                page: piece.part.page,
                id: piece.part.id,
                only_words: piece.part.only_words,
                text: String::new(),
            },
            title,
            within,
            content,
            title_words: title_words.clone(),
            words: all,
        }
    })
}

/// See [`Shelf::name_of`].
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Name {
    pub kind: String,
    pub title: String,
    pub labels: Vec<String>,
}

/// Everything that the same people may see, ready to be searched. Cheap to clone.
#[derive(Clone)]
pub struct Shelf {
    pub(crate) pool: PgPool,
    /// Something was taken away since the last time that somebody tidied.
    is_untidy: Arc<AtomicBool>,
    was_empty: bool,
}

impl Shelf {
    /// Opens the one in this database, or makes a new one. It keeps to a schema of its own, so the database can have
    /// anything else in it that the same people may see.
    pub async fn open(pool: PgPool) -> Result<Self> {
        let query = "select obj_description(to_regnamespace('search'), 'pg_namespace')";
        let format: Option<String> = sqlx::query_scalar(query).fetch_one(&pool).await?;
        if format.as_deref() != Some(FORMAT) {
            let mut change = pool.begin().await?;
            sqlx::raw_sql("set local client_min_messages = warning; drop schema if exists search cascade")
                .execute(&mut *change)
                .await?;
            sqlx::raw_sql(SCHEMA).execute(&mut *change).await?;
            // Written last, so a shelf that has it is complete. The number is one from above.
            let note = AssertSqlSafe(format!("comment on schema search is '{FORMAT}'"));
            sqlx::raw_sql(note).execute(&mut *change).await?;
            change.commit().await?;
        }
        let query = "insert into search.this (pieces) select 0 where not exists (select from search.this)";
        let was_empty = sqlx::query(query).execute(&pool).await?.rows_affected() > 0;
        // Nobody knows whether there was time to tidy before the hub was stopped.
        Ok(Self { pool, is_untidy: Arc::new(true.into()), was_empty })
    }

    /// Whether there was nothing here when it was opened, because it is new, or because the computer went off without
    /// notice. Then somebody has to say again what belongs here.
    pub fn was_empty(&self) -> bool {
        self.was_empty
    }

    /// What stands here from this source, and in which version.
    pub async fn known(&self, source: &str) -> Result<HashMap<Uuid, u64>> {
        let query = "select id, version from search.things where source = $1";
        let known: Vec<(Uuid, i64)> = sqlx::query_as(query).bind(source).fetch_all(&self.pool).await?;
        Ok(known.into_iter().map(|(id, version)| (id, version.cast_unsigned())).collect())
    }

    /// Which versions of these stand here, of those that do.
    pub async fn versions(&self, source: &str, ids: &[Uuid]) -> Result<HashMap<Uuid, u64>> {
        let query = "select id, version from search.things where source = $1 and id = any($2)";
        let known: Vec<(Uuid, i64)> = sqlx::query_as(query).bind(source).bind(ids).fetch_all(&self.pool).await?;
        Ok(known.into_iter().map(|(id, version)| (id, version.cast_unsigned())).collect())
    }

    pub async fn count(&self) -> Result<u64> {
        let count: i64 = sqlx::query_scalar("select count(*) from search.things").fetch_one(&self.pool).await?;
        Ok(count.cast_unsigned())
    }

    /// Takes these in, also when they are here already, and takes the others away. All of it can be found, or cannot be
    /// found any more, when this returns.
    pub async fn change(&self, things: &[Thing], gone: &[Key]) -> Result<()> {
        if things.is_empty() && gone.is_empty() {
            return Ok(());
        }
        // If something is in there twice, the last one counts.
        let mut seen = HashSet::new();
        let mut things: Vec<&Thing> = things.iter().rev().filter(|thing| seen.insert(&thing.key)).collect();
        things.reverse();

        let mut change = self.pool.begin().await?;
        let (sources, ids) = in_columns(things.iter().map(|thing| &thing.key).chain(gone));
        let query = "
            delete from search.things t using unnest($1::text[], $2::uuid[]) as old (source, id)
            where t.source = old.source and t.id = old.id";
        sqlx::query(query).bind(&sources).bind(&ids).execute(&mut *change).await?;
        take_away(&mut change, &sources, &ids).await?;

        let (sources, ids) = in_columns(things.iter().map(|thing| &thing.key));
        let versions: Vec<i64> = things.iter().map(|thing| thing.version.cast_signed()).collect();
        let query = "
            insert into search.things (source, id, version)
            select * from unnest($1::text[], $2::uuid[], $3::bigint[])";
        sqlx::query(query).bind(&sources).bind(&ids).bind(&versions).execute(&mut *change).await?;

        let mut some = Vec::with_capacity(PIECES);
        let mut texts = Vec::new();
        for piece in things.iter().copied().flat_map(new_pieces) {
            texts.extend(piece.text);
            some.push(piece);
            if some.len() == PIECES {
                add(&mut change, &some).await?;
                some.clear();
            }
        }
        add(&mut change, &some).await?;
        meanings::wait_for(&mut change, &texts).await?;
        change.commit().await?;
        self.is_untidy.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Lets the model read some of what it has not read yet, the newest first. Says whether there is more. If another model did
    /// this until now, that one answers questions until this one has read everything.
    pub async fn read_some(&self, model: Arc<dyn Model>) -> Result<bool> {
        let number = meanings::begin_with(&self.pool, model.name()).await?;
        let query = "select text from search.waiting order by place desc limit $1";
        let waiting: Vec<i64> = sqlx::query_scalar(query).bind(AT_ONCE as i64).fetch_all(&self.pool).await?;
        let mut found: HashMap<i64, String> = HashMap::new();
        if !waiting.is_empty() {
            let query =
                format!("select {CARD} from (select distinct on (text) * from search.pieces where text = any($1)) p");
            let cards: Vec<Card> = sqlx::query_as(AssertSqlSafe(query)).bind(&waiting).fetch_all(&self.pool).await?;
            found.extend(cards.iter().filter_map(|card| Some((card.text?, card.whole()))));
        }
        let (texts, wholes): (Vec<i64>, Vec<String>) =
            waiting.iter().filter_map(|text| Some((*text, found.remove(text)?))).unzip();
        let meanings = read_with(model, wholes, false).await?;
        let read: Vec<(i64, Vec<f32>)> = texts.into_iter().zip(meanings).collect();
        meanings::keep(&self.pool, number, &waiting, &read).await
    }

    /// The name of the model that has read what is here. Questions have to be read by the same one.
    pub async fn model(&self) -> Result<Option<String>> {
        Ok(meanings::in_use(&self.pool).await?.map(|(_, name)| name))
    }

    /// How many pieces the model has not read yet.
    pub async fn waiting(&self) -> Result<u64> {
        meanings::count_waiting(&self.pool).await
    }

    /// How many pieces this model has not read yet, and how many there are.
    pub async fn progress(&self, model: &str) -> Result<(u64, u64)> {
        let all: i64 = sqlx::query_scalar("select pieces from search.this").fetch_one(&self.pool).await?;
        let all = all.cast_unsigned();
        let has_begun = meanings::newest(&self.pool).await?.is_some_and(|(_, name)| name == model);
        // Several pieces with the same text are read once.
        Ok((if has_begun { self.waiting().await?.min(all) } else { all }, all))
    }

    /// The whole of something, in its order.
    pub async fn read(&self, key: &Key) -> Result<Vec<Part>> {
        let query = format!("select {CARD} from search.pieces p where p.source = $1 and p.thing = $2 order by p.id");
        let cards: Vec<Card> =
            sqlx::query_as(AssertSqlSafe(query)).bind(&key.source).bind(key.id).fetch_all(&self.pool).await?;
        Ok(cards.into_iter().map(Card::into_part).collect())
    }

    /// What is left to say about something that is gone, as long as it still stands here.
    pub async fn name_of(&self, key: &Key) -> Result<Option<Name>> {
        let query = "select kind, title, labels from search.pieces where source = $1 and thing = $2 limit 1";
        Ok(sqlx::query_as(query).bind(&key.source).bind(key.id).fetch_optional(&self.pool).await?)
    }

    /// Makes room of what is gone, and forgets what it meant. Until then it cannot be found, but it is still on the disk.
    /// Only when everything is here that belongs here, or else the model has to read it again.
    pub async fn tidy(&self) -> Result<()> {
        if !self.is_untidy.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        let done = self.make_room().await;
        if done.is_err() {
            self.is_untidy.store(true, Ordering::Relaxed);
        }
        done
    }

    async fn make_room(&self) -> Result<()> {
        meanings::forget_what_is_gone(&self.pool).await?;
        let query = "vacuum (analyze) search.pieces, search.vocabulary, search.things, search.meanings, search.signs";
        sqlx::raw_sql(query).execute(&self.pool).await?;
        Ok(())
    }
}

/// Reading takes a processor for a while, and there are only a few that everything else runs on.
pub(crate) async fn read_with(model: Arc<dyn Model>, texts: Vec<String>, is_question: bool) -> Result<Vec<Vec<f32>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let read = move || {
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        model.read(&texts, is_question)
    };
    tokio::task::spawn_blocking(read).await.map_err(|error| SearchError::Model(error.to_string()))?
}

fn in_columns<'a>(keys: impl Iterator<Item = &'a Key>) -> (Vec<&'a str>, Vec<Uuid>) {
    keys.map(|key| (&*key.source, key.id)).unzip()
}

async fn add(change: &mut PgConnection, pieces: &[NewPiece<'_>]) -> Result<()> {
    if pieces.is_empty() {
        return Ok(());
    }
    let query = "
        with new as (
            insert into search.pieces
                (source, thing, kind, title, within, at, labels, concerns, part, content, text, title_words, words)
            select source, thing, kind, title, within, at, labels, concerns, part, content, text,
                array_to_tsvector(title_words), array_to_tsvector(words)
            from jsonb_to_recordset($1) as new (
                source text, thing uuid, kind text, title text, within text, at bigint, labels text[], concerns uuid[],
                part jsonb, content text, text bigint, title_words text[], words text[]
            )
            returning title_words, words
        ), counted as (
            insert into search.vocabulary as v (word, pieces, titles)
            select word, sum(piece), sum(title) from (
                select unnest(tsvector_to_array(words)) as word, 1 as piece, 0 as title from new
                union all
                select unnest(tsvector_to_array(title_words)), 0, 1 from new
            ) each group by word order by word
            on conflict (word) do update set pieces = v.pieces + excluded.pieces, titles = v.titles + excluded.titles
        )
        update search.this set pieces = pieces + $2";
    sqlx::query(query).bind(Json(pieces)).bind(pieces.len() as i64).execute(change).await?;
    Ok(())
}

async fn take_away(change: &mut PgConnection, sources: &[&str], ids: &[Uuid]) -> Result<()> {
    let query = "
        with gone as (
            delete from search.pieces p using unnest($1::text[], $2::uuid[]) as old (source, thing)
            where p.source = old.source and p.thing = old.thing
            returning p.title_words, p.words
        ), less as (
            select word, sum(piece) as pieces, sum(title) as titles from (
                select unnest(tsvector_to_array(words)) as word, 1 as piece, 0 as title from gone
                union all
                select unnest(tsvector_to_array(title_words)), 0, 1 from gone
            ) each group by word
        ), counted as (
            update search.vocabulary v set pieces = v.pieces - less.pieces, titles = v.titles - less.titles
            from less where v.word = less.word
            returning v.word, v.pieces
        ), this as (
            update search.this set pieces = pieces - (select count(*) from gone)
        )
        select word from counted where pieces <= 0";
    let unused: Vec<String> = sqlx::query_scalar(query).bind(sources).bind(ids).fetch_all(&mut *change).await?;
    sqlx::query("delete from search.vocabulary where word = any($1)").bind(&unused).execute(change).await?;
    Ok(())
}
