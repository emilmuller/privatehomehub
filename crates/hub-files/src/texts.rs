//! What is written in documents, scans and photos: read in the background, and found by whoever may see the file.
//!
//! Reading a picture takes seconds even on a fast computer, so it happens once, a file at a time, with breaks. Until
//! then, whoever asks for a file has it read right away.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use futures::TryStreamExt;
use hub_protocol::File;
use hub_reader::{Page, ReadError, Reading};
use hub_search::{Folded, grams};
use hub_vision::Words;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, blob_id, items},
};

/// Anything larger is no document that people read.
const LARGEST: i64 = 100 << 20;
const TRIES: i32 = 3;
/// Characters in a part.
const PART: usize = 6_000;
/// Of one word, as many parts are looked at.
const MOST_PARTS: i64 = 5_000;
const MOST_WORDS: usize = 24;
/// Letters around what was found.
const AROUND: usize = 350;

/// A place in a file where something is written.
#[derive(Debug)]
pub struct Passage {
    pub file: File,
    /// Counted from 1, and of how many.
    pub page: u32,
    pub pages: u32,
    /// What the page is called, such as the name of a sheet or an attachment.
    pub name: Option<String>,
    pub text: String,
    /// It was read from a picture, so some of it may be wrong.
    pub seen: bool,
    /// Which of the words are in the file or its name.
    pub words: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Passages {
    /// The best first.
    pub passages: Vec<Passage>,
    /// So many more files have some of the words.
    pub more: usize,
    /// Files nobody has read yet.
    pub unread: u64,
}

/// A page as it was read.
#[derive(Debug, sqlx::FromRow)]
pub struct TextPage {
    #[sqlx(try_from = "i32")]
    pub page: u32,
    pub name: Option<String>,
    pub text: String,
    pub seen: bool,
}

#[derive(Debug)]
pub struct FileText {
    pub file: File,
    pub pages: Vec<TextPage>,
    pub is_cut: bool,
    /// Some pages are pictures, and nothing can look at them at the moment.
    pub unseen: bool,
}

/// Something to read.
#[derive(sqlx::FromRow)]
struct Job {
    source: Vec<u8>,
    audience: Uuid,
    name: String,
    mime: String,
    is_picture: bool,
    len: i64,
    /// What to read instead of a picture: it is large enough and always in a format that can be read.
    preview: Option<Vec<u8>>,
    /// What is written in it, if the document it is in knows.
    words: Option<String>,
}

/// `select` for [`Job`], to be continued with a condition on `b`, `i` and its text `t`.
macro_rules! jobs {
    ($rest:literal) => {
        concat!(
            "select b.id as source, b.audience, i.name, i.mime, i.is_picture, b.len, p.blob as preview, i.words
             from blobs b
             join lateral (
                 select i.name, i.mime, i.kind, e.words,
                        i.kind = 'photo' or i.kind = 'enclosed' and i.mime like 'image/%' as is_picture
                 from items i left join enclosed e on e.item = i.id
                 where i.blob = b.id and i.kind in ('photo', 'file', 'enclosed')
                 order by e.words is null, i.added_at desc limit 1
             ) i on true
             left join previews p on p.source = b.id and p.size = 'large'
             left join texts t on t.source = b.id ",
            $rest
        )
    };
}

type Part = (Vec<u8>, i32);

impl Files {
    // Reading

    /// Reads everything that nobody has read yet: documents first, then photos, the newest of each first.
    pub(crate) async fn read_texts(&self) -> Result<()> {
        // Only in memory while there is something to look at.
        let words = OnceCell::new();
        loop {
            let job: Option<Job> = sqlx::query_as(jobs!(
                "where (t.source is null or t.tries < $1 and (t.version < $2 or t.unseen and $3))
                   and (not i.is_picture or i.words is not null or p.blob is not null and $3)
                 order by i.is_picture, i.kind = 'photo', coalesce(t.tries, 0), b.added_at desc limit 1"
            ))
            .bind(TRIES)
            .bind(hub_reader::VERSION)
            .bind(self.0.eyes.reading_folder.is_some())
            .fetch_optional(&self.0.pool)
            .await?;
            let Some(job) = job else { return Ok(()) };
            let start = Instant::now();
            self.read_text_of(&job, &words).await?;
            // The computer has more to do than this, and stays cool.
            if words.initialized() {
                tokio::time::sleep(start.elapsed().min(Duration::from_secs(20))).await;
            }
        }
    }

    async fn read_text_of(&self, job: &Job, words: &OnceCell<Words>) -> Result<()> {
        // Counted before trying, so that a file that crashes the hub is not tried forever.
        let known = sqlx::query(
            "insert into texts (source, tries) select id, 1 from blobs where id = $1
             on conflict (source) do update set tries = texts.tries + 1",
        )
        .bind(&job.source)
        .execute(&self.0.pool)
        .await?;
        if known.rows_affected() == 0 {
            return Ok(());
        }
        let reading = match self.read_job(job, words).await {
            Ok(reading) => reading,
            // Trying again will not help.
            Err(FilesError::Reading(error @ (ReadError::Unknown | ReadError::Damaged))) => {
                tracing::debug!("A file has no text: {error}");
                Reading::default()
            }
            Err(error) => {
                if !error.is_missing() {
                    tracing::warn!("Reading a file failed: {error}");
                }
                return Ok(());
            }
        };
        self.save_text(&job.source, reading).await
    }

    async fn read_job(&self, job: &Job, words: &OnceCell<Words>) -> Result<Reading> {
        if let Some(words) = &job.words {
            let page = Page { name: None, text: words.clone(), seen: false };
            return Ok(Reading { pages: vec![page], ..Reading::default() });
        }
        let (blob, name, mime) = match (&job.preview, job.is_picture) {
            (Some(preview), true) => (preview, String::new(), "image/jpeg".to_owned()),
            _ => (&job.source, job.name.clone(), job.mime.clone()),
        };
        if hub_reader::Kind::of(&name, &mime).is_none() || job.len > LARGEST {
            return Ok(Reading::default());
        }
        let content = self.0.store.read(&blob_id(blob)?, &self.key(job.audience).await?, 0..u64::MAX).await?;
        let content: Vec<u8> = content.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
        let read = move |words: Option<Words>| {
            let reading = hub_reader::read(&name, &mime, &content, words.as_ref());
            (reading, name, mime, content)
        };
        // Most documents need no eyes, and those cost memory.
        let (reading, name, mime, content) = tokio::task::spawn_blocking(move || read(None)).await?;
        let reading = reading?;
        let Some(folder) = self.0.eyes.reading_folder.as_ref().filter(|_| reading.unseen) else { return Ok(reading) };
        let words = words.get_or_try_init(|| Words::open(folder)).await?.clone();
        let read = move || hub_reader::read(&name, &mime, &content, Some(&words));
        Ok(tokio::task::spawn_blocking(read).await??)
    }

    async fn save_text(&self, source: &[u8], reading: Reading) -> Result<()> {
        let mut parts = Vec::new();
        for (number, page) in (1..).zip(&reading.pages) {
            // An empty page still counts.
            let pieces = if page.text.is_empty() { vec![""] } else { pieces(&page.text) };
            parts.extend(pieces.into_iter().map(|text| (number, page, text)));
        }
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("delete from text_parts where source = $1").bind(source).execute(&mut *tx).await?;
        // The file may have been deleted meanwhile.
        let saved = sqlx::query(
            "update texts set version = $2, is_cut = $3, unseen = $4, tries = case when $4 then tries else 0 end
             where source = $1",
        )
        .bind(source)
        .bind(hub_reader::VERSION)
        .bind(reading.is_cut)
        .bind(reading.unseen)
        .execute(&mut *tx)
        .await?;
        if saved.rows_affected() == 0 {
            return Ok(());
        }
        for (part, (number, page, text)) in (0_i32..).zip(parts) {
            let Page { name, seen, .. } = page;
            let folded = Folded::new(text).text;
            sqlx::query(
                "insert into text_parts (source, part, page, name, seen, text, folded, grams)
                 values ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(source)
            .bind(part)
            .bind(number)
            .bind(name)
            .bind(seen)
            .bind(text)
            .bind(&folded)
            .bind(grams(&folded))
            .execute(&mut *tx)
            .await?;
        }
        Ok(tx.commit().await?)
    }

    // Asking

    /// Everything that is written in a file. It is read now if nobody has yet.
    pub async fn text_of(&self, viewer: &Viewer, id: Uuid) -> Result<FileText> {
        let item = self.item(viewer, id).await?;
        let Some(source) = item.blob.clone() else {
            return Err(FilesError::BadRequest("A folder has no text".into()));
        };
        let state = || {
            sqlx::query_as::<_, (bool, bool)>("select is_cut, unseen from texts where source = $1 and version > 0")
                .bind(&source)
                .fetch_optional(&self.0.pool)
        };
        let state = match state().await? {
            Some(state) => state,
            None => {
                let job: Option<Job> =
                    sqlx::query_as(jobs!("where b.id = $1")).bind(&source).fetch_optional(&self.0.pool).await?;
                let job = job.ok_or_else(|| FilesError::BadRequest("A video has no text".into()))?;
                self.read_text_of(&job, &OnceCell::new()).await?;
                state().await?.ok_or_else(|| FilesError::BadRequest("The file can't be read right now".into()))?
            }
        };
        let pages = sqlx::query_as(
            "select page, min(name) as name, bool_or(seen) as seen, string_agg(text, '' order by part) as text
             from text_parts where source = $1 group by page order by page",
        )
        .bind(&source)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(FileText { file: item.show(viewer), pages, is_cut: state.0, unseen: state.1 })
    }

    /// The files that have a folded word in their text.
    pub(crate) async fn with_word(&self, audiences: &[Uuid], word: &str) -> Result<Vec<Vec<u8>>> {
        let grams = grams(word);
        if grams.is_empty() {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_scalar(
            "select distinct p.source from text_parts p join blobs b on b.id = p.source
             where p.grams @> $1 and strpos(p.folded, $2) > 0 and b.audience = any($3) limit $4",
        )
        .bind(grams)
        .bind(word)
        .bind(audiences)
        .bind(MOST_PARTS)
        .fetch_all(&self.0.pool)
        .await?)
    }

    /// Where these words are written, in any order and also within longer words. A place that has more of them, and
    /// rarer ones, comes first. What a file is called counts as well.
    pub async fn find_text(&self, viewer: &Viewer, text: &str, most: usize) -> Result<Passages> {
        let audiences = viewer.audiences();
        let folded = Folded::new(text).text;
        let mut words: Vec<&str> = Vec::new();
        for word in folded.split(' ').filter(|word| word.chars().count() > 2) {
            if !words.contains(&word) && words.len() < MOST_WORDS {
                words.push(word);
            }
        }
        if words.is_empty() {
            return Err(FilesError::BadRequest("The search text needs at least three letters or numbers".into()));
        }
        let (all, unread): (i64, i64) = sqlx::query_as(
            "select count(*) filter (where t.version > 0),
                    count(*) filter (where coalesce(t.version, 0) = 0 and coalesce(t.tries, 0) < $2)
             from items i left join texts t on t.source = i.blob
             where i.audience = any($1) and i.trashed_at is null and i.kind in ('photo', 'file', 'enclosed')",
        )
        .bind(audiences)
        .bind(TRIES)
        .fetch_one(&self.0.pool)
        .await?;

        // How much each word says about a file, and about a part of it.
        let mut files: HashMap<Vec<u8>, Vec<f32>> = HashMap::new();
        let mut parts: HashMap<Part, Vec<f32>> = HashMap::new();
        let names: Vec<(Vec<u8>, String)> = sqlx::query_as(
            "select i.blob, concat_ws(' ', i.name, e.about) from items i left join enclosed e on e.item = i.id
             where i.audience = any($1) and i.trashed_at is null and i.kind in ('photo', 'video', 'file', 'enclosed')
               and exists (select from unnest($2::text[]) word
                           where strpos(lower(i.name), word) > 0 or strpos(lower(e.about), word) > 0)",
        )
        .bind(audiences)
        .bind(
            text.split(|c: char| !c.is_alphanumeric())
                .filter(|w| w.chars().count() > 2)
                .map(str::to_lowercase)
                .collect::<Vec<_>>(),
        )
        .fetch_all(&self.0.pool)
        .await?;
        let names: Vec<(Vec<u8>, String)> =
            names.into_iter().map(|(source, name)| (source, Folded::new(&name).text)).collect();
        for (n, word) in words.iter().enumerate() {
            let found: Vec<(Vec<u8>, i32, bool)> = sqlx::query_as(
                "select p.source, p.part, starts_with(p.folded, $2) or strpos(p.folded, ' ' || $2) > 0 from text_parts p
                 where p.grams @> $3 and strpos(p.folded, $2) > 0
                   and exists (select from items i where i.blob = p.source and i.audience = any($1)
                               and i.trashed_at is null)
                 limit $4",
            )
            .bind(audiences)
            .bind(word)
            .bind(grams(word))
            .bind(MOST_PARTS)
            .fetch_all(&self.0.pool)
            .await?;
            let named: Vec<&Vec<u8>> = names.iter().filter(|(_, name)| name.contains(word)).map(|(it, _)| it).collect();
            // A word that is everywhere says little.
            let worth = (1. + all.max(1) as f32 / (found.len() + named.len()).max(1) as f32).ln();
            for (source, part, begins) in found {
                let worth = if begins { worth } else { 0.7 * worth };
                parts.entry((source.clone(), part)).or_insert_with(|| vec![0.; words.len()])[n] = worth;
                let whole = &mut files.entry(source).or_insert_with(|| vec![0.; words.len()])[n];
                *whole = whole.max(worth);
            }
            for source in named {
                let whole = &mut files.entry(source.clone()).or_insert_with(|| vec![0.; words.len()])[n];
                *whole = whole.max(worth);
            }
        }
        let score = |worth: &[f32]| worth.iter().sum::<f32>();
        let mut best: HashMap<&[u8], (i32, f32)> = HashMap::new();
        for ((source, part), worth) in &parts {
            let score = score(worth);
            let place = best.entry(source).or_insert((*part, score));
            if (score, -part) > (place.1, -place.0) {
                *place = (*part, score);
            }
        }
        let mut order: Vec<(&[u8], i32, f32)> = files
            .iter()
            .map(|(source, worth)| {
                let (part, here) = best.get(source.as_slice()).copied().unwrap_or_default();
                (source.as_slice(), part, here + 0.5 * score(worth))
            })
            .collect();
        order.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(b.0)));
        let more = order.len().saturating_sub(most);
        order.truncate(most);

        let mut passages = Vec::new();
        for (source, part, _) in order {
            let item: Option<Item> = sqlx::query_as(items!(
                "where i.blob = $1 and i.audience = any($2) and i.trashed_at is null and i.kind <> 'part'
                 order by i.added_at desc limit 1"
            ))
            .bind(source)
            .bind(audiences)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some(item) = item else { continue };
            type Row = (i32, i32, Option<String>, bool, String);
            let row: Option<Row> = sqlx::query_as(
                "select page, (select max(page) from text_parts where source = $1), name, seen, text
                 from text_parts where source = $1 and part = $2",
            )
            .bind(source)
            .bind(part)
            .fetch_optional(&self.0.pool)
            .await?;
            // A video, or something else without words, that is called so.
            let (page, pages, name, seen, text) = row.unwrap_or((1, 1, None, false, String::new()));
            let worth = files.get(source).into_iter().flatten();
            passages.push(Passage {
                file: item.show(viewer),
                page: page as u32,
                pages: pages as u32,
                name,
                text: around(&text, &words),
                seen,
                words: words.iter().zip(worth).filter(|(_, worth)| **worth > 0.).map(|(it, _)| (*it).into()).collect(),
            });
        }
        Ok(Passages { passages, more, unread: unread as u64 })
    }
}

/// Cuts a long text at the ends of lines, or of words.
fn pieces(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while rest.len() > PART {
        let most = &rest[..rest.floor_char_boundary(PART)];
        let end = most.rfind('\n').or_else(|| most.rfind(' ')).map_or(most.len(), |at| at + 1);
        let (piece, after) = rest.split_at(end);
        pieces.push(piece);
        rest = after;
    }
    pieces.push(rest);
    pieces
}

/// The lines around the place where most of the words are.
fn around(text: &str, words: &[&str]) -> String {
    if text.len() <= 2 * AROUND {
        return text.trim().into();
    }
    let folded = Folded::new(text);
    let mut hits: Vec<(usize, usize)> = Vec::new();
    for (n, word) in words.iter().enumerate() {
        hits.extend(folded.text.match_indices(word).map(|(at, _)| (folded.original(at), n)));
    }
    hits.sort_unstable();
    let within = |from: usize| {
        let near = hits.iter().filter(|(at, _)| (from..from + AROUND).contains(at));
        near.map(|(_, n)| n).collect::<std::collections::HashSet<_>>().len()
    };
    let start = hits.iter().map(|(at, _)| *at).rev().max_by_key(|at| within(*at)).unwrap_or_default();
    let from = text.ceil_char_boundary(start.saturating_sub(AROUND));
    let to = text.floor_char_boundary((start + 2 * AROUND).min(text.len()));
    // Whole lines, unless they are very long.
    let from = text[from..start].find('\n').map_or(from, |at| from + at + 1);
    let to = text[start..to].rfind('\n').filter(|at| *at > AROUND / 2).map_or(to, |at| start + at);
    let (before, after) = (if from > 0 { "… " } else { "" }, if to < text.len() { " …" } else { "" });
    format!("{before}{}{after}", text[from..to].trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_cut_between_words() {
        let text = "ærlig talt ".repeat(2_000);
        let all = pieces(&text);
        assert!(all.len() > 3 && all.iter().all(|piece| piece.len() <= PART));
        assert!(all[..all.len() - 1].iter().all(|piece| piece.ends_with(' ')));
        assert_eq!(all.concat(), text);
    }

    #[test]
    fn shows_where_most_words_are() {
        let filler = "Noe helt annet om garanti.\n".repeat(60);
        let text = format!("{filler}Oppvaskmaskinen har fem års garanti.\n{filler}");
        let shown = around(&text, &["oppvask", "garanti"]);
        assert!(shown.contains("Oppvaskmaskinen har fem"), "{shown}");
        assert!(shown.starts_with("… Noe") && shown.ends_with('…') && shown.len() < 4 * AROUND, "{shown}");
        assert_eq!(around("Kort", &["garanti"]), "Kort");
    }
}
