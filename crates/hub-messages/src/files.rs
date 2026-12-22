use futures::StreamExt;
use hub_blobs::{BlobId, ByteStream, Key, Store};
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender};

/// Where files that go with messages are kept.
pub struct Files {
    pub store: Store,
    pub key: Key,
}

impl Messages {
    /// Keeps a sealed file for the members of a chat. Sending it again changes nothing.
    pub async fn keep_file(&self, me: Sender, chat: Uuid, id: Uuid, sealed: ByteStream) -> Result<()> {
        self.require_member(me, chat).await?;
        let Files { store, key } = &self.0.files;
        let stored = store.put(key, sealed).await?;
        sqlx::query(
            "insert into files (id, chat, account, blob, size) values ($1, $2, $3, $4, $5) on conflict do nothing",
        )
        .bind(id)
        .bind(chat)
        .bind(me.account)
        .bind(stored.id.as_bytes().as_slice())
        .bind(stored.len as i64)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    /// A sealed file and its size, for everybody who has something from this chat. Only those who got the message have
    /// the key.
    pub async fn file(&self, me: Sender, chat: Uuid, id: Uuid) -> Result<(u64, ByteStream)> {
        let found: Option<(Vec<u8>, i64)> = sqlx::query_as(
            "select f.blob, f.size from files f where f.id = $1 and f.chat = $2 and (
                 exists (select from members m where m.chat = f.chat and m.account = $3)
                 or exists (select from archive a where a.chat = f.chat and a.account = $3))",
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
        let blob = blob.ok_or(MessagesError::NotFound)?;
        let is_used: bool = sqlx::query_scalar("select exists (select from files where blob = $1)")
            .bind(&blob)
            .fetch_one(&self.0.pool)
            .await?;
        if !is_used {
            self.0.files.store.delete(&blob_id(&blob)?).await?;
        }
        Ok(())
    }
}

fn blob_id(bytes: &[u8]) -> Result<BlobId> {
    bytes.try_into().map(BlobId::from_bytes).map_err(|_| MessagesError::NotFound)
}
