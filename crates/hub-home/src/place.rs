use std::{collections::HashMap, sync::Arc};

use hub_protocol::{ChangePlace, Location, NewPlace, ShownIn};
use sqlx::Connection;
use tokio::sync::Mutex;
use tzf_rs::DefaultFinder;
use uuid::Uuid;

use crate::{Home, Part, Result};

pub(crate) const NEEDED: &[Part] = &[
    ("places", "id", "uuid"),
    ("places", "address", "text"),
    ("places", "latitude", "double precision"),
    ("places", "longitude", "double precision"),
    ("places", "country", "text"),
    ("places", "is_home", "boolean"),
    ("places", "icon", "text"),
    ("place_uses", "place", "uuid"),
    ("place_uses", "clock", "boolean"),
    ("place_uses", "weather", "boolean"),
    ("place_uses", "time_zone", "text"),
];

/// The time zone of a place in degrees north and east. Reads a map, which takes a moment and much memory.
pub async fn time_zone_at(latitude: f64, longitude: f64) -> Option<String> {
    let look = move || DefaultFinder::new().get_tz_name(longitude, latitude).to_owned();
    tokio::task::spawn_blocking(look).await.ok().filter(|zone| !zone.is_empty())
}

impl Home {
    /// Where the family lives, once somebody has said so.
    pub async fn location(&self) -> Result<Option<Location>> {
        let read = async {
            let row: Option<(String, f64, f64, Option<String>)> = sqlx::query_as(
                "select address, latitude, longitude, country from places
                 where is_home and latitude is not null and longitude is not null",
            )
            .fetch_optional(&mut *self.connection().await?)
            .await?;
            Ok(row.map(|(address, latitude, longitude, country)| Location { address, latitude, longitude, country }))
        };
        self.once("location", read).await.map(Arc::unwrap_or_clone)
    }

    /// The time zone the home is in, once its location is known.
    pub async fn time_zone(&self) -> Result<Option<String>> {
        /// Homes rarely move.
        static LAST: Mutex<Option<([f64; 2], String)>> = Mutex::const_new(None);
        let Some(Location { latitude, longitude, .. }) = self.location().await? else { return Ok(None) };
        let mut last = LAST.lock().await;
        if let Some((_, zone)) = last.as_ref().filter(|(place, _)| *place == [latitude, longitude]) {
            return Ok(Some(zone.clone()));
        }
        let Some(zone) = time_zone_at(latitude, longitude).await else { return Ok(None) };
        *last = Some(([latitude, longitude], zone.clone()));
        Ok(Some(zone))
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

    /// Every place besides the home itself, whoever added it: a person or the AI.
    pub async fn places(&self) -> Result<Vec<(Uuid, NewPlace)>> {
        let rows: Vec<(Uuid, String, String, f64, f64, Option<String>, Option<String>)> = sqlx::query_as(
            "select p.id, e.name, p.address, p.latitude, p.longitude, p.icon, p.country
             from places p join entities e on e.id = p.id
             where not p.is_home and p.latitude between -90 and 90 and p.longitude between -180 and 180
             order by lower(e.name), p.id",
        )
        .fetch_all(&mut *self.connection().await?)
        .await?;
        let place = |(id, name, address, latitude, longitude, icon, country)| {
            (id, NewPlace { name, address, latitude, longitude, icon, country })
        };
        Ok(rows.into_iter().map(place).collect())
    }

    pub async fn add_place(&self, place: &NewPlace) -> Result<Uuid> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let id = sqlx::query_scalar("insert into entities (kind, name) values ('place', $1) returning id")
            .bind(&place.name)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query(
            "insert into places (id, address, latitude, longitude, icon, country) values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(&place.address)
        .bind(place.latitude)
        .bind(place.longitude)
        .bind(&place.icon)
        .bind(&place.country)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Whether there was such a place.
    pub async fn change_place(&self, id: Uuid, change: &ChangePlace) -> Result<bool> {
        let changed = sqlx::query(
            "with place as (update places set icon = $3 where id = $1 and not is_home returning id)
             update entities e set name = $2, updated_at = now() from place where e.id = place.id",
        );
        let changed = changed.bind(id).bind(&change.name).bind(&change.icon);
        Ok(changed.execute(&mut *self.connection().await?).await?.rows_affected() > 0)
    }

    /// Where the person whose database this is sees saved places besides the map, and their time zones as far as they are
    /// known. The places can be in any database that they see.
    pub async fn places_shown(&self) -> Result<HashMap<Uuid, (ShownIn, Option<String>)>> {
        let rows: Vec<(Uuid, bool, bool, Option<String>)> =
            sqlx::query_as("select place, clock, weather, time_zone from place_uses where clock or weather")
                .fetch_all(&mut *self.connection().await?)
                .await?;
        let shown = |(place, clock, weather, zone)| (place, (ShownIn { clock, weather }, zone));
        Ok(rows.into_iter().map(shown).collect())
    }

    pub async fn show_place(&self, place: Uuid, shown_in: ShownIn) -> Result<()> {
        sqlx::query(
            "insert into place_uses (place, clock, weather) values ($1, $2, $3)
             on conflict (seen_by, place) do update set clock = excluded.clock, weather = excluded.weather",
        )
        .bind(place)
        .bind(shown_in.clock)
        .bind(shown_in.weather)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Finding it out takes a moment, so it is kept.
    pub async fn keep_time_zone(&self, place: Uuid, zone: &str) -> Result<()> {
        sqlx::query("update place_uses set time_zone = $2 where place = $1")
            .bind(place)
            .bind(zone)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    /// Whether there was such a place.
    pub async fn remove_place(&self, id: Uuid) -> Result<bool> {
        let removed = sqlx::query(
            "delete from entities where id = $1 and exists (select from places where id = $1 and not is_home)",
        );
        Ok(removed.bind(id).execute(&mut *self.connection().await?).await?.rows_affected() > 0)
    }
}
