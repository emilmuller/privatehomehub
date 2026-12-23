use hub_protocol::Person;
use uuid::Uuid;

use crate::{Home, Result};

/// Always the same, so that there is one of them however often a hub goes back to a restore point. A picture that the
/// family chooses for it belongs to this id, too.
pub const ASSISTANT: Uuid = Uuid::from_u128(0xa551_57a7);

/// What it is called until the family finds something nicer.
pub const NAME: &str = "Assistant";

impl Home {
    /// The AI as the family calls it. It is a row among the others, so it can also change its name when somebody asks.
    pub async fn assistant(&self) -> Result<Person> {
        let name: Option<String> = sqlx::query_scalar("select name from entities where id = $1")
            .bind(ASSISTANT)
            .fetch_optional(&mut *self.connection().await?)
            .await?;
        let name = name.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty());
        Ok(Person { id: ASSISTANT, name: name.unwrap_or_else(|| NAME.into()) })
    }

    /// Puts it where the AI finds it, if it is not there.
    pub async fn ensure_assistant(&self) -> Result<()> {
        sqlx::query("insert into entities (id, kind, name) values ($1, 'assistant', $2) on conflict (id) do nothing")
            .bind(ASSISTANT)
            .bind(NAME)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    pub async fn name_assistant(&self, name: &str) -> Result<()> {
        sqlx::query(
            "insert into entities (id, kind, name) values ($1, 'assistant', $2)
             on conflict (id) do update set name = $2, updated_at = now()",
        )
        .bind(ASSISTANT)
        .bind(name)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }
}
