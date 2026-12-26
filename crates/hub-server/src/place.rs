//! Where the home is. The owner says it once, and everything that depends on it reads it from there: the AI, the
//! calendar, and the light in the picture of the house.

use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hub_home::{Entry, Home, Journal, PrivateHomes, time_zone_at};
use hub_protocol::{
    Audience, ChangePlace, Location, MOST_CLOCKS, NewPlace, PlaceShown, SavePlace, SavedPlace, ShowPlace, ShownIn,
};
use hub_vault::SignedInDevice;
use hub_web::{Administrator, ApiError, SignedIn};
use reqwest::Client;
use serde::Deserialize;
use uuid::Uuid;

use crate::app::App;

pub fn router() -> Router<App> {
    Router::new()
        .route("/home/location", get(location).put(set_location))
        .route("/locations", get(search))
        .route("/places", get(places).post(save_place))
        .route("/places/shown", post(show_location))
        .route("/places/{id}", put(change_place).delete(remove_place))
        .route("/places/{id}/shown", put(show_place))
}

async fn location(State(home): State<Home>, _: SignedIn) -> Result<Json<Option<Location>>, ApiError> {
    Ok(Json(home.location().await?))
}

async fn set_location(
    State(home): State<Home>,
    _: Administrator,
    Json(mut location): Json<Location>,
) -> Result<StatusCode, ApiError> {
    location.address = tidy(&location.address);
    if !location.is_on_earth() || location.address.is_empty() || location.address.len() > 500 {
        return Err(ApiError::bad_request("a location needs an address and coordinates on Earth"));
    }
    location.country = location.country.and_then(|country| country_code(&country));
    home.set_location(&location).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn places(
    State(home): State<Home>,
    State(private): State<PrivateHomes>,
    SignedIn { device: me, .. }: SignedIn,
) -> Result<Json<Vec<SavedPlace>>, ApiError> {
    Ok(Json(all_places(&home, &private, &me).await?))
}

/// Those of the family, and those that only this person or their circles can see, with where this person sees them.
async fn all_places(home: &Home, private: &PrivateHomes, me: &SignedInDevice) -> Result<Vec<SavedPlace>, ApiError> {
    let family = home.places().await?.into_iter().map(|place| (Audience::Home, place));
    let mut found: Vec<_> = family.collect();
    for (audience, own) in private.reach(me.user_id, me.person_id).await? {
        found.extend(own.home.places().await?.into_iter().map(|place| (audience, place)));
    }
    let mine = private.open(me.user_id).await?.home;
    let mut shown = mine.places_shown().await?;
    let mut all = Vec::with_capacity(found.len());
    for (audience, (id, place)) in found {
        let (shown_in, known) = shown.remove(&id).unwrap_or_default();
        let time_zone = match known.filter(|zone| jiff::tz::TimeZone::get(zone).is_ok()) {
            Some(zone) => Some(zone),
            None if shown_in.clock => {
                let zone = time_zone_at(place.latitude, place.longitude).await;
                if let Some(zone) = &zone {
                    mine.keep_time_zone(id, zone).await?;
                }
                zone
            }
            None => None,
        };
        all.push(SavedPlace { id, audience, place, shown_in, time_zone: time_zone.filter(|_| shown_in.clock) });
    }
    all.sort_by_key(|saved| saved.place.name.to_lowercase());
    Ok(all)
}

/// Shows one in the world clock or in Weather, only for whoever asks.
async fn show_place(
    State(home): State<Home>,
    State(private): State<PrivateHomes>,
    SignedIn { device: me, .. }: SignedIn,
    Path(id): Path<Uuid>,
    Json(shown_in): Json<ShownIn>,
) -> Result<StatusCode, ApiError> {
    let all = all_places(&home, &private, &me).await?;
    let place = all.iter().find(|saved| saved.id == id).ok_or_else(ApiError::not_found)?;
    if shown_in.clock && !place.shown_in.clock {
        check_clock(&all, &place.place.location()).await?;
    }
    private.open(me.user_id).await?.home.show_place(id, shown_in).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether the world clock can have this one as well.
async fn check_clock(all: &[SavedPlace], place: &Location) -> Result<(), ApiError> {
    if all.iter().filter(|saved| saved.shown_in.clock).count() >= MOST_CLOCKS {
        let words = format!("The world clock has room for {MOST_CLOCKS} places. Remove one first");
        return Err(ApiError::bad_request(words));
    }
    match time_zone_at(place.latitude, place.longitude).await {
        Some(_) => Ok(()),
        None => Err(ApiError::bad_request("The time zone of this place is unknown")),
    }
}

/// The same for somewhere that somebody searched for. So a town in the world clock is one that they know on the map, in
/// Weather and wherever else they write its name.
async fn show_location(
    State(home): State<Home>,
    State(private): State<PrivateHomes>,
    SignedIn { device: me, .. }: SignedIn,
    Json(ShowPlace { place, shown_in }): Json<ShowPlace>,
) -> Result<Json<PlaceShown>, ApiError> {
    let all = all_places(&home, &private, &me).await?;
    let mut there: Vec<&SavedPlace> = all.iter().filter(|saved| saved.place.is_at(&place)).collect();
    // The one that they see somewhere already comes first, and then their own.
    there.sort_by_key(|saved| (saved.shown_in == ShownIn::default(), saved.audience != Audience::Private));
    let known = there.first().map(|saved| (*saved).clone());
    let is_new = known.is_none();
    if shown_in.clock && !known.as_ref().is_some_and(|known| known.shown_in.clock) {
        check_clock(&all, &place).await?;
    }
    let mine = private.open(me.user_id).await?.home;
    let mut known = match known {
        Some(known) => known,
        None => {
            let Location { latitude, longitude, country, .. } = place.clone();
            let place =
                NewPlace { name: place.town(), address: place.address, latitude, longitude, icon: None, country };
            let place = checked(place)?;
            let id = mine.add_place(&place).await?;
            SavedPlace { id, audience: Audience::Private, place, shown_in: ShownIn::default(), time_zone: None }
        }
    };
    known.shown_in = known.shown_in.and(shown_in);
    mine.show_place(known.id, known.shown_in).await?;
    Ok(Json(PlaceShown { place: known, is_new }))
}

/// As the hub keeps it.
fn checked(place: NewPlace) -> Result<NewPlace, ApiError> {
    let NewPlace { name, address, latitude, longitude, icon, country } = place;
    let (name, icon) = (one_line(&name)?, known_icon(icon)?);
    let country = country.and_then(|country| country_code(&country));
    let place = NewPlace { name, address: tidy(&address), latitude, longitude, icon, country };
    if !place.location().is_on_earth() || place.address.len() > 500 {
        return Err(ApiError::bad_request("a place needs coordinates on Earth"));
    }
    Ok(place)
}

async fn save_place(
    State(home): State<Home>,
    State(private): State<PrivateHomes>,
    SignedIn { device: me, .. }: SignedIn,
    Json(SavePlace { audience, place }): Json<SavePlace>,
) -> Result<Json<SavedPlace>, ApiError> {
    let place = checked(place)?;
    let home = match private.owner(audience, me.user_id, me.person_id)? {
        Some(owner) => private.open(owner).await?.home,
        None => home,
    };
    let id = home.add_place(&place).await?;
    Ok(Json(SavedPlace { id, audience, place, shown_in: ShownIn::default(), time_zone: None }))
}

async fn change_place(
    State(home): State<Home>,
    State(private): State<PrivateHomes>,
    SignedIn { device: me, .. }: SignedIn,
    Path(id): Path<Uuid>,
    Json(ChangePlace { name, icon }): Json<ChangePlace>,
) -> Result<StatusCode, ApiError> {
    let change = ChangePlace { name: one_line(&name)?, icon: known_icon(icon)? };
    for home in homes(home, &private, &me).await? {
        if home.change_place(id, &change).await? {
            return Ok(StatusCode::NO_CONTENT);
        }
    }
    Err(ApiError::not_found())
}

async fn remove_place(
    State(home): State<Home>,
    State(private): State<PrivateHomes>,
    SignedIn { device: me, .. }: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    for home in homes(home, &private, &me).await? {
        if home.remove_place(id).await? {
            return Ok(StatusCode::NO_CONTENT);
        }
    }
    Err(ApiError::not_found())
}

/// Every database that this person may see, the family's first.
async fn homes(home: Home, private: &PrivateHomes, me: &SignedInDevice) -> Result<Vec<Home>, ApiError> {
    let own = private.reach(me.user_id, me.person_id).await?;
    Ok(std::iter::once(home).chain(own.into_iter().map(|(_, own)| own.home)).collect())
}

fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn one_line(name: &str) -> Result<String, ApiError> {
    let name = tidy(name);
    match name.len() {
        1..=200 => Ok(name),
        _ => Err(ApiError::bad_request("a place needs a name")),
    }
}

/// Written in the one way that all apps know, so that they can look it up.
fn known_icon(icon: Option<String>) -> Result<Option<String>, ApiError> {
    let known = |icon: String| match hub_emoji::find(&icon) {
        Some(emoji) => Ok(emoji.as_str().to_owned()),
        None => Err(ApiError::bad_request("an icon must be one emoji, such as ⚽")),
    };
    icon.filter(|icon| !icon.is_empty()).map(known).transpose()
}

#[derive(Deserialize)]
struct Search {
    search: String,
}

async fn search(
    State(map): State<Map>,
    SignedIn { device: me, .. }: SignedIn,
    Query(Search { search }): Query<Search>,
) -> Result<Json<Vec<Location>>, ApiError> {
    Ok(Json(map.find(me.user_id, search.trim()).await?))
}

/// Finds addresses with Photon, which searches OpenStreetMap. It is free for people who only look something up once
/// in a while, which is all a hub ever does.
#[derive(Clone)]
pub struct Map {
    http: Client,
    journal: Journal,
}

const PHOTON: &str = "https://photon.komoot.io";

impl Map {
    pub fn new(journal: Journal) -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent("PrivateHomeHub")
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self { http, journal })
    }

    /// `who` typed these words, and only they see on the page Activity that somebody did.
    async fn find(&self, who: Uuid, words: &str) -> anyhow::Result<Vec<Location>> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let said = Entry::hub("address", "Searched for an address").because("An address was typed");
        self.journal.add(Some(who), said.sent("Photon", "What was typed, without who typed it"));
        let point = coordinates(words);
        let request = match point {
            Some((latitude, longitude)) => {
                self.http.get(format!("{PHOTON}/reverse")).query(&[("lat", latitude), ("lon", longitude)])
            }
            None => self.http.get(format!("{PHOTON}/api")).query(&[("q", words), ("limit", "6")]),
        };
        let found = async { request.send().await?.error_for_status()?.json::<Found>().await }.await;
        let Some((latitude, longitude)) = point else { return Ok(found?.locations()) };
        // Whoever types coordinates knows better than the map where they are. It only adds the words.
        let nearest = found.ok().and_then(|found| found.locations().into_iter().next());
        let (address, country) = match nearest {
            Some(nearest) => (nearest.address, nearest.country),
            None => (format!("{latitude}, {longitude}"), None),
        };
        Ok(vec![Location { address, latitude, longitude, country }])
    }
}

/// `59.91, 10.75`, also with a semicolon or only a space in between.
fn coordinates(words: &str) -> Option<(f64, f64)> {
    let mut numbers = words.split([',', ';', ' ']).map(str::trim).filter(|part| !part.is_empty());
    let point = (numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?);
    let on_earth = (-90.0..=90.0).contains(&point.0) && (-180.0..=180.0).contains(&point.1);
    (numbers.next().is_none() && on_earth).then_some(point)
}

fn country_code(text: &str) -> Option<String> {
    let code = text.trim().to_uppercase();
    (code.len() == 2 && code.bytes().all(|letter| letter.is_ascii_uppercase())).then_some(code)
}

#[derive(Deserialize)]
struct Found {
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    geometry: Geometry,
    properties: Properties,
}

#[derive(Deserialize)]
struct Geometry {
    /// Longitude first.
    coordinates: [f64; 2],
}

#[derive(Deserialize)]
struct Properties {
    /// Such as `house`, `street`, `city` or `state`.
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    street: Option<String>,
    housenumber: Option<String>,
    postcode: Option<String>,
    city: Option<String>,
    county: Option<String>,
    state: Option<String>,
    country: Option<String>,
    countrycode: Option<String>,
}

impl Found {
    /// Puts regions behind a town of the same name. The point of a region is somewhere in the middle of it, which can be
    /// a mountain, while people who write `Las Palmas` mean the town.
    fn towns_first(&mut self) {
        let is = |feature: &Feature, kinds: &[&str]| {
            feature.properties.kind.as_deref().is_some_and(|kind| kinds.contains(&kind))
        };
        let name = |feature: &Feature| feature.properties.name.as_deref().unwrap_or_default().to_lowercase();
        let country = |feature: &Feature| feature.properties.countrycode.clone();
        let towns: Vec<_> =
            self.features.iter().filter(|it| is(it, &["city"])).map(|town| (name(town), country(town))).collect();
        self.features.sort_by_key(|region| {
            is(region, &["county", "state"])
                && towns.iter().any(|(town, there)| town.contains(&name(region)) && *there == country(region))
        });
    }

    fn locations(mut self) -> Vec<Location> {
        self.towns_first();
        let mut locations: Vec<Location> = Vec::new();
        for Feature { geometry: Geometry { coordinates: [longitude, latitude] }, properties } in self.features {
            let country = properties.countrycode.as_deref().and_then(country_code);
            let address = properties.on_one_line(country.as_deref());
            // Several things can stand at the same address.
            if !address.is_empty() && locations.iter().all(|other| other.address != address) {
                locations.push(Location { address, latitude, longitude, country });
            }
        }
        locations
    }
}

impl Properties {
    fn on_one_line(self, country: Option<&str>) -> String {
        const NUMBER_FIRST: [&str; 14] =
            ["AU", "CA", "FR", "GB", "HK", "IE", "IL", "IN", "LU", "MC", "NZ", "SG", "US", "ZA"];
        const POSTCODE_LAST: [&str; 9] = ["AU", "CA", "GB", "IE", "IN", "NZ", "SG", "US", "ZA"];
        let is_in = |countries: &[&str]| country.is_some_and(|country| countries.contains(&country));
        let pair = |first: Option<String>, second: Option<String>| {
            let words: Vec<_> = first.into_iter().chain(second).collect();
            (!words.is_empty()).then(|| words.join(" "))
        };
        let street = match self.street {
            Some(street) if is_in(&NUMBER_FIRST) => pair(self.housenumber, Some(street)),
            Some(street) => pair(Some(street), self.housenumber),
            None => None,
        };
        let town = self.city.or(self.county).filter(|town| Some(town) != self.name.as_ref());
        let town = if is_in(&POSTCODE_LAST) {
            pair(pair(town, self.state), self.postcode)
        } else if town.is_some() || street.is_some() {
            pair(self.postcode, town)
        } else {
            self.state.filter(|state| Some(state) != self.name.as_ref())
        };
        let country = self.country.filter(|country| Some(country) != self.name.as_ref());
        [self.name, street, town, country].into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_town_comes_before_the_region_around_it() {
        let found = |places: &[(&str, &str, &str)]| {
            let feature = |(name, kind, country): &(&str, &str, &str)| {
                serde_json::json!({ "geometry": { "coordinates": [0.0, 0.0] },
                    "properties": { "name": name, "type": kind, "countrycode": country } })
            };
            let features: Vec<_> = places.iter().map(feature).collect();
            let found: Found = serde_json::from_value(serde_json::json!({ "features": features })).unwrap();
            found.locations().into_iter().map(|place| place.address).collect::<Vec<_>>()
        };
        let places = [("Las Palmas", "county", "ES"), ("Las Palmas de Gran Canaria", "city", "ES")];
        assert_eq!(found(&places), ["Las Palmas de Gran Canaria", "Las Palmas"]);
        // Somewhere else, a town with the name changes nothing.
        let places = [("Troms", "county", "NO"), ("Troms", "city", "US"), ("Tromsø", "city", "NO")];
        assert_eq!(found(&places)[0], "Troms");
    }

    #[test]
    fn addresses_look_the_way_people_write_them_there() {
        let found: Found = serde_json::from_str(
            r#"{"type":"FeatureCollection","features":[
                {"type":"Feature","geometry":{"type":"Point","coordinates":[10.75,59.91]},"properties":{"osm_id":1,
                    "street":"Storgata","housenumber":"12","postcode":"0155","city":"Oslo","country":"Norway","countrycode":"NO"}},
                {"type":"Feature","geometry":{"type":"Point","coordinates":[-105.27,40.01]},"properties":{
                    "street":"Pearl Street","housenumber":"1200","postcode":"80302","city":"Boulder","state":"Colorado",
                    "country":"United States","countrycode":"US"}},
                {"type":"Feature","geometry":{"type":"Point","coordinates":[9.54,61.77]},"properties":{
                    "name":"Otta","state":"Innlandet","country":"Norway","countrycode":"NO"}},
                {"type":"Feature","geometry":{"type":"Point","coordinates":[10.75,59.91]},"properties":{
                    "street":"Storgata","housenumber":"12","postcode":"0155","city":"Oslo","country":"Norway","countrycode":"NO"}}
            ]}"#,
        )
        .unwrap();
        let locations = found.locations();
        assert_eq!(
            locations.iter().map(|location| location.address.as_str()).collect::<Vec<_>>(),
            [
                "Storgata 12, 0155 Oslo, Norway",
                "1200 Pearl Street, Boulder Colorado 80302, United States",
                "Otta, Innlandet, Norway",
            ]
        );
        assert_eq!((locations[0].latitude, locations[0].country.as_deref()), (59.91, Some("NO")));
    }

    #[test]
    fn coordinates_are_understood() {
        assert_eq!(coordinates("59.91, 10.75"), Some((59.91, 10.75)));
        assert_eq!(coordinates("-36.85;174.76"), Some((-36.85, 174.76)));
        assert_eq!(coordinates("0155 Oslo"), None);
        assert_eq!(coordinates("95 10"), None);
    }
}
