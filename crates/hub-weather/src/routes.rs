use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    http::StatusCode,
    routing::get,
};
use hub_home::Home;
use hub_live::{Live, To};
use hub_protocol::{
    AllowWeather, Outside,
    weather::{Forecast, WeatherHour},
};
use hub_vault::Vault;
use hub_web::{Administrator, ApiError, Gate, SignedIn};
use jiff::Timestamp;
use serde::Deserialize;

use crate::{CALENDARS, WEATHER, WeatherService};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    home: Home,
    live: Live,
    vault: Vault,
    weather_service: WeatherService,
}

pub fn router(gate: Gate, home: Home, live: Live, vault: Vault, weather_service: WeatherService) -> Router {
    Router::new()
        .route("/home/weather", get(outside).put(allow))
        .route("/weather", get(forecast))
        .with_state(RouterState { gate, home, live, vault, weather_service })
}

/// What it is like outside at home right now.
async fn outside(
    State(home): State<Home>,
    State(weather): State<WeatherService>,
    _: SignedIn,
) -> Result<Json<Outside>, ApiError> {
    let allowed = weather.is_allowed().await;
    let forecast = match home.location().await?.filter(|_| allowed) {
        Some(location) => weather.at(location.latitude, location.longitude).await,
        None => None,
    };
    let now = forecast.as_ref().and_then(|forecast| forecast.at(Timestamp::now()));
    Ok(Json(Outside { allowed, weather: now.map(WeatherHour::outside) }))
}

async fn allow(
    State(vault): State<Vault>,
    State(live): State<Live>,
    _: Administrator,
    Json(AllowWeather { allowed }): Json<AllowWeather>,
) -> Result<StatusCode, ApiError> {
    vault.allow_weather(allowed).await?;
    live.tell(To::Everyone, WEATHER);
    live.tell(To::Everyone, CALENDARS);
    Ok(StatusCode::NO_CONTENT)
}

/// Without a place, the home.
#[derive(Deserialize)]
struct Place {
    latitude: Option<f64>,
    longitude: Option<f64>,
}

async fn forecast(
    State(home): State<Home>,
    State(weather): State<WeatherService>,
    _: SignedIn,
    Query(place): Query<Place>,
) -> Result<Json<Option<Forecast>>, ApiError> {
    let place = match (place.latitude, place.longitude) {
        (Some(latitude), Some(longitude)) => {
            if !((-90.0..=90.0).contains(&latitude) && (-180.0..=180.0).contains(&longitude)) {
                return Err(ApiError::bad_request("these coordinates are invalid"));
            }
            Some((latitude, longitude))
        }
        _ => home.location().await?.map(|location| (location.latitude, location.longitude)),
    };
    let Some((latitude, longitude)) = place else { return Ok(Json(None)) };
    Ok(Json(weather.at(latitude, longitude).await))
}
