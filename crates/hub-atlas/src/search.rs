//! Finds addresses, businesses and towns in what is known here.
//!
//! It looks around the place that somebody has on their screen, and in the town they name: "Storgata 5, Bergen". Towns are
//! known for the whole world, and the houses of the one that is named are fetched like any other part of the map.

use std::{collections::BTreeSet, sync::Arc};

use futures::{StreamExt, stream};
use hub_map::{Business, DISTRICTS, Landmark, Map, Pack, Piece, Spot, Street, Tile, Town, landmarks};
use hub_protocol::MapPlace;
use hub_search::Folded;

use crate::{Atlas, Part, PoisonError};

const MOST: usize = 12;
/// Towns that are ready to be searched. Each takes a few megabytes.
const READY: usize = 14;

/// Everything with a name in a square.
#[derive(Debug, Default)]
pub(crate) struct Around {
    town: Town,
    landmarks: Vec<Landmark>,
    /// The part of the map with the districts was here.
    has_districts: bool,
}

/// Better ones have a higher score.
type Found = (f64, MapPlace);

impl Atlas {
    /// The best first. `here` is what whoever searches looks at.
    pub async fn search(&self, words: &str, here: Spot) -> Vec<MapPlace> {
        let query = Query::new(words);
        if query.is_empty() {
            return Vec::new();
        }
        let named = words.to_owned();
        let towns = tokio::task::spawn_blocking(move || towns(&named, here)).await.unwrap_or_default();
        let mut found: Vec<Found> = towns.found;
        found.extend(self.search_around(&query, here, here, false).await);
        for (rest, spot) in towns.named {
            found.extend(self.search_around(&Query::new(&rest), spot, spot, true).await);
        }
        // What is a little further away can be somewhere that nobody has looked at yet.
        if found.is_empty() && words.trim().chars().count() > 3 {
            found = self.search_around(&query, here, here, true).await;
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut seen = BTreeSet::new();
        found.retain(|(_, place)| seen.insert((Folded::new(&place.name).text, Folded::new(&place.address).text)));
        found.into_iter().map(|(_, place)| place).take(MOST).collect()
    }

    /// The place that somebody wrote down for something, such as an event. `None` if the words are none that the map knows
    /// for sure: "Grandma's kitchen" is no restaurant called Kitchen.
    pub(crate) async fn find(&self, words: &str, here: Spot) -> Option<MapPlace> {
        // A link to a video call.
        if words.contains("://") || words.len() > 200 {
            return None;
        }
        let wanted = Folded::new(words).text;
        let is_it = |place: &MapPlace| {
            let rest = wanted.strip_prefix(&Folded::new(&place.name).text);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        };
        self.search(words, here).await.into_iter().find(is_it)
    }

    /// What is at this place: the business with this name, or else the nearest address.
    pub(crate) async fn look(&self, spot: Spot, name: &str) -> MapPlace {
        let town = self.ready(Town::with(spot)).await;
        let found = town.and_then(|around| look(&around.town, spot, name));
        if let Some(found) = found {
            return found;
        }
        let address = self.describe(spot, 0.).await.unwrap_or_default();
        let Spot { latitude, longitude } = spot;
        let (name, address) = if name.is_empty() { (address, String::new()) } else { (name.into(), address) };
        MapPlace { name, kind: String::new(), address, latitude, longitude, phone: None, website: None }
    }

    /// In the square with this place and those around it. `far` also fetches those around it if nothing else helps.
    async fn search_around(&self, query: &Query, middle: Spot, here: Spot, far: bool) -> Vec<Found> {
        let square = Town::with(middle);
        let edge = 1u32 << Town::LEVEL;
        let around = (-1i64..=1).flat_map(|down| (-1i64..=1).map(move |across| (across, down)));
        let around = around.filter(|aside| *aside != (0, 0)).filter_map(|(across, down)| {
            let y = u32::try_from(i64::from(square.y) + down).ok().filter(|y| *y < edge)?;
            let x = (i64::from(square.x) + across).rem_euclid(i64::from(edge)) as u32;
            Some(Tile { x, y, ..square })
        });
        let (kept, missing): (Vec<Tile>, Vec<Tile>) =
            around.partition(|square| self.file(Part::Town(*square)).exists());
        let mut found = self.search_in(std::iter::once(square).chain(kept), query, here).await;
        // Nobody who looks for an address is content with a restaurant.
        let has_found = found.iter().any(|(_, place)| !query.has_number() || place.kind.is_empty());
        if far && !has_found {
            found.extend(self.search_in(missing.into_iter(), query, here).await);
        }
        found
    }

    async fn search_in(&self, squares: impl Iterator<Item = Tile>, query: &Query, here: Spot) -> Vec<Found> {
        let towns = stream::iter(squares).map(|square| self.ready(square)).buffer_unordered(3);
        let towns: Vec<Arc<Around>> = towns.filter_map(async |town| town).collect().await;
        let query = query.clone();
        let search = move || towns.iter().flat_map(|town| search(town, &query, here)).collect();
        tokio::task::spawn_blocking(search).await.unwrap_or_default()
    }

    /// The houses in a square, or `None` if they cannot be fetched now.
    pub(crate) async fn ready(&self, square: Tile) -> Option<Arc<Around>> {
        let towns = || self.0.towns.lock().unwrap_or_else(PoisonError::into_inner);
        let known = {
            let mut towns = towns();
            let place = towns.iter().position(|(other, _)| *other == square);
            place.map(|place| {
                let known = towns.remove(place);
                towns.push(known.clone());
                known.1
            })
        };
        let districts = Piece::with(Tile::at(square.middle(), DISTRICTS));
        let has_districts = self.file(Part::Piece(districts)).exists();
        if let Some(known) = known.filter(|known| known.has_districts || !has_districts) {
            return Some(known);
        }
        let packed = match self.town(square).await {
            Ok(packed) => packed,
            Err(error) => {
                tracing::debug!("The addresses of a town are missing: {error:#}");
                return None;
            }
        };
        // That part is large, and it is here as soon as somebody has looked at the town. Until then, the landmarks that a
        // map of the whole region shows are enough.
        let (piece, z) = if has_districts { (districts, DISTRICTS) } else { (Piece::with(square), square.z) };
        let pack = self.piece(piece).await.and_then(|bytes| Ok(Pack::open(bytes)?));
        let pack = pack.inspect_err(|error| tracing::debug!("The landmarks of a town are missing: {error:#}")).ok();
        let read = move || {
            let map = Map::default();
            let landmarks = pack.map(|pack| {
                map.add(piece, pack, usize::MAX);
                landmarks(&map, square, z)
            });
            Some(Around { town: Town::unpack(&packed)?, landmarks: landmarks.unwrap_or_default(), has_districts })
        };
        let town = tokio::task::spawn_blocking(read).await.ok().flatten().map(Arc::new)?;
        let mut towns = towns();
        towns.retain(|(other, _)| *other != square);
        if towns.len() >= READY {
            towns.remove(0);
        }
        towns.push((square, town.clone()));
        Some(town)
    }
}

#[derive(Default)]
struct Towns {
    found: Vec<Found>,
    /// What else was written next to the name of a town, and where that town is.
    named: Vec<(String, Spot)>,
}

/// The towns with this name, and those that the last words name.
fn towns(words: &str, here: Spot) -> Towns {
    let atlas = hub_places::Atlas::open();
    let fold = |text: &str| Folded::new(text).text;
    let mut towns = Towns::default();
    for (rank, (place, latitude, longitude)) in atlas.find(words, 5, fold).into_iter().enumerate() {
        let address = [&place.region, &place.country].into_iter().filter(|part| !part.is_empty()).cloned();
        let address = address.collect::<Vec<_>>().join(", ");
        // Everybody knows a city on the other side of the world, and nobody a village there.
        let size = f64::from(place.inhabitants + 1).log10();
        let away = here.distance(Spot { latitude, longitude }) / 1000.;
        let unknown = (1. - size / 7.).max(0.) * (1. + away / 200.).ln();
        let score = 5. + size * 0.8 - rank as f64 - unknown;
        let kind = if place.inhabitants >= 50_000 { "City" } else { "Town" };
        let place =
            MapPlace { name: place.town, kind: kind.into(), address, latitude, longitude, phone: None, website: None };
        towns.found.push((score, place));
    }
    let parts: Vec<&str> = words.split([',', ' ']).filter(|part| !part.is_empty()).collect();
    // "Storgata 5, 5003 Bergen": the longest name that fits, but something has to be left to look for.
    for count in (1..parts.len().min(5)).rev() {
        let (rest, name) = parts.split_at(parts.len() - count);
        let name = fold(&name.join(" "));
        let mut fits: Vec<_> = atlas.find(&name, 6, fold);
        fits.retain(|(place, ..)| {
            let town = fold(&place.town);
            // With nothing or a country behind it.
            name == town || name.strip_prefix(&town).is_some_and(|rest| rest.starts_with(' '))
        });
        if fits.is_empty() {
            continue;
        }
        // A large city is meant sooner than a village, and one that is near sooner than one far away.
        let weight = |(place, latitude, longitude): &(hub_places::Place, f64, f64)| {
            let away = here.distance(Spot { latitude: *latitude, longitude: *longitude }) / 1000.;
            f64::from(place.inhabitants + 500).ln() - (1. + away / 50.).ln() * 1.5
        };
        fits.sort_by(|a, b| weight(b).total_cmp(&weight(a)));
        let rest = rest.join(" ");
        let named = fits.into_iter().take(1);
        towns.named.extend(named.map(|(_, latitude, longitude)| (rest.clone(), Spot { latitude, longitude })));
        break;
    }
    towns
}

#[derive(Debug, Clone, PartialEq)]
struct Query {
    words: Vec<String>,
}

impl Query {
    fn new(words: &str) -> Self {
        let mut all: Vec<String> = Vec::new();
        for word in Folded::new(words).text.split_whitespace() {
            // "12 b" is the same house as "12b".
            match all.last_mut() {
                Some(last) if is_number(last) && word.len() == 1 && !is_number(word) => last.push_str(word),
                _ => all.push(word.into()),
            }
        }
        Self { words: all }
    }

    fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    fn has_number(&self) -> bool {
        self.words.iter().any(|word| is_number(word))
    }
}

/// Whether it can be the number of a house.
fn is_number(word: &str) -> bool {
    word.starts_with(|first: char| first.is_ascii_digit())
}

/// A name on the map is often a little away from where a business says it is.
const NEAR: f64 = 150.;
/// A ski arena is large, and maps differ in where they write its name.
const AT_A_LANDMARK: f64 = 800.;
/// Whoever clicks further away from a house than this does not mean it.
const AT_A_HOUSE: f64 = 45.;

fn look(town: &Town, spot: Spot, name: &str) -> Option<MapPlace> {
    let house = town.nearest_house(spot).filter(|(_, _, away)| *away < AT_A_HOUSE);
    let Spot { latitude, longitude } = spot;
    let nothing = MapPlace {
        name: String::new(),
        kind: String::new(),
        address: String::new(),
        latitude,
        longitude,
        phone: None,
        website: None,
    };
    if name.is_empty() {
        let (house, street, _) = house?;
        return Some(MapPlace { name: street.with_number(&house.number), address: street.town(), ..nothing });
    }
    let address = house.map(|(house, street, _)| format!("{}, {}", street.with_number(&house.number), street.town()));
    let wanted = Folded::new(name).text;
    let is_it = |business: &&Business| {
        let theirs = Folded::new(&business.name).text;
        !theirs.is_empty()
            && (theirs.contains(&wanted) || wanted.contains(&theirs))
            && spot.distance(business.at.into()) < NEAR
    };
    let away = |business: &&Business| spot.distance(business.at.into());
    let business = town.businesses.iter().filter(is_it).min_by(|a, b| away(a).total_cmp(&away(b)));
    let Some(business) = business else {
        return Some(MapPlace { name: name.into(), address: address?, ..nothing });
    };
    let known = Some(business.address.clone()).filter(|address| !address.is_empty());
    Some(MapPlace {
        name: name.into(),
        kind: business.kind.clone(),
        address: known.or(address).unwrap_or_default(),
        phone: business.phone.clone(),
        website: business.website.clone(),
        ..nothing
    })
}

fn search(around: &Around, query: &Query, here: Spot) -> Vec<Found> {
    let Around { town, landmarks, .. } = around;
    let mut found = Vec::new();
    // What is close counts more. A kilometre is close, and a hundred are not.
    let near = |spot: Spot| -(1. + spot.distance(here) / 1000.).ln() * 0.9;
    for (number, street) in town.streets.iter().enumerate() {
        let Some((score, house)) = fits(street, query) else { continue };
        let houses = town.houses.iter().filter(|house| house.street == number as u32);
        let place = |name: String, kind: &str, spot: Spot| MapPlace {
            name,
            kind: kind.into(),
            address: street.town(),
            latitude: spot.latitude,
            longitude: spot.longitude,
            phone: None,
            website: None,
        };
        let Some(wanted) = house else {
            // The house in the middle of it is somewhere on the street, which the middle of all houses may not be.
            let houses: Vec<_> = houses.collect();
            if let Some(house) = houses.get(houses.len() / 2) {
                let spot = Spot::from(house.at);
                found.push((score + near(spot), place(street.name.clone(), "Street", spot)));
            }
            continue;
        };
        for house in houses {
            let number = Folded::new(&house.number).text.replace(' ', "");
            let exact = if number == wanted { 4. } else { 0. };
            if number.starts_with(&wanted) {
                let spot = Spot::from(house.at);
                let more = (number.len() - wanted.len()) as f64 * 0.3;
                found.push((score + exact - more + near(spot), place(street.with_number(&house.number), "", spot)));
            }
        }
    }
    let mut landmarks: Vec<_> = landmarks.iter().map(|landmark| (landmark, Folded::new(&landmark.name).text)).collect();
    landmarks.retain(|(landmark, name)| fits_name(name, &landmark.kind, "", query).is_some());
    for business in &town.businesses {
        if let Some(score) = fits_business(business, query) {
            // It says more about a landmark than the map does, such as its phone number.
            let name = Folded::new(&business.name).text;
            let is_it = |(landmark, known): &(&Landmark, String)| {
                !landmark.is_area && *known == name && landmark.spot.distance(business.at.into()) < AT_A_LANDMARK
            };
            let landmark = landmarks.iter().position(is_it).map(|place| landmarks.swap_remove(place).0);
            let score = score + landmark.map_or(0., |landmark| landmark.fame);
            let spot = Spot::from(business.at);
            let place = MapPlace {
                name: business.name.clone(),
                kind: business.kind.clone(),
                address: business.address.clone(),
                latitude: spot.latitude,
                longitude: spot.longitude,
                phone: business.phone.clone(),
                website: business.website.clone(),
            };
            found.push((score + near(spot), place));
        }
    }
    for (landmark, name) in landmarks {
        let Some(score) = fits_name(&name, &landmark.kind, "", query) else { continue };
        // Whoever writes only the name of a district means the district.
        let fame = if landmark.is_area { 2. } else { landmark.fame };
        let place = MapPlace {
            name: landmark.name.clone(),
            kind: landmark.kind.clone(),
            address: String::new(),
            latitude: landmark.spot.latitude,
            longitude: landmark.spot.longitude,
            phone: None,
            website: None,
        };
        found.push((score + fame + near(landmark.spot), place));
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(MOST);
    found
}

/// How well a street fits, and the number that is looked for in it.
fn fits(street: &Street, query: &Query) -> Option<(f64, Option<String>)> {
    let name = Folded::new(&street.name).text;
    let town = Folded::new(&street.town()).text;
    let begins = |text: &str, word: &str| text.split_whitespace().any(|part| part.starts_with(word));
    let (mut number, mut hits) = (None, 0);
    for word in &query.words {
        if begins(&name, word) {
            hits += 1;
        } else if is_number(word) && !town.split_whitespace().any(|part| part == word) {
            // One that belongs to nothing else.
            if number.replace(word.clone()).is_some() {
                return None;
            }
        } else if !begins(&town, word) {
            return None;
        }
    }
    let share = f64::from(hits) / name.split_whitespace().count().max(1) as f64;
    let first = query.words.iter().find(|word| !is_number(word));
    let begins = first.is_some_and(|first| name.starts_with(first.as_str()));
    (hits > 0).then(|| (6. + share.min(1.) * 3. + if begins { 1. } else { 0. }, number))
}

fn fits_business(business: &Business, query: &Query) -> Option<f64> {
    let score = fits_name(&Folded::new(&business.name).text, &business.kind, &business.address, query)?;
    let is_known = business.website.is_some() || business.phone.is_some();
    Some(score + if is_known { 0.4 } else { 0. })
}

/// `name` is folded already.
fn fits_name(name: &str, kind: &str, address: &str, query: &Query) -> Option<f64> {
    let kind = Folded::new(kind).text;
    let begins = |text: &str, word: &str| text.split_whitespace().any(|part| part.starts_with(word));
    let mut score = 0.;
    for word in &query.words {
        score += match () {
            () if begins(name, word) => 1.,
            () if begins(&kind, word) => 0.55,
            () if begins(&Folded::new(address).text, word) => 0.3,
            () => return None,
        };
    }
    let all = query.words.join(" ");
    let whole = if name == all { 2. } else { 0. } + if name.starts_with(&all) { 1. } else { 0. };
    Some(4.5 + 3. * score / query.words.len() as f64 + whole)
}

#[cfg(test)]
mod tests {
    use hub_map::{Exact, House};

    use super::*;

    fn town() -> Town {
        let street = |name: &str| Street {
            name: name.into(),
            postcode: "0374".into(),
            city: "Oslo".into(),
            country: "NO".into(),
        };
        let house = |street, number: &str, at| House { street, number: number.into(), at: Exact(59_940_000 + at, 0) };
        Town {
            streets: vec![street("Tuengen allé"), street("Bjørnveien"), street("17. mai-plassen")],
            houses: vec![
                house(0, "12", 0),
                house(0, "12B", 50),
                house(0, "14", 100),
                house(1, "12", 900),
                house(2, "3", 500),
            ],
            businesses: vec![Business {
                name: "Kafé Bjørn".into(),
                kind: "Coffee shop".into(),
                at: Exact(59_940_000, 0),
                address: "Tuengen allé 14".into(),
                phone: None,
                website: None,
            }],
        }
    }

    #[test]
    fn finds_what_people_type() {
        let here = Spot { latitude: 59.94, longitude: 0. };
        let names = |words: &str| {
            let around = Around { town: town(), ..Around::default() };
            search(&around, &Query::new(words), here).into_iter().map(|(_, place)| place.name).collect::<Vec<_>>()
        };
        assert_eq!(names("tuengen alle 12"), ["Tuengen allé 12", "Tuengen allé 12B"]);
        assert_eq!(names("Tuengen allé 12 b, 0374 Oslo"), ["Tuengen allé 12B"]);
        assert_eq!(names("bjornveien"), ["Bjørnveien"]);
        assert_eq!(names("bjorn"), ["Bjørnveien", "Kafé Bjørn"]);
        assert_eq!(names("coffee"), ["Kafé Bjørn"]);
        assert_eq!(names("17 mai plassen 3"), ["17. mai-plassen 3"]);
        assert_eq!(names("nothing like it"), Vec::<String>::new());
    }

    #[test]
    fn what_everybody_knows_comes_first() {
        let landmark = |name: &str, kind: &str, latitude, is_area, fame| {
            let spot = Spot { latitude, longitude: 0. };
            Landmark { name: name.into(), kind: kind.into(), spot, is_area, fame }
        };
        let business = |name: &str, at, phone: Option<&str>| Business {
            name: name.into(),
            kind: "Sports and recreation".into(),
            at: Exact(59_940_000 + at, 0),
            address: String::new(),
            phone: phone.map(Into::into),
            website: None,
        };
        let around = Around {
            town: Town {
                businesses: vec![
                    business("Holmen", 0, Some("1")),
                    business("Holmen Plumbing", 100, Some("2")),
                    business("Holmen Arena", 20_000, Some("3")),
                ],
                ..Town::default()
            },
            landmarks: vec![
                landmark("Holmen arena", "Winter sports", 59.961, false, 3.),
                landmark("Holmen", "Neighborhood", 59.96, true, 2.),
                landmark("Holmen park", "Park", 59.96, false, 2.),
            ],
            has_districts: true,
        };
        let found = search(&around, &Query::new("holmen"), Spot { latitude: 59.95, longitude: 0. });
        let found: Vec<_> = found.iter().map(|(_, place)| (place.name.as_str(), place.kind.as_str())).collect();
        assert_eq!(found[0], ("Holmen", "Neighborhood"));
        assert_eq!(found[1], ("Holmen Arena", "Sports and recreation"));
        assert_eq!(found.last().unwrap().0, "Holmen Plumbing");
        assert_eq!(found.len(), 5);
    }

    #[test]
    fn says_what_is_there() {
        let at = |latitude, name: &str| look(&town(), Spot { latitude, longitude: 0. }, name);
        assert_eq!(at(59.940_01, "").unwrap().name, "Tuengen allé 12");
        assert_eq!(at(59.940_01, "Kafé Bjørn").unwrap().kind, "Coffee shop");
        assert_eq!(at(59.940_01, "Bench").unwrap().address, "Tuengen allé 12, 0374 Oslo");
        assert!(at(59.95, "").is_none());
    }

    #[test]
    fn the_last_words_can_be_a_town() {
        let here = Spot { latitude: 59.94, longitude: 10.7 };
        let towns = towns("Storgata 5, 5003 Bergen", here);
        let (rest, spot) = &towns.named[0];
        assert_eq!((rest.as_str(), spot.latitude.round()), ("Storgata 5 5003", 60.));
        assert!(super::towns("Storgata", here).named.is_empty());
    }

    /// `ATLAS_IN=<folder of the map> cargo test -p hub-atlas first_results -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn first_results_in_oslo() {
        let atlas = Atlas::new(std::env::var("ATLAS_IN").unwrap().into(), None, None).unwrap();
        let here = Spot { latitude: 59.95, longitude: 10.7 };
        for words in
            ["holmenkollen", "frogner", "majorstuen", "vigeland", "oslo s", "kiwi", "museum", "tuengen alle 12"]
        {
            let start = std::time::Instant::now();
            let found = atlas.search(words, here).await;
            println!("{words} ({:?})", start.elapsed());
            for MapPlace { name, kind, address, .. } in found.iter().take(5) {
                println!("    {name} | {kind} | {address}");
            }
        }
        assert_eq!(atlas.search("holmenkollen", here).await[0].kind, "Neighborhood");
    }
}
