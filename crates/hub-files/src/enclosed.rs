//! What is in documents: the pictures, charts and files in them. Each can be found by what it shows and what the document
//! says about it, looked at, and kept on its own.
//!
//! They are items of the kind `enclosed` within the item of the document, and come out in the background. Nobody changes
//! them other than by changing the document.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use futures::{StreamExt, TryStreamExt};
use hub_blobs::BlobId;
use hub_protocol::{File, Within};
use hub_reader::{Contents, ReadError};
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::Deserialize;
use tokio::runtime::Handle;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, add_blob, blob_id, clean_file_name, items},
};

/// Anything larger is no document that people read.
const LARGEST: i64 = 100 << 20;
const TRIES: i32 = 3;
/// A picture in a presentation in a mail in a mail. Below that is only somebody who wants to keep the hub busy.
const DEEPEST: i64 = 4;

/// What the database knows about where something is.
#[derive(Clone, Deserialize)]
pub(crate) struct Place {
    document: Uuid,
    name: String,
    mime: String,
    file: Uuid,
    folder: Option<Uuid>,
    pages: Vec<u32>,
    under: Option<String>,
    about: String,
}

impl From<Place> for Within {
    fn from(place: Place) -> Self {
        Self {
            place: hub_reader::place(&place.name, &place.mime, &place.pages, place.under.as_deref()),
            document: place.document,
            name: place.name,
            file: place.file,
            folder: place.folder,
            pages: place.pages,
            about: place.about,
        }
    }
}

#[derive(sqlx::FromRow)]
struct Job {
    id: Uuid,
    audience: Uuid,
    name: String,
    mime: String,
    blob: Vec<u8>,
    len: i64,
}

impl Files {
    /// Takes everything out of the documents nobody has looked into yet, the newest first.
    pub(crate) async fn take_documents_apart(&self) -> Result<()> {
        loop {
            let job: Option<Job> = sqlx::query_as(
                "select i.id, i.audience, i.name, i.mime, i.blob, b.len
                 from items i join blobs b on b.id = i.blob left join taken_apart t on t.item = i.id
                 where i.kind in ('file', 'enclosed') and i.trashed_at is null and i.mime not like 'image/%'
                   and (t.item is null or t.version < $1 and t.tries < $2)
                 order by coalesce(t.tries, 0), i.added_at desc limit 1",
            )
            .bind(hub_reader::TAKEN_WITH)
            .bind(TRIES)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some(job) = job else { return Ok(()) };
            let start = Instant::now();
            // Counted before trying, so that a file that crashes the hub is not tried forever.
            sqlx::query(
                "insert into taken_apart (item, tries) select id, 1 from items where id = $1
                 on conflict (item) do update set tries = taken_apart.tries + 1",
            )
            .bind(job.id)
            .execute(&self.0.pool)
            .await?;
            let contents = match self.open_up(&job).await {
                Ok(contents) => contents,
                // Trying again will not help.
                Err(FilesError::Reading(ReadError::Unknown | ReadError::Damaged)) => nothing(),
                Err(error) => {
                    tracing::warn!("Taking a document apart failed: {error}");
                    continue;
                }
            };
            if self.keep_enclosed(&job, contents).await? {
                self.0.new_pictures.notify_one();
                // The computer has more to do than this, and stays cool.
                tokio::time::sleep(start.elapsed().min(Duration::from_secs(20))).await;
            }
        }
    }

    async fn open_up(&self, job: &Job) -> Result<Contents<BlobId>> {
        if !hub_reader::can_enclose(&job.name, &job.mime) || job.len > LARGEST {
            return Ok(nothing());
        }
        let depth: i64 = sqlx::query_scalar(
            "with recursive up as (
                 select parent, kind from items where id = $1
                 union all select i.parent, i.kind from items i join up on up.parent = i.id where up.kind = 'enclosed'
             ) select count(*) from up where kind = 'enclosed'",
        )
        .bind(job.id)
        .fetch_one(&self.0.pool)
        .await?;
        if depth >= DEEPEST {
            return Ok(nothing());
        }
        let content = self.0.store.read(&blob_id(&job.blob)?, &self.key(job.audience).await?, 0..u64::MAX).await?;
        let content: Vec<u8> = content.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
        let (files, runtime, audience) = (self.clone(), Handle::current(), job.audience);
        let keep = move |content: Vec<u8>| runtime.block_on(files.keep_content(audience, content));
        let (name, mime) = (job.name.clone(), job.mime.clone());
        tokio::task::spawn_blocking(move || hub_reader::enclosed(&name, &mime, &content, keep)).await?
    }

    /// Stores something for a day, or until something refers to it. Returns the fingerprint of the content.
    async fn keep_content(&self, audience: Uuid, bytes: Vec<u8>) -> Result<BlobId> {
        let content = BlobId::of(&bytes);
        let known =
            sqlx::query("update blobs set keep_until = now() + interval '1 day' where audience = $1 and content = $2")
                .bind(audience)
                .bind(content.as_bytes())
                .execute(&self.0.pool)
                .await?;
        if known.rows_affected() == 0 {
            let bytes = futures::stream::iter([Ok(bytes.into())]).boxed();
            let stored = self.0.store.put(&self.key(audience).await?, bytes).await?;
            let mut tx = self.0.pool.begin().await?;
            let added = add_blob(&mut tx, audience, &stored).await?;
            sqlx::query("update blobs set keep_until = now() + interval '1 day' where id = $1")
                .bind(added.as_bytes())
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            if added != stored.id {
                self.0.store.delete(&stored.id).await?;
            }
        }
        Ok(content)
    }

    /// Writes down what is in a document now. What was in there before keeps its id. Returns whether there is anything.
    async fn keep_enclosed(&self, job: &Job, contents: Contents<BlobId>) -> Result<bool> {
        let mut tx = self.0.pool.begin().await?;
        // Somebody may have changed, moved or deleted it meanwhile.
        let document: Option<(Uuid, SqlTimestamp)> = sqlx::query_as(
            "select uploaded_by, taken_at from items where id = $1 and blob = $2 and trashed_at is null for update",
        )
        .bind(job.id)
        .bind(&job.blob)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((uploaded_by, taken_at)) = document else { return Ok(false) };
        let before: Vec<(Vec<u8>, Uuid)> = sqlx::query_as(
            "select b.content, i.id from items i join blobs b on b.id = i.blob
             where i.parent = $1 and i.kind = 'enclosed'",
        )
        .bind(job.id)
        .fetch_all(&mut *tx)
        .await?;
        let mut before: HashMap<Vec<u8>, Uuid> = before.into_iter().collect();
        let any = !contents.all.is_empty();
        for (nr, one) in (1_i32..).zip(contents.all) {
            let content = one.content.as_bytes().as_slice();
            let id = before.remove(content);
            let is_new = id.is_none();
            let id = id.unwrap_or_else(Uuid::now_v7);
            let name = clean_file_name(&one.name).unwrap_or_else(|_| format!("Attachment {nr}"));
            sqlx::query(
                "insert into items (id, audience, parent, kind, name, mime, blob, width, height, uploaded_by, taken_at)
                 select $1, $2, $3, 'enclosed', $4, $5, id, $7, $8, $9, $10 from blobs where audience = $2 and content = $6
                 on conflict (id) do update set name = excluded.name, mime = excluded.mime",
            )
            .bind(id)
            .bind(job.audience)
            .bind(job.id)
            .bind(name)
            .bind(&one.mime)
            .bind(content)
            .bind(one.size.map(|size| size.0 as i32))
            .bind(one.size.map(|size| size.1 as i32))
            .bind(uploaded_by)
            .bind(taken_at)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "insert into enclosed (item, nr, pages, under, about, words) values ($1, $2, $3, $4, $5, $6)
                 on conflict (item) do update set nr = excluded.nr, pages = excluded.pages, under = excluded.under,
                     about = excluded.about, words = excluded.words",
            )
            .bind(id)
            .bind(nr)
            .bind(one.pages.iter().map(|page| *page as i32).collect::<Vec<_>>())
            .bind(one.under)
            .bind(one.about)
            .bind(one.words)
            .execute(&mut *tx)
            .await?;
            if is_new && (one.mime.starts_with("image/") || one.mime.starts_with("video/")) {
                sqlx::query(
                    "insert into preview_jobs (blob) select id from blobs b where audience = $1 and content = $2
                         and not exists (select from previews where source = b.id) on conflict do nothing",
                )
                .bind(job.audience)
                .bind(content)
                .execute(&mut *tx)
                .await?;
            }
            // Now something refers to it.
            sqlx::query("update blobs set keep_until = now() where audience = $1 and content = $2")
                .bind(job.audience)
                .bind(content)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("delete from items where id = any($1)")
            .bind(before.into_values().collect::<Vec<_>>())
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "select comes_from_outside(array[$1]) where exists (select from blobs where id = $2 and outside)",
        )
        .bind(job.id)
        .bind(&job.blob)
        .execute(&mut *tx)
        .await?;
        sqlx::query("update taken_apart set version = $2, tries = 0 where item = $1")
            .bind(job.id)
            .bind(hub_reader::TAKEN_WITH)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(any)
    }

    /// What is in a document, in its order.
    pub(crate) async fn enclosed_in(&self, viewer: &Viewer, document: Uuid) -> Result<Vec<File>> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "join enclosed e on e.item = i.id where i.parent = $1 and i.audience = any($2) order by e.nr"
        ))
        .bind(document)
        .bind(viewer.audiences())
        .fetch_all(&self.0.pool)
        .await?;
        Ok(items.into_iter().map(|item| item.show(viewer)).collect())
    }

    /// Something people may change. What is in a document only changes with the document.
    pub(crate) async fn own_item(&self, viewer: &Viewer, id: Uuid) -> Result<Item> {
        let item = self.item(viewer, id).await?;
        if item.kind == "enclosed" {
            return Err(FilesError::BadRequest("It is a part of a document. Make a copy of it first".into()));
        }
        Ok(item)
    }
}

/// What to call something that is not in its document any more.
pub(crate) fn name_outside(item: &Item) -> String {
    let Some(place) = item.within.as_ref().filter(|_| item.name.starts_with("Picture ")) else {
        return item.name.clone();
    };
    let stem = place.name.rsplit_once('.').map_or(place.name.as_str(), |(stem, _)| stem);
    let end = format!(", {}", item.name.to_lowercase());
    format!("{}{end}", stem[..stem.floor_char_boundary(255 - end.len())].trim_end())
}

fn nothing() -> Contents<BlobId> {
    Contents { all: Vec::new(), is_cut: false }
}
