//! What the places are called where photos were taken, and finding photos by it. The hub knows the towns of the world by
//! itself, so nobody hears where a family has been.

use std::collections::HashMap;

use hub_places::Atlas;
use uuid::Uuid;

use crate::{Files, Result, fold::Folded};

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
                        let parts = place.map(|place| [place.town, place.region, place.country]).unwrap_or_default();
                        let mut parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
                        // "Oslo, Oslo, Norway"
                        parts.dedup();
                        parts.join(", ")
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
