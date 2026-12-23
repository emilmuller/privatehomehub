use hub_protocol::chats::Address;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Messages, Result};

/// What the AI has to know about a chat it is in. The hub keeps this and not the AI's device, so that it comes back
/// from a backup together with what the AI remembers.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct AiRoom {
    pub chat: Uuid,
    /// Stands for what the AI remembers of the chat.
    pub memory: Uuid,
    /// Those who may know what it remembers.
    #[sqlx(json)]
    pub people: Vec<Address>,
    /// The number of the newest letter it has listened to.
    pub heard: i64,
}

impl Messages {
    pub async fn ai_rooms(&self) -> Result<Vec<AiRoom>> {
        Ok(sqlx::query_as("select chat, memory, people, heard from ai_rooms").fetch_all(&self.0.pool).await?)
    }

    pub async fn save_ai_room(&self, room: &AiRoom) -> Result<()> {
        sqlx::query(
            "insert into ai_rooms (chat, memory, people, heard) values ($1, $2, $3, $4)
             on conflict (chat) do update set memory = $2, people = $3, heard = $4",
        )
        .bind(room.chat)
        .bind(room.memory)
        .bind(Json(&room.people))
        .bind(room.heard)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    pub async fn forget_ai_room(&self, chat: Uuid) -> Result<()> {
        sqlx::query("delete from ai_rooms where chat = $1").bind(chat).execute(&self.0.pool).await?;
        Ok(())
    }
}
