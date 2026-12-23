use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    http::StatusCode,
    routing::get,
};
use hub_home::Home;
use hub_live::{Live, To};
use hub_protocol::{
    AllowWeather, Outside, Weather,
    weather::{Forecast, Sky, Strength, WeatherHour},
};
use hub_vault::Vault;
use hub_web::{ApiError, Gate, Owner, SignedIn};
use jiff::Timestamp;
use serde::Deserialize;

use crate::{CALENDARS, WEATHER, WeatherService};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    Home: FromRef<S>,
    Live: FromRef<S>,
    Vault: FromRef<S>,
    WeatherService: FromRef<S>,
{
    Router::new().route("/home/weather", get(outside).put(allow)).route("/weather", get(forecast))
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
    Ok(Json(Outside { allowed, weather: now.map(as_outside) }))
}

async fn allow(
    State(vault): State<Vault>,
    State(live): State<Live>,
    _: Owner,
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
                return Err(ApiError::bad_request("this place is not on Earth"));
            }
            Some((latitude, longitude))
        }
        _ => home.location().await?.map(|location| (location.latitude, location.longitude)),
    };
    let Some((latitude, longitude)) = place else { return Ok(Json(None)) };
    Ok(Json(weather.at(latitude, longitude).await))
}

fn as_outside(now: &WeatherHour) -> Weather {
    let falls = match now.sky.strength {
        Strength::Light => 0.35,
        Strength::Normal => 0.65,
        Strength::Heavy => 1.0,
    };
    let (rain, snow) = match now.sky.kind {
        Sky::Rain => (falls, 0.0),
        Sky::Snow => (0.0, falls),
        Sky::Sleet => (falls / 2.0, falls / 2.0),
        _ => (0.0, 0.0),
    };
    Weather {
        temperature: now.temperature,
        clouds: now.clouds,
        rain,
        snow,
        fog: now.sky.kind == Sky::Fog,
        thunder: now.sky.thunder,
        // Yr does not say. Where it is this warm, none is left.
        snow_on_ground: (now.temperature > 12.0).then_some(false),
    }
}
