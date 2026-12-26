//! Chats that people brought along from other apps.
//!
//! The device that reads an export seals it in pages, so the hub keeps something it cannot read. A cover says which
//! pages there are. It is only replaced once new pages and files have arrived, so a chat is complete at every moment,
//! whenever somebody closes the app.

use hub_live::To;
use hub_protocol::{Bytes, chats::*};
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender};

impl Messages {
    pub async fn old_chats(&self, me: Sender) -> Result<Vec<OldChatCover>> {
        let rows: Vec<(Uuid, i64, Vec<u8>)> =
            sqlx::query_as("select id, version, cover from old_chats where account = $1 and cover is not null")
                .bind(me.address.account)
                .fetch_all(&self.0.pool)
                .await?;
        Ok(rows.into_iter().map(|(id, version, data)| OldChatCover { id, version, data: data.into() }).collect())
    }

    /// Makes room for a chat. Nobody sees it before it has a cover.
    pub async fn begin_old_chat(&self, me: Sender, chat: Uuid) -> Result<()> {
        sqlx::query("insert into old_chats (id, account) values ($1, $2) on conflict do nothing")
            .bind(chat)
            .bind(me.address.account)
            .execute(&self.0.pool)
            .await?;
        self.require_old_chat(me, chat).await
    }

    /// Whoever brings a chat along says which id it has, and that must not get them into a chat of other people.
    pub(crate) async fn has_old_chat(&self, me: Sender, chat: Uuid) -> Result<bool> {
        let found = sqlx::query_scalar(
            "select exists (select from old_chats where id = $1 and account = $2)
                 and not exists (select from chats where id = $1)",
        );
        Ok(found.bind(chat).bind(me.address.account).fetch_one(&self.0.pool).await?)
    }

    async fn require_old_chat(&self, me: Sender, chat: Uuid) -> Result<()> {
        if self.has_old_chat(me, chat).await? { Ok(()) } else { Err(MessagesError::NotFound) }
    }

    pub async fn put_old_page(&self, me: Sender, chat: Uuid, page: Uuid, data: &[u8]) -> Result<()> {
        self.require_old_chat(me, chat).await?;
        sqlx::query("insert into old_pages (chat, id, data) values ($1, $2, $3) on conflict do nothing")
            .bind(chat)
            .bind(page)
            .bind(data)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }

    pub async fn old_page(&self, me: Sender, chat: Uuid, page: Uuid) -> Result<Bytes> {
        let data: Option<Vec<u8>> = sqlx::query_scalar(
            "select p.data from old_pages p join old_chats c on c.id = p.chat
             where c.id = $1 and c.account = $2 and p.id = $3",
        )
        .bind(chat)
        .bind(me.address.account)
        .bind(page)
        .fetch_optional(&self.0.pool)
        .await?;
        Ok(data.ok_or(MessagesError::NotFound)?.into())
    }

    /// Replaces the cover, and throws away what the new one does not mention.
    pub async fn cover_old_chat(&self, me: Sender, chat: Uuid, new: &NewOldChatCover) -> Result<()> {
        self.require_old_chat(me, chat).await?;
        let mut tx = self.0.pool.begin().await?;
        let changed = sqlx::query(
            "update old_chats set cover = $3, version = version + 1 where id = $1 and account = $2 and version = $4",
        )
        .bind(chat)
        .bind(me.address.account)
        .bind(&new.data.0)
        .bind(new.version)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            return Err(MessagesError::Conflict);
        }
        let there: i64 = sqlx::query_scalar("select count(*) from old_pages where chat = $1 and id = any($2)")
            .bind(chat)
            .bind(&new.pages)
            .fetch_one(&mut *tx)
            .await?;
        if there != new.pages.len() as i64 {
            return Err(MessagesError::bad("A page of this chat has not arrived"));
        }
        sqlx::query("delete from old_pages where chat = $1 and id <> all($2)")
            .bind(chat)
            .bind(&new.pages)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if let Some(files) = &new.files {
            self.drop_files_except(chat, Some(me.address.account), files).await?;
        }
        self.0.live.tell(To::User(me.address.account), OLD_CHATS);
        Ok(())
    }

    pub async fn delete_old_chat(&self, me: Sender, chat: Uuid) -> Result<()> {
        self.require_old_chat(me, chat).await?;
        self.drop_files_except(chat, Some(me.address.account), &[]).await?;
        sqlx::query("delete from old_chats where id = $1 and account = $2")
            .bind(chat)
            .bind(me.address.account)
            .execute(&self.0.pool)
            .await?;
        self.0.live.tell(To::User(me.address.account), OLD_CHATS);
        Ok(())
    }
}
