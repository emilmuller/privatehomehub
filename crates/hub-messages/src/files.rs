use futures::StreamExt;
use futures::future::BoxFuture;
use hub_blobs::{BlobId, ByteStream, Candidate, Inventory, Key, Ledger, Store};
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender};

/// Where files that go with messages are kept: next to everybody's own files, but sealed with another key.
pub struct Files {
    pub store: Store,
    pub key: Key,
}

impl Messages {
    /// Keeps a sealed file for the members of a chat, or for whoever has an old one. Sending it again changes nothing.
    pub async fn keep_file(&self, me: Sender, chat: Uuid, id: Uuid, sealed: ByteStream) -> Result<()> {
        if !self.has_old_chat(me, chat).await? {
            self.require_member(me, chat).await?;
        }
        let Files { store, key } = &self.0.files;
        let stored = store.put(key, sealed).await?;
        let kept = sqlx::query(
            "insert into files (id, chat, account, blob, size) values ($1, $2, $3, $4, $5) on conflict do nothing",
        )
        .bind(id)
        .bind(chat)
        .bind(me.account)
        .bind(stored.id.as_bytes().as_slice())
        .bind(stored.len as i64)
        .execute(&self.0.pool)
        .await?;
        if kept.rows_affected() == 0 && !self.is_used(&stored.id).await? {
            store.delete(&stored.id).await?;
        }
        Ok(())
    }

    /// A sealed file and its size, for everybody who has something from this chat. Only those who got the message have
    /// the key.
    pub async fn file(&self, me: Sender, chat: Uuid, id: Uuid) -> Result<(u64, ByteStream)> {
        let found: Option<(Vec<u8>, i64)> = sqlx::query_as(
            "select f.blob, f.size from files f where f.id = $1 and f.chat = $2 and (
                 exists (select from members m where m.chat = f.chat and m.account = $3)
                 or exists (select from archive a where a.chat = f.chat and a.account = $3)
                 or exists (select from old_chats o where o.id = f.chat and o.account = $3))",
        )
        .bind(id)
        .bind(chat)
        .bind(me.account)
        .fetch_optional(&self.0.pool)
        .await?;
        let (blob, size) = found.ok_or(MessagesError::NotFound)?;
        let Files { store, key } = &self.0.files;
        let size = size as u64;
        Ok((size, store.read(&blob_id(&blob)?, key, 0..size).await?.boxed()))
    }

    /// Deletes a file for everybody. Only whoever sent it can.
    pub async fn take_back_file(&self, me: Sender, chat: Uuid, id: Uuid) -> Result<()> {
        let blob: Option<Vec<u8>> =
            sqlx::query_scalar("delete from files where id = $1 and chat = $2 and account = $3 returning blob")
                .bind(id)
                .bind(chat)
                .bind(me.account)
                .fetch_optional(&self.0.pool)
                .await?;
        let blob = blob_id(&blob.ok_or(MessagesError::NotFound)?)?;
        if !self.is_used(&blob).await? {
            self.0.files.store.delete(&blob).await?;
        }
        Ok(())
    }

    /// Deletes all files of a chat but these.
    pub(crate) async fn drop_files_except(&self, chat: Uuid, keep: &[Uuid]) -> Result<()> {
        let blobs: Vec<Vec<u8>> =
            sqlx::query_scalar("delete from files where chat = $1 and id <> all($2) returning blob")
                .bind(chat)
                .bind(keep)
                .fetch_all(&self.0.pool)
                .await?;
        for blob in blobs {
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
            sqlx::query_as("select blob, min(extract(epoch from at))::bigint, max(size) from files group by blob")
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
