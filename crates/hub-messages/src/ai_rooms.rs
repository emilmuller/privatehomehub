use hub_protocol::{ai::AiEffort, chats::Address};
use serde::{Deserialize, Serialize};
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

/// Which model the people in a chat want the AI to use there. It stays when somebody joins, unlike an [`AiRoom`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiWish {
    /// One of those that the home has set up. None for the one that it uses in chats.
    pub model: Option<String>,
    /// Whether it ran at home when somebody chose it.
    pub at_home: bool,
    pub effort: Option<AiEffort>,
    pub told: Option<AiTold>,
}

/// What the AI last told a chat about its models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTold {
    /// The [`AiRoom::memory`] at the time. Whoever came in later has not read it.
    pub memory: Uuid,
    pub model: String,
    pub sends_to: Vec<String>,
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
        for forget in ["delete from ai_rooms where chat = $1", "delete from ai_wishes where chat = $1"] {
            sqlx::query(forget).bind(chat).execute(&self.0.pool).await?;
        }
        Ok(())
    }

    /// By chat, only those where there is something to know.
    pub async fn ai_wishes(&self) -> Result<Vec<(Uuid, AiWish)>> {
        let rows: Vec<(Uuid, Json<AiWish>)> =
            sqlx::query_as("select chat, wish from ai_wishes").fetch_all(&self.0.pool).await?;
        Ok(rows.into_iter().map(|(chat, Json(wish))| (chat, wish)).collect())
    }

    pub async fn save_ai_wish(&self, chat: Uuid, wish: &AiWish) -> Result<()> {
        let query = "insert into ai_wishes (chat, wish) values ($1, $2) on conflict (chat) do update set wish = $2";
        sqlx::query(query).bind(chat).bind(Json(wish)).execute(&self.0.pool).await?;
        Ok(())
    }
}
