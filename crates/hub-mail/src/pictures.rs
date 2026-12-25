//! The pages of mails, and the pictures in them. The hub gets those when a mail comes in, long before anybody opens it. So
//! whoever sent it only learns that a hub took it, and not whether, when or where somebody reads it.
//!
//! What is here can be thrown away at any time. See [`crate::page`] for what a page may have in it at all.

use std::time::Duration;

use futures::StreamExt;
use hub_internet::reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use hub_protocol::mail::{Did, MailPage};
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result, content, earlier,
    history::By,
    journal::Gets,
    page::{Page, Picture},
    store::Store,
};

/// The largest picture that is worth waiting for, in bytes and in pixels.
const MOST: usize = 12_000_000;
const MOST_PIXELS: u64 = 40_000_000;
/// What nobody would see. Such pictures count who opens a mail.
const TINY: u32 = 3;
const PATIENCE: Duration = Duration::from_secs(20);
const TOGETHER: usize = 6;
/// How much room the pictures of one person may take, in bytes.
const ROOM: i64 = 200_000_000;
const DAYS: i32 = 60;

/// Whether the hub may get pictures for the page `p` of the mail `m` in the mailbox `b`. Spam never learns anything.
const LOADS: &str = "(p.shows_pictures or b.loads_pictures and not exists (
                         select from copies c join folders f on f.id = c.folder where c.mail = m.id and f.role = 'spam'))";

#[derive(FromRow)]
struct PageRow {
    html: String,
    pictures: Json<Vec<Picture>>,
    trackers: Vec<String>,
    loads: bool,
    /// Whether the hub has all of its pictures, or knows that there is nothing to see.
    has_all: bool,
}

/// Puts a page aside. `is_new` has the hub look for its pictures soon.
pub async fn keep_page(tx: &mut PgConnection, mail: Uuid, page: &Page, is_new: bool) -> Result<()> {
    sqlx::query(
        "insert into pages (mail, html, pictures, trackers, is_new) values ($1, $2, $3, $4, $5) on conflict do nothing",
    )
    .bind(mail)
    .bind(&page.html)
    .bind(Json(&page.pictures))
    .bind(&page.trackers)
    .bind(is_new)
    .execute(&mut *tx)
    .await?;
    for (id, content) in &page.own {
        keep_picture(tx, id, Some(content)).await?;
    }
    Ok(())
}

async fn keep_picture(tx: &mut PgConnection, id: &str, content: Option<&[u8]>) -> Result<()> {
    sqlx::query("insert into pictures (id, content, size) values ($1, $2, $3) on conflict do nothing")
        .bind(id)
        .bind(content)
        .bind(content.map_or(0, <[u8]>::len) as i32)
        .execute(tx)
        .await?;
    Ok(())
}

impl Store {
    async fn page(&self, mail: Uuid) -> Result<Option<PageRow>> {
        let query = format!(
            "with used as (update pages set used_at = now() where mail = $1 and used_at < now() - interval '1 day')
             select p.html, p.pictures, p.trackers, {LOADS} as loads, not exists (
                 select from jsonb_array_elements(p.pictures) one
                 where one ? 'from' and not exists (select from pictures where id = one ->> 'id')) as has_all
             from pages p join mails m on m.id = p.mail join mailboxes b on b.id = m.mailbox where p.mail = $1"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mail).fetch_optional(&self.pool).await?)
    }

    /// One of the pictures of a mail, and whether the hub may get it.
    async fn place_of(&self, mail: Uuid, number: u32) -> Result<Option<(Picture, bool)>> {
        let query = format!(
            "select p.pictures -> $2, {LOADS}
             from pages p join mails m on m.id = p.mail join mailboxes b on b.id = m.mailbox
             where p.mail = $1 and p.pictures -> $2 is not null"
        );
        let found: Option<(Json<Picture>, bool)> = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(mail)
            .bind(number as i32)
            .fetch_optional(&self.pool)
            .await?;
        Ok(found.map(|(picture, loads)| (picture.0, loads)))
    }

    /// `Some(None)` if there is nothing to see.
    pub async fn picture(&self, id: &str) -> Result<Option<Option<Vec<u8>>>> {
        Ok(sqlx::query_scalar(
            "with used as (update pictures set used_at = now() where id = $1 and used_at < now() - interval '1 day')
             select content from pictures where id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Nothing means that there is nothing to see.
    pub async fn keep_picture(&self, id: &str, content: Option<&[u8]>) -> Result<()> {
        keep_picture(&mut *self.pool.acquire().await?, id, content).await
    }

    /// The pictures of what came in, which nobody got yet. Nobody asks for them a second time.
    async fn new_pictures(&self) -> Result<Vec<Picture>> {
        let query = format!(
            "with fresh as (update pages set is_new = false where is_new returning mail)
             select distinct on (one ->> 'id') one from fresh
             join pages p using (mail) join mails m on m.id = p.mail join mailboxes b on b.id = m.mailbox,
                 jsonb_array_elements(p.pictures) one
             where {LOADS} and one ? 'from' and not exists (select from pictures where id = one ->> 'id')"
        );
        let found: Vec<Json<Picture>> = sqlx::query_scalar(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?;
        Ok(found.into_iter().map(|picture| picture.0).collect())
    }

    async fn forget_old_pictures(&self) -> Result<()> {
        sqlx::query("delete from pages where used_at < now() - make_interval(days => $1)")
            .bind(DAYS)
            .execute(&self.pool)
            .await?;
        sqlx::query(
            "delete from pictures where id in (
                 select id from (select id, used_at, sum(size) over (order by used_at desc, id) as room from pictures) p
                 where room > $1 or used_at < now() - make_interval(days => $2))",
        )
        .bind(ROOM)
        .bind(DAYS)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

impl Mail {
    /// The mail as its sender designed it.
    pub async fn page(&self, reader: Reader, mail: Uuid) -> Result<MailPage> {
        let store = self.open(reader).await?;
        if !store.mail(mail).await?.has_page {
            return Err(MailError::NotFound);
        }
        let page = match store.page(mail).await? {
            Some(page) => page,
            None => {
                let raw = self.raw(reader, mail).await?;
                let page = tokio::task::spawn_blocking(move || content::page(&raw)).await.ok().flatten();
                let mut tx = store.pool.begin().await?;
                keep_page(&mut tx, mail, &page.ok_or(MailError::NotFound)?, false).await?;
                tx.commit().await?;
                store.page(mail).await?.ok_or(MailError::NotFound)?
            }
        };
        Ok(MailPage {
            pictures: page.pictures.len() as u32,
            reaches_out: page.loads && !page.has_all,
            holds_back: !page.loads && page.pictures.iter().any(|picture| picture.from.is_some()),
            trackers: page.trackers,
            has_earlier: page.html.contains(earlier::MARK),
            html: page.html,
        })
    }

    /// One of its pictures. There is none if somebody has to say first that they want to see it.
    pub async fn picture(&self, reader: Reader, mail: Uuid, number: u32) -> Result<Vec<u8>> {
        let store = self.open(reader).await?;
        // Nobody gets here for a mail that they cannot open.
        store.mail(mail).await?;
        let (picture, loads) = store.place_of(mail, number).await?.ok_or(MailError::NotFound)?;
        if picture.from.is_some() && !loads {
            return Err(MailError::NotFound);
        }
        let content = match store.picture(&picture.id).await? {
            Some(content) => content,
            None => {
                let content = self.get_picture(&store, &picture).await?;
                self.has_got_pictures(reader.user, picture.from.as_deref().into_iter(), Gets::Opened);
                content
            }
        };
        content.ok_or(MailError::NotFound)
    }

    /// Somebody wants to see the pictures of a mail whose mailbox does not load them.
    pub async fn show_pictures(&self, reader: Reader, mail: Uuid) -> Result<()> {
        let store = self.open(reader).await?;
        let thread = store.mail(mail).await?.thread;
        // Whoever sent it would learn that somebody is here, so this is up to the person.
        if reader.is_assistant {
            return Err(MailError::NotFound);
        }
        sqlx::query("update pages set shows_pictures = true where mail = $1").bind(mail).execute(&store.pool).await?;
        store.note(&[thread], &By::from(reader).did(vec![Did::ShowedPictures])).await
    }

    async fn get_picture(&self, store: &Store, picture: &Picture) -> Result<Option<Vec<u8>>> {
        let Some(from) = &picture.from else { return Ok(None) };
        let kinds = HeaderValue::from_static("image/webp,image/png,image/jpeg,image/gif;q=0.9,*/*;q=0.1");
        let get = async {
            let response = self.0.setup.internet.get(from, HeaderMap::from_iter([(ACCEPT, kinds)])).await?;
            match response.status().is_success() {
                true => hub_internet::read(response, MOST).await.map(Some),
                false => Ok(None),
            }
        };
        let content = match tokio::time::timeout(PATIENCE, get).await {
            Ok(Ok(content)) => content,
            // It may be there the next time.
            Ok(Err(_)) | Err(_) => return Ok(None),
        };
        let content = content.filter(|content| {
            hub_media::measure(content).is_some_and(|(width, height)| {
                (width > TINY || height > TINY) && u64::from(width) * u64::from(height) <= MOST_PIXELS
            })
        });
        store.keep_picture(&picture.id, content.as_deref()).await?;
        Ok(content)
    }

    /// Gets the pictures of what came in and draws its files, while nobody waits for them.
    pub(crate) fn get_new_pictures(&self, user: Uuid) {
        let mail = self.clone();
        let get = async move {
            let store = mail.store(user).await?;
            let new = store.new_pictures().await?;
            mail.has_got_pictures(user, new.iter().filter_map(|picture| picture.from.as_deref()), Gets::Ahead);
            let get = |picture: Picture| {
                let (mail, store) = (mail.clone(), store.clone());
                async move { mail.get_picture(&store, &picture).await }
            };
            let mut got = futures::stream::iter(new).map(get).buffer_unordered(TOGETHER);
            while let Some(got) = got.next().await {
                got?;
            }
            mail.get_new_looks(user).await?;
            store.forget_old_pictures().await
        };
        tokio::spawn(async move {
            if let Err(error) = get.await {
                tracing::info!("The pictures of new mail have to wait until somebody opens it: {error}");
            }
        });
    }
}
