//! Places elsewhere whose time and daylight somebody wants to see next to their own. Each person has their own.

use hub_home::time_zone_at;
use hub_protocol::{Location, calendar::WorldPlace};
use uuid::Uuid;

use crate::{Calendars, Result, Viewer, invalid, store::Store};

/// More do not fit next to the days.
const MOST: usize = 4;

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    address: String,
    latitude: f64,
    longitude: f64,
    country: Option<String>,
    time_zone: Option<String>,
}

impl Store {
    async fn world_places(&self) -> Result<Vec<WorldPlace>> {
        let query = "select id, name, address, latitude, longitude, country, time_zone from world_places
                     order by added_at, id";
        let rows: Vec<Row> = sqlx::query_as(query).fetch_all(&mut *self.connection().await?).await?;
        let mut places = Vec::new();
        for row in rows {
            let time_zone = match row.time_zone.filter(|zone| hub_dates::time_zone(zone).is_ok()) {
                Some(zone) => zone,
                // The AI may only know where it is.
                None => {
                    let Some(zone) = time_zone_at(row.latitude, row.longitude).await else { continue };
                    sqlx::query("update world_places set time_zone = $2 where id = $1")
                        .bind(row.id)
                        .bind(&zone)
                        .execute(&mut *self.connection().await?)
                        .await?;
                    zone
                }
            };
            let Row { address, latitude, longitude, country, .. } = row;
            let location = Location { address, latitude, longitude, country };
            places.push(WorldPlace { id: row.id, name: row.name, location, time_zone });
        }
        Ok(places)
    }
}

impl Calendars {
    pub async fn world_places(&self, viewer: Viewer) -> Result<Vec<WorldPlace>> {
        self.stores(viewer).await?.private()?.world_places().await
    }

    pub async fn add_world_place(&self, viewer: Viewer, location: Location) -> Result<()> {
        let address = location.address.trim();
        if !location.is_on_earth() || address.is_empty() || address.len() > 500 {
            return invalid("A place needs an address and coordinates on Earth");
        }
        let stores = self.stores(viewer).await?;
        let store = stores.private()?;
        let known = store.world_places().await?;
        let at = |location: &Location| (location.latitude, location.longitude);
        if known.iter().any(|place| at(&place.location) == at(&location)) {
            return Ok(());
        }
        if known.len() >= MOST {
            return invalid(format!("You can add up to {MOST} places. Remove one first"));
        }
        let Some(time_zone) = time_zone_at(location.latitude, location.longitude).await else {
            return invalid("The time zone of this place is unknown");
        };
        sqlx::query(
            "insert into world_places (name, address, latitude, longitude, country, time_zone)
             values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(short_name(address))
        .bind(address)
        .bind(location.latitude)
        .bind(location.longitude)
        .bind(&location.country)
        .bind(time_zone)
        .execute(&mut *store.connection().await?)
        .await?;
        Ok(())
    }

    pub async fn remove_world_place(&self, viewer: Viewer, id: Uuid) -> Result<()> {
        let stores = self.stores(viewer).await?;
        let store = stores.private()?;
        let query = sqlx::query("delete from world_places where id = $1").bind(id);
        query.execute(&mut *store.connection().await?).await?;
        Ok(())
    }
}

/// What people call the town in an address. Streets, numbers and codes say little about a place far away.
fn short_name(address: &str) -> String {
    let parts: Vec<&str> = address.split(',').map(str::trim).filter(|part| !part.is_empty()).collect();
    let is_name = |part: &&&str| !part.chars().any(|letter| letter.is_ascii_digit());
    // The last one is the country, unless there is nothing else.
    let towns = &parts[..parts.len().saturating_sub(1).max(1)];
    match towns.iter().find(is_name) {
        Some(town) => (*town).to_owned(),
        // Such as `0155 Oslo`.
        None => {
            let words = towns.last().map_or("", |part| part).split_whitespace();
            let words: Vec<&str> = words.filter(|word| !word.chars().any(|letter| letter.is_ascii_digit())).collect();
            if words.is_empty() { address.to_owned() } else { words.join(" ") }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::short_name;

    #[test]
    fn names_the_town() {
        assert_eq!(short_name("Jaipur, Rajasthan, India"), "Jaipur");
        assert_eq!(short_name("Storgata 12, 0155 Oslo, Norway"), "Oslo");
        assert_eq!(short_name("Singapore"), "Singapore");
        assert_eq!(short_name("26.92, 75.79"), "26.92, 75.79");
    }
}
