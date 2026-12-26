//! When and where photos were taken, set by people. Cameras with a wrong clock and scanned photos do not know it.

use std::collections::HashSet;

use hub_places::{Atlas, Place};
use hub_protocol::{Location, PhotoFacts, TakenIn};
use hub_search::Folded;
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer};

/// More of them come in several parts.
const MOST: usize = 5000;

impl Files {
    /// Changes when and where photos were taken, all of them or none. Gives back what was there before, to undo it.
    pub async fn set_facts(&self, viewer: &Viewer, facts: Vec<PhotoFacts>) -> Result<Vec<PhotoFacts>> {
        let bad = |words: &str| Err(FilesError::BadRequest(words.into()));
        if facts.len() > MOST {
            return bad("Too many photos were selected");
        }
        let place_of = |fact: &PhotoFacts| fact.place.and_then(|place| place.at);
        if facts.iter().filter_map(place_of).any(|(lat, long)| !(lat.abs() <= 90. && long.abs() <= 180.)) {
            return bad("This location is invalid");
        }
        let ids: Vec<Uuid> = facts.iter().map(|fact| fact.id).collect();
        if ids.iter().collect::<HashSet<_>>().len() < ids.len() {
            return bad("A photo was selected twice");
        }

        let mut tx = self.0.pool.begin().await?;
        let before: Vec<(Uuid, SqlTimestamp, Option<f64>, Option<f64>)> = sqlx::query_as(
            "select id, taken_at, latitude, longitude from items
             where id = any($1) and audience = any($2) and kind in ('photo', 'video') and trashed_at is null
             order by id for update",
        )
        .bind(&ids)
        .bind(viewer.audiences())
        .fetch_all(&mut *tx)
        .await?;
        if before.len() < ids.len() {
            return Err(FilesError::NotFound);
        }
        // The video of a photo that moves has the same story, and is only recognised by having the same time.
        sqlx::query(
            "with facts as (
                 select * from unnest($1::uuid[], $2::timestamptz[], $3::bool[], $4::float8[], $5::float8[])
                     f (id, taken_at, moves, latitude, longitude)
             ), all_of as (
                 select * from facts
                 union all
                 select v.id, v.taken_at + (f.taken_at - p.taken_at), f.moves, f.latitude, f.longitude
                 from facts f join items p on p.id = f.id join items v on v.id = p.motion and v.kind = 'video'
                 where v.id <> all($1)
             )
             update items i set taken_at = coalesce(a.taken_at, i.taken_at),
                 latitude = case when a.moves then a.latitude else i.latitude end,
                 longitude = case when a.moves then a.longitude else i.longitude end
             from all_of a where i.id = a.id",
        )
        .bind(&ids)
        .bind(facts.iter().map(|fact| fact.taken_at.map(|at| at.to_sqlx())).collect::<Vec<_>>())
        .bind(facts.iter().map(|fact| fact.place.is_some()).collect::<Vec<_>>())
        .bind(facts.iter().map(|fact| place_of(fact).map(|at| at.0)).collect::<Vec<_>>())
        .bind(facts.iter().map(|fact| place_of(fact).map(|at| at.1)).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.name_places().await?;
        self.home_changed();
        self.0.new_order.notify_one();

        let by_id: std::collections::HashMap<_, _> = before.into_iter().map(|row| (row.0, row)).collect();
        let was = |fact: &PhotoFacts| {
            let (_, taken_at, latitude, longitude) = &by_id[&fact.id];
            PhotoFacts {
                id: fact.id,
                taken_at: fact.taken_at.map(|_| taken_at.to_jiff()),
                place: fact.place.map(|_| TakenIn { at: latitude.zip(*longitude) }),
            }
        };
        Ok(facts.iter().map(was).collect())
    }

    /// Towns by the beginning of their name, the largest first, or what is at some coordinates. The hub knows them by
    /// itself, so nobody else hears what somebody looks for. Without words, it is where other photos of about that time
    /// were taken.
    pub async fn find_towns(&self, viewer: &Viewer, words: &str, near: Option<Timestamp>) -> Result<Vec<Location>> {
        if let (true, Some(near)) = (words.trim().is_empty(), near) {
            return self.places_around(viewer, near).await;
        }
        let words = words.chars().take(200).collect::<String>();
        let found = tokio::task::spawn_blocking(move || {
            let atlas = Atlas::open();
            let place = |address, latitude, longitude| Location { address, latitude, longitude, country: None };
            if let Some((latitude, longitude)) = coordinates(&words) {
                let name = atlas.name(latitude, longitude).map_or_else(|| words.trim().to_owned(), full_name);
                return vec![place(name, latitude, longitude)];
            }
            let found = atlas.find(&words, 5, |text| Folded::new(text).text);
            found.into_iter().map(|(town, latitude, longitude)| place(full_name(town), latitude, longitude)).collect()
        });
        Ok(found.await.expect("finding towns does not panic"))
    }

    async fn places_around(&self, viewer: &Viewer, near: Timestamp) -> Result<Vec<Location>> {
        // Of the closest ones, and not of all, because a photo from another year says nothing.
        let found: Vec<(String, f64, f64)> = sqlx::query_as(
            "select location, latitude, longitude from (
                 select distinct on (location) location, latitude, longitude, away from (
                     select location, latitude, longitude, abs(extract(epoch from taken_at - $2)) as away from items
                     where audience = any($1) and location <> '' and trashed_at is null
                       and taken_at between $2 - interval '45 days' and $2 + interval '45 days'
                 ) close order by location, away
             ) places order by away limit 5",
        )
        .bind(viewer.audiences())
        .bind(near.to_sqlx())
        .fetch_all(&self.0.pool)
        .await?;
        let place = |(address, latitude, longitude)| Location { address, latitude, longitude, country: None };
        Ok(found.into_iter().map(place).collect())
    }
}

/// Such as "59.91, 10.75".
fn coordinates(words: &str) -> Option<(f64, f64)> {
    let (latitude, longitude) = words.split_once(',').or_else(|| words.trim().split_once(' '))?;
    let (latitude, longitude): (f64, f64) = (latitude.trim().parse().ok()?, longitude.trim().parse().ok()?);
    (latitude.abs() <= 90. && longitude.abs() <= 180.).then_some((latitude, longitude))
}

/// Such as "Oslo, Norway" and not "Oslo, Oslo, Norway".
pub(crate) fn full_name(place: Place) -> String {
    let mut parts = vec![place.town, place.region, place.country];
    parts.retain(|part| !part.is_empty());
    parts.dedup();
    parts.join(", ")
}
