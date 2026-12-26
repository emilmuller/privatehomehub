//! What the chats keep for an account or a group, deleted together with it.

use uuid::Uuid;

use crate::{
    CONTACTS, Messages, Result,
    chats::{hold, touch},
};
use hub_live::To;
use hub_protocol::{Circle, chats::CHATS};

impl Messages {
    /// Takes an account out of its chats and deletes its archive, so nobody can ever read that again. The others in these
    /// chats keep what they have, also what this person wrote and sent. A chat that nobody has any more goes as a whole.
    pub async fn forget(&self, account: Uuid) -> Result<()> {
        let old: Vec<Uuid> = sqlx::query_scalar("select id from old_chats where account = $1")
            .bind(account)
            .fetch_all(&self.0.pool)
            .await?;
        for chat in old {
            self.drop_files_except(chat, Some(account), &[]).await?;
            sqlx::query("delete from old_chats where id = $1").bind(chat).execute(&self.0.pool).await?;
        }

        let mut tx = self.0.pool.begin().await?;
        let chats: Vec<Uuid> = sqlx::query_scalar(
            "select chat from members where home = $1 and account = $2
             union select chat from archive where account = $2",
        )
        .bind(&self.0.key.0[..])
        .bind(account)
        .fetch_all(&mut *tx)
        .await?;
        hold(&mut tx, &chats).await?;
        for theirs in [
            "delete from members where home = $1 and account = $2",
            "delete from copy_keys where home = $1 and account = $2",
            "delete from identities where home = $1 and account = $2 and not is_ai",
            "delete from vouched where home = $1 and account = $2",
        ] {
            sqlx::query(theirs).bind(&self.0.key.0[..]).bind(account).execute(&mut *tx).await?;
        }
        for theirs in [
            "delete from archive where account = $1",
            "delete from chat_options where account = $1",
            "delete from meetings where whose = $1",
        ] {
            sqlx::query(theirs).bind(account).execute(&mut *tx).await?;
        }
        for chat in &chats {
            touch(&mut tx, *chat).await?;
        }
        tx.commit().await?;

        for chat in chats {
            self.leave_to_others(chat).await?;
        }
        self.0.live.tell(To::Everyone, CONTACTS);
        Ok(())
    }

    /// Deletes the chat of a group at home that is gone for good, with what everybody at home has from it. People of other
    /// homes who are in it can go on with each other.
    pub async fn forget_group(&self, group: Uuid) -> Result<()> {
        let chat = Circle::chat(group, self.0.key);
        let mut tx = self.0.pool.begin().await?;
        hold(&mut tx, &[chat]).await?;
        let here: Vec<Uuid> = sqlx::query_scalar("delete from members where chat = $1 and home = $2 returning account")
            .bind(chat)
            .bind(&self.0.key.0[..])
            .fetch_all(&mut *tx)
            .await?;
        sqlx::query("delete from copy_keys where chat = $1 and home = $2")
            .bind(chat)
            .bind(&self.0.key.0[..])
            .execute(&mut *tx)
            .await?;
        for theirs in ["delete from archive where chat = $1", "delete from chat_options where chat = $1"] {
            sqlx::query(theirs).bind(chat).execute(&mut *tx).await?;
        }
        touch(&mut tx, chat).await?;
        tx.commit().await?;
        for account in here {
            self.0.live.tell(To::User(account), CHATS);
        }
        self.leave_to_others(chat).await
    }

    /// Goes on without somebody who was in a chat, or deletes it if they were the last.
    async fn leave_to_others(&self, chat: Uuid) -> Result<()> {
        if !self.is_abandoned(chat).await? {
            return self.tell_chat(chat).await;
        }
        self.drop_files_except(chat, None, &[]).await?;
        sqlx::query("delete from chats where id = $1").bind(chat).execute(&self.0.pool).await?;
        Ok(())
    }

    /// Whether nobody is in this chat any more, and nobody has anything from it. The AI does not count.
    async fn is_abandoned(&self, chat: Uuid) -> Result<bool> {
        let is_abandoned = sqlx::query_scalar(
            "select not exists (select from archive where chat = $1) and not exists (
                 select from members m where m.chat = $1 and not exists (
                     select from identities i where (i.home, i.account) = (m.home, m.account) and i.is_ai))",
        );
        Ok(is_abandoned.bind(chat).fetch_one(&self.0.pool).await?)
    }
}
