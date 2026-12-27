use axum::{body::Body, extract::Request, http::StatusCode};
use futures::{StreamExt, TryStreamExt, future::BoxFuture};
use hub_blobs::{BlobId, ByteStream, Candidate, Inventory, Key, Ledger, Store};
use hub_homes::Parcel;
use hub_protocol::{HubKey, chats::Address};
use hub_vault::VaultError;
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender, chats::touch};

/// Where files that go with messages are kept: next to everybody's own files, but sealed with another key.
pub struct Files {
    pub store: Store,
    pub key: Key,
}

impl Messages {
    /// Keeps a sealed file for the members of a chat, or for whoever has an old one. Sending it again changes nothing.
    pub async fn keep_file(&self, me: Sender, chat: Uuid, id: Uuid, sealed: ByteStream) -> Result<()> {
        let mut keeper = None;
        let is_old = self.has_old_chat(me, chat).await?;
        if !is_old {
            self.require_member(me, chat).await?;
            keeper = self.keeper(chat).await?;
        }
        let Files { store, key } = &self.0.files;
        let stored = store.put(key, sealed).await?;
        let kept = sqlx::query(
            "insert into files (id, chat, account, blob, size, home, is_told) values ($1, $2, $3, $4, $5, $6, $7)
             on conflict do nothing",
        )
        .bind(id)
        .bind(chat)
        .bind(me.address.account)
        .bind(stored.id.as_bytes().as_slice())
        .bind(stored.len as i64)
        .bind(&self.0.key.0[..])
        .bind(keeper.is_none())
        .execute(&self.0.pool)
        .await?;
        if kept.rows_affected() == 0 && !self.is_used(&stored.id).await? {
            store.delete(&stored.id).await?;
        }
        // Other homes begin to fetch it before the message arrives. If the keeper is away, the message waits as well.
        if keeper.is_some() {
            self.catch_up_soon(chat);
        } else if !is_old {
            touch(&mut *self.0.pool.acquire().await?, chat).await?;
            self.tell_chat(chat).await?;
        }
        if !is_old {
            self.note_sent(me, chat, Parcel::Attachment);
        }
        Ok(())
    }

    /// A sealed file and its size, for everybody who has something from this chat. Only those who got the message have
    /// the key.
    pub async fn file(&self, me: Sender, chat: Uuid, id: Uuid) -> Result<(u64, ByteStream)> {
        let may: bool = sqlx::query_scalar(
            "select exists (select from members where (chat, home, account) = ($1, $3, $2))
                 or exists (select from archive where chat = $1 and account = $2)",
        )
        .bind(chat)
        .bind(me.address.account)
        .bind(&me.address.home.0[..])
        .fetch_one(&self.0.pool)
        .await?;
        if !self.locked(me.address, Some(chat)).await?.is_empty() {
            return Err(VaultError::NeedsPermission.into());
        }
        if may || self.has_old_chat(me, chat).await? {
            self.open_file(chat, id).await
        } else {
            Err(MessagesError::NotFound)
        }
    }

    /// The same without asking who wants it. A file that is still on its way here comes straight from where it is.
    pub(crate) async fn open_file(&self, chat: Uuid, id: Uuid) -> Result<(u64, ByteStream)> {
        let found: Option<(Option<Vec<u8>>, i64, Option<Vec<u8>>)> =
            sqlx::query_as("select blob, size, home from files where id = $1 and chat = $2")
                .bind(id)
                .bind(chat)
                .fetch_optional(&self.0.pool)
                .await?;
        let (blob, size, home) = found.ok_or(MessagesError::NotFound)?;
        let Some(blob) = blob else {
            let source = self.source(chat, home).await?;
            return Ok((size as u64, self.ask_for_file(source, chat, id, size as u64).await?));
        };
        let Files { store, key } = &self.0.files;
        let size = size as u64;
        Ok((size, store.read(&blob_id(&blob)?, key, 0..size).await?.boxed()))
    }

    async fn ask_for_file(&self, home: Uuid, chat: Uuid, id: Uuid, size: u64) -> Result<ByteStream> {
        let request = Request::get(format!("/chats/{chat}/files/{id}")).body(Body::empty());
        let answer = self.0.homes.ask(home, request.map_err(|_| MessagesError::NotFound)?).await?;
        match answer.status() {
            status if status.is_success() => {}
            StatusCode::NOT_FOUND => return Err(MessagesError::NotFound),
            _ => return Err(MessagesError::Away),
        }
        // Whoever wrote the note may have been wrong about the size, or worse.
        let body = Body::new(http_body_util::Limited::new(answer.into_body(), size as usize));
        Ok(body.into_data_stream().map_err(|error| std::io::Error::other(error).into()).boxed())
    }

    /// Brings a file here for good.
    pub(crate) async fn fetch_file(&self, home: Uuid, chat: Uuid, id: Uuid) -> Result<()> {
        let size: Option<i64> =
            sqlx::query_scalar("select size from files where id = $1 and chat = $2 and blob is null")
                .bind(id)
                .bind(chat)
                .fetch_optional(&self.0.pool)
                .await?;
        let Some(size) = size else { return Ok(()) };
        let sealed = self.ask_for_file(home, chat, id, size as u64).await?;
        let Files { store, key } = &self.0.files;
        let stored = store.put(key, sealed).await?;
        let is_whole = stored.len == size as u64;
        if is_whole {
            sqlx::query("update files set blob = $3 where id = $1 and chat = $2 and blob is null")
                .bind(id)
                .bind(chat)
                .bind(stored.id.as_bytes().as_slice())
                .execute(&self.0.pool)
                .await?;
        }
        // It may have been taken back meanwhile.
        if !self.is_used(&stored.id).await? {
            store.delete(&stored.id).await?;
        }
        if is_whole { Ok(()) } else { Err(MessagesError::Away) }
    }

    pub(crate) async fn forget_file(&self, chat: Uuid, id: Uuid) -> Result<()> {
        sqlx::query("delete from files where id = $1 and chat = $2 and blob is null")
            .bind(id)
            .bind(chat)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }

    /// Deletes a file for everybody. Only whoever sent it can.
    pub async fn take_back_file(&self, me: Sender, chat: Uuid, id: Uuid) -> Result<()> {
        self.take_back(chat, id, me.address).await
    }

    /// Deletes it here, and tells the hubs that have it from this one.
    pub(crate) async fn take_back(&self, chat: Uuid, id: Uuid, by: Address) -> Result<()> {
        let blob: Option<Option<Vec<u8>>> = sqlx::query_scalar(
            "delete from files where (id, chat, account) = ($1, $2, $3) and coalesce(home, $4) = $4 returning blob",
        )
        .bind(id)
        .bind(chat)
        .bind(by.account)
        .bind(&by.home.0[..])
        .fetch_optional(&self.0.pool)
        .await?;
        let blob = blob.ok_or(MessagesError::NotFound)?;
        if let Some(blob) = blob {
            let blob = blob_id(&blob)?;
            if !self.is_used(&blob).await? {
                self.0.files.store.delete(&blob).await?;
            }
        }
        let homes: Vec<Uuid> = match self.keeper(chat).await {
            // Of a chat brought along from another app, which nobody else has.
            Err(MessagesError::NotFound) => Vec::new(),
            Err(error) => return Err(error),
            Ok(Some(_)) if !self.lives_here(by) => Vec::new(),
            Ok(Some(keeper)) => vec![keeper],
            Ok(None) => {
                let members = self.members(chat).await?;
                let concerns = |key: HubKey| key != by.home && members.iter().any(|who| who.home == key);
                self.0.homes.connected().into_iter().filter(|home| concerns(home.key)).map(|home| home.id).collect()
            }
        };
        for home in homes {
            // It has to happen, whenever they are back.
            self.0.homes.post_later(home, &format!("/chats/{chat}/files/{id}/taken-back"), &by).await?;
        }
        Ok(())
    }

    /// Deletes all files of a chat but these. Only those from one person, or everybody's.
    pub(crate) async fn drop_files_except(&self, chat: Uuid, from: Option<Uuid>, keep: &[Uuid]) -> Result<()> {
        let blobs: Vec<Option<Vec<u8>>> = sqlx::query_scalar(
            "delete from files where chat = $1 and ($2 is null or account = $2) and id <> all($3) returning blob",
        )
        .bind(chat)
        .bind(from)
        .bind(keep)
        .fetch_all(&self.0.pool)
        .await?;
        for blob in blobs.into_iter().flatten() {
            let blob = blob_id(&blob)?;
            if !self.is_used(&blob).await? {
                self.0.files.store.delete(&blob).await?;
            }
        }
        Ok(())
    }

    async fn is_used(&self, blob: &BlobId) -> Result<bool> {
        let used = sqlx::query_scalar("select exists (select from files where blob = $1)").bind(blob.as_bytes());
        Ok(used.fetch_one(&self.0.pool).await?)
    }

    async fn inventory(&self) -> Result<Inventory> {
        let kept: Vec<(Vec<u8>, i64, i64)> =
            sqlx::query_as("select blob, min(extract(epoch from at))::bigint, max(size) from files where blob is not null group by blob")
                .fetch_all(&self.0.pool)
                .await?;
        let deleted: Vec<Vec<u8>> = sqlx::query_scalar("select id from deleted_blobs").fetch_all(&self.0.pool).await?;
        let blobs = kept.iter().map(|(id, at, _)| Ok(Candidate { id: blob_id(id)?, added: *at as u64 }));
        Ok(Inventory {
            blobs: blobs.collect::<Result<_>>()?,
            bytes: kept.iter().map(|row| row.2 as u64).sum(),
            deleted: deleted.iter().map(|id| blob_id(id)).collect::<Result<_>>()?,
        })
    }
}

impl Ledger for Messages {
    fn inventory(&self) -> BoxFuture<'_, std::result::Result<Inventory, Box<dyn std::error::Error + Send + Sync>>> {
        Box::pin(async { Ok(Self::inventory(self).await?) })
    }
}

fn blob_id(bytes: &[u8]) -> Result<BlobId> {
    bytes.try_into().map(BlobId::from_bytes).map_err(|_| MessagesError::NotFound)
}
