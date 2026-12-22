use hub_protocol::Location;
use sqlx::Connection;
use uuid::Uuid;

use crate::{Home, Part, Result};

pub(crate) const NEEDED: &[Part] = &[
    ("places", "id", "uuid"),
    ("places", "address", "text"),
    ("places", "latitude", "double precision"),
    ("places", "longitude", "double precision"),
    ("places", "country", "text"),
    ("places", "is_home", "boolean"),
];

impl Home {
    /// Where the family lives, once somebody has said so.
    pub async fn location(&self) -> Result<Option<Location>> {
        let row: Option<(String, f64, f64, Option<String>)> = sqlx::query_as(
            "select address, latitude, longitude, country from places
             where is_home and latitude is not null and longitude is not null",
        )
        .fetch_optional(&mut *self.connection().await?)
        .await?;
        Ok(row.map(|(address, latitude, longitude, country)| Location { address, latitude, longitude, country }))
    }

    pub async fn set_location(&self, location: &Location) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let known: Option<Uuid> =
            sqlx::query_scalar("select id from places where is_home for update").fetch_optional(&mut *tx).await?;
        let id = match known {
            Some(id) => id,
            None => {
                let id = sqlx::query_scalar("insert into entities (kind, name) values ('place', 'Home') returning id")
                    .fetch_one(&mut *tx)
                    .await?;
                sqlx::query("insert into places (id, is_home) values ($1, true)").bind(id).execute(&mut *tx).await?;
                id
            }
        };
        sqlx::query("update places set address = $2, latitude = $3, longitude = $4, country = $5 where id = $1")
            .bind(id)
            .bind(&location.address)
            .bind(location.latitude)
            .bind(location.longitude)
            .bind(&location.country)
            .execute(&mut *tx)
            .await?;
        Ok(tx.commit().await?)
    }
}
