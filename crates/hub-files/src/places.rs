//! What the places are called where photos were taken, and finding photos by it. The hub knows the towns of the world by
//! itself, so nobody hears where a family has been.

use std::collections::HashMap;

use hub_places::Atlas;
use hub_protocol::{MapArea, PhotosThere};
use hub_search::Folded;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer, facts::full_name};

/// So many photos get the name of their place at once.
const BATCH: i64 = 5000;

impl Files {
    pub(crate) async fn name_places(&self) -> Result<()> {
        loop {
            let found: Vec<(Uuid, f64, f64)> = sqlx::query_as(
                "select id, latitude, longitude from items
                 where location is null and latitude is not null and longitude is not null limit $1",
            )
            .bind(BATCH)
            .fetch_all(&self.0.pool)
            .await?;
            if found.is_empty() {
                return Ok(());
            }
            let named = tokio::task::spawn_blocking(move || {
                let atlas = Atlas::open();
                // Most photos are taken where others were, so a few hundred meters are one place.
                let mut known: HashMap<(i32, i32), String> = HashMap::new();
                let name = |(id, latitude, longitude): (Uuid, f64, f64)| {
                    let spot = ((latitude * 200.).round() as i32, (longitude * 200.).round() as i32);
                    let name = known.entry(spot).or_insert_with(|| {
                        let place = atlas.name(latitude, longitude);
                        place.map(full_name).unwrap_or_default()
                    });
                    (id, name.clone())
                };
                found.into_iter().map(name).unzip()
            });
            let (ids, names): (Vec<Uuid>, Vec<String>) = named.await.expect("finding towns does not panic");
            sqlx::query(
                "update items i set location = n.name from unnest($1::uuid[], $2::text[]) n (id, name) where i.id = n.id",
            )
            .bind(ids)
            .bind(names)
            .execute(&self.0.pool)
            .await?;
        }
    }

    /// Groups of photos in a part of the map. The newest ones come first, and with too many the oldest are left out.
    pub async fn photos_on_map(&self, viewer: &Viewer, area: MapArea) -> Result<Vec<PhotosThere>> {
        let MapArea { south, west, north, east, apart } = area;
        if !(apart > 0. && south < north && west < east) {
            return Err(FilesError::BadRequest("this is no part of the map".into()));
        }
        // Degrees of latitude take more room on a map, the closer to the poles.
        let apart_down = apart * ((south + north) / 2.).to_radians().cos().max(0.05);
        let rows: Vec<(f64, f64, i64, Uuid, f64, f64, f64, f64)> = sqlx::query_as(
            "select avg(latitude), avg(longitude), count(*), (array_agg(id order by taken_at desc))[1],
                    min(latitude), min(longitude), max(latitude), max(longitude)
             from items
             where audience = any($1) and kind in ('photo', 'video') and trashed_at is null and not out_of_photos
               and latitude between $2 and $3 and longitude between $4 and $5
             group by floor(latitude / $6), floor(longitude / $7)
             order by max(taken_at) desc limit 200",
        )
        .bind(viewer.audiences())
        .bind(south)
        .bind(north)
        .bind(west)
        .bind(east)
        .bind(apart_down)
        .bind(apart)
        .fetch_all(&self.0.pool)
        .await?;
        let there = |(latitude, longitude, count, photo, south, west, north, east)| {
            let area = MapArea { south, west, north, east, apart: 0. };
            PhotosThere { latitude, longitude, count: count as u32, photo, area }
        };
        Ok(joined(rows.into_iter().map(there), apart, apart_down))
    }

    /// The places that a text names, of those where the photos of these audiences were taken, and the words that are not
    /// about places.
    pub(crate) async fn places_in(&self, audiences: &[Uuid], words: &[String]) -> Result<(Vec<String>, Vec<String>)> {
        // Every place once, without reading every photo.
        let known: Vec<String> = sqlx::query_scalar(
            "with recursive all_of as (
                 select a.id as audience, (select min(location) from items where audience = a.id and location <> '') as at
                 from unnest($1::uuid[]) a (id)
                 union all
                 select audience, (select min(location) from items i where i.audience = a.audience and i.location > a.at)
                 from all_of a where a.at is not null
             ) select distinct at from all_of where at is not null",
        )
        .bind(audiences)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(named(known, words))
    }
}

/// Two groups can be next to each other on both sides of a line of the grid. Those become one, with the newest photo of
/// both, which is that of the first.
fn joined(groups: impl IntoIterator<Item = PhotosThere>, across: f64, down: f64) -> Vec<PhotosThere> {
    /// Part of the size of a group. On the map, a photo is a little smaller than a group.
    const CLOSE: f64 = 0.65;
    let mut all: Vec<PhotosThere> = Vec::new();
    for mut group in groups {
        // The middle moves with every group that joins, which can bring it close to another one.
        let mut place = all.len();
        while let Some(near) = all.iter().position(|other| {
            let (x, y) = ((other.longitude - group.longitude) / across, (other.latitude - group.latitude) / down);
            x.hypot(y) < CLOSE
        }) {
            let is_newer = near < place;
            place = place.min(near);
            let other = all.remove(near);
            let (one, two) = (f64::from(other.count), f64::from(group.count));
            let middle = |a: f64, b: f64| (a * one + b * two) / (one + two);
            group = PhotosThere {
                latitude: middle(other.latitude, group.latitude),
                longitude: middle(other.longitude, group.longitude),
                count: other.count + group.count,
                photo: if is_newer { other.photo } else { group.photo },
                area: MapArea {
                    south: other.area.south.min(group.area.south),
                    west: other.area.west.min(group.area.west),
                    north: other.area.north.max(group.area.north),
                    east: other.area.east.max(group.area.east),
                    apart: 0.,
                },
            };
        }
        all.insert(place, group);
    }
    all
}

/// "Rome, Italy" means only Rome, and "Rome and Paris" both of them.
fn named(known: Vec<String>, words: &[String]) -> (Vec<String>, Vec<String>) {
    let folded: Vec<String> = words.iter().map(|word| Folded::new(word).text).collect();
    // Which of the words name a town, region or country of this place.
    let naming = |place: &str| {
        let mut used = Vec::new();
        for part in place.split(", ") {
            let part = Folded::new(part).text;
            let part: Vec<&str> = part.split_whitespace().collect();
            let at = |word: &&str| folded.iter().position(|other| other == word);
            if let Some(all) = part.iter().map(at).collect::<Option<Vec<usize>>>() {
                used.push(all);
            }
        }
        used
    };
    let named: Vec<(String, Vec<Vec<usize>>)> =
        known.into_iter().map(|place| (naming(&place), place)).map(|(used, place)| (place, used)).collect();
    let most = named.iter().map(|(_, used)| used.len()).max().unwrap_or_default();
    if most == 0 {
        return (Vec::new(), words.to_vec());
    }
    let named: Vec<_> = named.into_iter().filter(|(_, used)| used.len() == most).collect();
    let is_used = |n: usize| named.iter().flat_map(|(_, used)| used.iter().flatten()).any(|at| *at == n);
    let rest = words.iter().enumerate().filter(|(n, _)| !is_used(*n)).map(|(_, word)| word.clone()).collect();
    (named.into_iter().map(|(place, _)| place).collect(), rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_groups_are_one() {
        let group = |photo, longitude, count| {
            let area = MapArea { south: 0., west: longitude, north: 0., east: longitude, apart: 0. };
            PhotosThere { latitude: 0., longitude, count, photo: Uuid::from_u128(photo), area }
        };
        let found = |groups: Vec<PhotosThere>| {
            let all = joined(groups, 1., 1.).into_iter();
            all.map(|group| (group.photo.as_u128(), group.count, group.area.west, group.area.east)).collect::<Vec<_>>()
        };
        assert_eq!(found(vec![group(1, 0., 1), group(2, 1., 2)]), [(1, 1, 0., 0.), (2, 2, 1., 1.)]);
        assert_eq!(found(vec![group(1, 5., 1), group(2, 0.4, 3), group(3, 0., 1)]), [(1, 1, 5., 5.), (2, 4, 0., 0.4)]);
        // The third is between the others, and then all are close to each other.
        assert_eq!(found(vec![group(1, 0., 1), group(2, 0.8, 1), group(3, 0.4, 1)]), [(1, 3, 0., 0.8)]);
    }

    #[test]
    fn places_in_a_text() {
        let known =
            ["Rome, Latium, Italy", "Florence, Tuscany, Italy", "Tromsø, Troms, Norway", "New York, United States"];
        let find = |text: &str| {
            let words: Vec<String> = text.split(' ').map(str::to_lowercase).collect();
            let (places, rest) = named(known.map(String::from).to_vec(), &words);
            let towns: Vec<String> = places.iter().map(|place| place.split(',').next().unwrap().into()).collect();
            (towns.join(" "), rest.join(" "))
        };
        let is = |places: &str, rest: &str| (places.to_owned(), rest.to_owned());
        assert_eq!(find("dog in Italy"), is("Rome Florence", "dog in"));
        assert_eq!(find("Rome Italy"), is("Rome", ""));
        assert_eq!(find("Tromso"), is("Tromsø", ""));
        assert_eq!(find("new shoes"), is("", "new shoes"));
        assert_eq!(find("cake in New York"), is("New York", "cake in"));
    }
}
