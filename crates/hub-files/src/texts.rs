//! What is written in documents, scans and photos: read in the background, and found by whoever may see the file.
//!
//! Reading a picture takes seconds even on a fast computer, so it happens once, a file at a time, with breaks. Until
//! then, whoever asks for a file has it read right away.

use std::{
    io::Cursor,
    time::{Duration, Instant},
};

use futures::TryStreamExt;
use hub_home::Entry;
use hub_protocol::File;
use hub_reader::{Glance, Page, ReadError, Reading, Source};
use hub_search::{Folded, grams};
use hub_vision::Words;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{Files, FilesError, Loose, Result, Viewer, items::blob_id};

/// Anything larger is no document that people read.
const LARGEST: i64 = 100 << 20;
pub(crate) const TRIES: i32 = 3;
/// Characters that say what a file is about that can't be read, or is too large for that.
const OVERVIEW: usize = 20_000;
/// Characters in a part.
const PART: usize = 6_000;
/// Of one word, as many parts are looked at.
const MOST_PARTS: i64 = 5_000;

/// Whether the hub can get words out of a file like this. Everything else takes a program that was made for it.
pub fn can_read(name: &str, mime: &str, size: u64) -> bool {
    crate::is_sound(mime) || hub_reader::Kind::of(name, mime).is_some() && size <= LARGEST as u64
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

/// The text of something that is not stored among the files.
#[derive(Debug)]
pub struct LooseText {
    pub pages: Vec<TextPage>,
    pub is_cut: bool,
    pub unseen: bool,
}

/// Something to read.
#[derive(sqlx::FromRow)]
pub(crate) struct Job {
    pub source: Vec<u8>,
    pub audience: Uuid,
    pub name: String,
    mime: String,
    is_picture: bool,
    is_sound: bool,
    pub len: i64,
    /// What to read instead of a picture: it is large enough and always in a format that can be read.
    preview: Option<Vec<u8>>,
    /// What is written in it, if the document it is in knows.
    words: Option<String>,
}

/// `select` for [`Job`], to be continued with a condition on `b`, `i` and its text `t`.
macro_rules! jobs {
    ($rest:literal) => {
        concat!(
            "select b.id as source, b.audience, i.name, i.mime, i.is_picture, i.is_sound, b.len, p.blob as preview, i.words
             from blobs b
             join lateral (
                 select i.name, i.mime, i.kind, e.words,
                        i.kind = 'photo' or i.kind = 'enclosed' and i.mime like 'image/%' as is_picture,
                        i.kind = 'video' or i.mime like any(array['audio/%', 'video/%', 'application/ogg']) as is_sound
                 from items i left join enclosed e on e.item = i.id
                 where i.blob = b.id and i.kind in ('photo', 'video', 'file', 'enclosed')
                 order by e.words is null, i.added_at desc limit 1
             ) i on true
             left join previews p on p.source = b.id and p.size = 'large'
             left join texts t on t.source = b.id ",
            $rest
        )
    };
}

pub(crate) use jobs;

/// Where folded words begin in the text of all pages.
fn first_page(pages: &[TextPage], wanted: &str) -> Option<u32> {
    let mut all = String::new();
    let mut begins = Vec::new();
    for page in pages {
        begins.push((all.len(), page.page));
        all += Folded::new(&page.text).text.trim();
        all.push(' ');
    }
    let at = all.find(wanted.trim())?;
    begins.iter().rev().find(|(begin, _)| *begin <= at).map(|(_, page)| *page)
}

impl Files {
    // Reading

    /// Reads everything that nobody has read yet: documents first, then photos, the newest of each first.
    pub(crate) async fn read_texts(&self) -> Result<()> {
        // Only in memory while there is something to look at.
        let words = OnceCell::new();
        loop {
            let job: Option<Job> = sqlx::query_as(jobs!(
                "where (t.source is null or t.tries < $1 and (t.version < $2 or t.unseen and $3))
                   and not i.is_sound and (not i.is_picture or i.words is not null or p.blob is not null and $3)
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

    pub(crate) async fn read_text_of(&self, job: &Job, words: &OnceCell<Words>) -> Result<()> {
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
            Err(error) if error.is_without_model() => {
                let again = sqlx::query("update texts set tries = tries - 1 where source = $1").bind(&job.source);
                again.execute(&self.0.pool).await?;
                return Err(error);
            }
            Err(error) => {
                if !error.is_missing() {
                    tracing::warn!("Reading a file failed: {error}");
                }
                return Ok(());
            }
        };
        let has_text = reading.pages.iter().any(|page| !page.text.trim().is_empty());
        self.save_text(&job.source, reading).await?;
        if has_text {
            let what = if job.is_sound { "Transcribed recordings" } else { "Read the text in files" };
            let said = Entry::hub("texts", what).because("To find them by what they say");
            self.say(job.audience, said.counting(1, "file", "files")).await?;
        }
        Ok(())
    }

    async fn read_job(&self, job: &Job, words: &OnceCell<Words>) -> Result<Reading> {
        if let Some(words) = &job.words {
            let page = Page { name: None, text: words.clone(), seen: false };
            return Ok(Reading { pages: vec![page], ..Reading::default() });
        }
        if job.is_sound {
            return self.listen_to_job(job).await;
        }
        let (blob, name, mime) = match (&job.preview, job.is_picture) {
            (Some(preview), true) => (preview, String::new(), "image/jpeg".to_owned()),
            _ => (&job.source, job.name.clone(), job.mime.clone()),
        };
        if hub_reader::Kind::of(&name, &mime).is_none() || job.len > LARGEST {
            let reader = self.reader_of(&job.source, job.audience, job.len).await?;
            return Ok(overview(glance_at(name, mime, reader).await?));
        }
        let content = self.0.store.read(&blob_id(blob)?, &self.key(job.audience).await?, 0..u64::MAX).await?;
        let content: Vec<u8> = content.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
        self.read_content(name, mime, content, words).await
    }

    async fn read_content(
        &self,
        name: String,
        mime: String,
        content: impl AsRef<[u8]> + Send + 'static,
        words: &OnceCell<Words>,
    ) -> Result<Reading> {
        let read = move |words: Option<Words>| {
            let reading = hub_reader::read(&name, &mime, content.as_ref(), words.as_ref());
            (reading, name, mime, content)
        };
        // Most documents need no eyes, and those cost memory.
        let (reading, name, mime, content) = tokio::task::spawn_blocking(move || read(None)).await?;
        let reading = reading?;
        let Some(folder) = self.0.eyes.reading_folder.as_ref().filter(|_| reading.unseen) else { return Ok(reading) };
        let words = words.get_or_try_init(|| Words::open(folder)).await?.clone();
        let read = move || hub_reader::read(&name, &mime, content.as_ref(), Some(&words));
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
        // The file may have been deleted meanwhile. If somebody else has read it at the same time, this waits for them.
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
        sqlx::query("delete from text_parts where source = $1").bind(source).execute(&mut *tx).await?;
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
                match job.ok_or(FilesError::NotFound)? {
                    job if job.is_sound => self.listen_now(job).await?,
                    job => self.read_text_of(&job, &OnceCell::new()).await?,
                }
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

    /// The first page of a file on which these words stand, however they are written. They can go on on the next page.
    pub async fn page_that_says(&self, viewer: &Viewer, id: Uuid, words: &str) -> Result<Option<u32>> {
        let wanted = Folded::new(words).text;
        if wanted.trim().is_empty() {
            return Ok(None);
        }
        let pages = self.text_of(viewer, id).await?.pages;
        Ok(first_page(&pages, &wanted))
    }

    /// Everything that is written in something that is not stored among the files, such as what came with an email.
    pub async fn text_of_loose(&self, loose: &Loose) -> Result<LooseText> {
        let heard = self.listen_to_loose(&loose.name, &loose.mime, loose.content.clone()).await?;
        let reading = match hub_reader::Kind::of(&loose.name, &loose.mime) {
            _ if let Some(heard) = heard => heard,
            Some(_) if loose.content.len() as i64 <= LARGEST => {
                let (name, mime, content) = (loose.name.clone(), loose.mime.clone(), loose.content.clone());
                match self.read_content(name, mime, content, &OnceCell::new()).await {
                    Err(FilesError::Reading(ReadError::Unknown | ReadError::Damaged)) => Reading::default(),
                    reading => reading?,
                }
            }
            _ => overview(self.glance_at_loose(loose).await?),
        };
        let pages = (1..).zip(reading.pages).map(|(number, page)| TextPage {
            page: number,
            name: page.name,
            text: page.text,
            seen: page.seen,
        });
        Ok(LooseText { pages: pages.collect(), is_cut: reading.is_cut, unseen: reading.unseen })
    }

    /// What a file is about, from a small part of it. Also of what is huge, or of a kind that has no text.
    pub async fn glance(&self, viewer: &Viewer, id: Uuid) -> Result<Glance> {
        let item = self.item(viewer, id).await?;
        let (Some(blob), Some(len)) = (&item.blob, item.len) else { return Err(FilesError::NotFound) };
        let reader = self.reader_of(blob, item.audience, len).await?;
        glance_at(item.name, item.mime, reader).await
    }

    /// The same for something that is not stored among the files.
    pub async fn glance_at_loose(&self, loose: &Loose) -> Result<Glance> {
        glance_at(loose.name.clone(), loose.mime.clone(), Cursor::new(loose.content.clone())).await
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

    /// How many files of these audiences nobody has read yet.
    pub async fn count_unread(&self, viewer: &Viewer) -> Result<u64> {
        let count: i64 = sqlx::query_scalar(
            "select count(*) from items i left join texts t on t.source = i.blob
             where i.audience = any($1) and i.trashed_at is null
               and (i.kind in ('photo', 'file', 'enclosed') or i.kind = 'video' and $3)
               and coalesce(t.version, 0) = 0 and coalesce(t.tries, 0) < $2",
        )
        .bind(viewer.audiences())
        .bind(TRIES)
        .bind(self.0.ears.folder.is_some())
        .fetch_one(&self.0.pool)
        .await?;
        Ok(count as u64)
    }
}

/// Files come from anywhere, so whatever crashes on one just knows nothing about it.
async fn glance_at(name: String, mime: String, source: impl Source + 'static) -> Result<Glance> {
    match tokio::task::spawn_blocking(move || hub_reader::glance(&name, &mime, source)).await {
        Ok(glance) => Ok(glance.map_err(hub_blobs::Error::Io)?),
        Err(crashed) => {
            tracing::warn!("Looking at a part of a file failed: {crashed}");
            Ok(Glance { kind: "Damaged file".into(), ..Glance::default() })
        }
    }
}

/// What a file is about, in place of what is written in it. It can be found by the names of its columns, or by what is
/// in an archive.
fn overview(glance: Glance) -> Reading {
    if !glance.is_known() {
        return Reading::default();
    }
    let page = Page { name: None, text: glance.show(OVERVIEW), seen: false };
    Reading { pages: vec![page], is_cut: true, ..Reading::default() }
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
    fn words_are_found_on_their_page() {
        let page = |page, text: &str| TextPage { page, name: None, text: text.to_owned(), seen: false };
        let pages = [page(1, "Contents"), page(2, "The roof was\nchanged in 2015 and"), page(3, "the drain in 2019.")];
        let found = |words| first_page(&pages, &Folded::new(words).text);
        assert_eq!(found("the roof  was changed"), Some(2));
        assert_eq!(found("changed in 2015 and the drain"), Some(2));
        assert_eq!(found("drain in 2019"), Some(3));
        assert_eq!(found("the cellar"), None);
    }
}
