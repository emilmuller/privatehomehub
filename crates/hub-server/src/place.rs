//! Where the home is. The owner says it once, and everything that depends on it reads it from there: the AI, the
//! calendar, and the light in the picture of the house.

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::get,
};
use hub_home::Home;
use hub_protocol::Location;
use hub_web::{Administrator, ApiError, SignedIn};
use reqwest::Client;
use serde::Deserialize;

use crate::app::App;

pub fn router() -> Router<App> {
    Router::new().route("/home/location", get(location).put(set_location)).route("/locations", get(search))
}

async fn location(State(home): State<Home>, _: SignedIn) -> Result<Json<Option<Location>>, ApiError> {
    Ok(Json(home.location().await?))
}

async fn set_location(
    State(home): State<Home>,
    _: Administrator,
    Json(mut location): Json<Location>,
) -> Result<StatusCode, ApiError> {
    location.address = location.address.split_whitespace().collect::<Vec<_>>().join(" ");
    if !location.is_on_earth() || location.address.is_empty() || location.address.len() > 500 {
        return Err(ApiError::bad_request("a location needs an address and coordinates on Earth"));
    }
    location.country = location.country.and_then(|country| country_code(&country));
    home.set_location(&location).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Search {
    search: String,
}

async fn search(
    State(map): State<Map>,
    _: SignedIn,
    Query(Search { search }): Query<Search>,
) -> Result<Json<Vec<Location>>, ApiError> {
    Ok(Json(map.find(search.trim()).await?))
}

/// Finds addresses with Photon, which searches OpenStreetMap. It is free for people who only look something up once
/// in a while, which is all a hub ever does.
#[derive(Clone)]
pub struct Map(Arc<Client>);

const PHOTON: &str = "https://photon.komoot.io";

impl Map {
    pub fn new() -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent("PrivateHomeHub")
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self(Arc::new(http)))
    }

    async fn find(&self, words: &str) -> anyhow::Result<Vec<Location>> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let point = coordinates(words);
        let request = match point {
            Some((latitude, longitude)) => {
                self.0.get(format!("{PHOTON}/reverse")).query(&[("lat", latitude), ("lon", longitude)])
            }
            None => self.0.get(format!("{PHOTON}/api")).query(&[("q", words), ("limit", "6")]),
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
