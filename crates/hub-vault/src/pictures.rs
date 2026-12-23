//! The pictures people chose for themselves.

use hub_live::To;
use hub_protocol::PersonPicture;
use uuid::Uuid;

use crate::{Result, Vault};

/// The topic for whoever shows people.
const TOPIC: &str = "pictures";

impl Vault {
    /// Who has a picture. The pictures themselves are fetched one by one.
    pub async fn pictures(&self) -> Result<Vec<PersonPicture>> {
        let rows: Vec<(Uuid, String)> =
            sqlx::query_as("select person_id, version from pictures").fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(|(person, version)| PersonPicture { person, version }).collect())
    }

    pub async fn picture(&self, person_id: Uuid) -> Result<Option<Vec<u8>>> {
        Ok(sqlx::query_scalar("select image from pictures where person_id = $1")
            .bind(person_id)
            .fetch_optional(&self.pool)
            .await?)
    }

    pub async fn set_picture(&self, person_id: Uuid, image: &[u8]) -> Result<()> {
        sqlx::query(
            "insert into pictures (person_id, image) values ($1, $2)
             on conflict (person_id) do update set image = excluded.image",
        )
        .bind(person_id)
        .bind(image)
        .execute(&self.pool)
        .await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(())
    }

    pub async fn remove_picture(&self, person_id: Uuid) -> Result<()> {
        sqlx::query("delete from pictures where person_id = $1").bind(person_id).execute(&self.pool).await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(())
    }
}
