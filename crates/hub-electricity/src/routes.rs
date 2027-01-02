use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    http::StatusCode,
    routing::{get, put},
};
use hub_protocol::electricity::{ContractChoices, Electricity, ElectricityUse, HomeMeter, SaveContract};
use hub_web::{Administrator, ApiError, Gate, SignedIn};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

use crate::ElectricityService;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    service: ElectricityService,
}

pub fn router(gate: Gate, service: ElectricityService) -> Router {
    Router::new()
        .route("/electricity", get(prices).put(save).delete(forget))
        .route("/electricity/choices", get(choices))
        .route("/electricity/use", get(used))
        .route("/electricity/meter", put(set_meter))
        .with_state(RouterState { gate, service })
}

/// Without times, from yesterday on as far as the prices are known.
#[derive(Deserialize)]
struct Between {
    from: Option<Timestamp>,
    until: Option<Timestamp>,
}

async fn prices(
    State(service): State<ElectricityService>,
    _: SignedIn,
    Query(Between { from, until }): Query<Between>,
) -> Json<Electricity> {
    let from = from.unwrap_or_else(|| Timestamp::now() - SignedDuration::from_hours(48));
    Json(service.prices(from, until.unwrap_or(Timestamp::MAX)))
}

async fn save(
    State(service): State<ElectricityService>,
    _: Administrator,
    Json(contract): Json<SaveContract>,
) -> Result<StatusCode, ApiError> {
    service.save(contract).await.map_err(ApiError::refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn forget(State(service): State<ElectricityService>, _: Administrator) -> StatusCode {
    service.forget();
    StatusCode::NO_CONTENT
}

async fn choices(State(service): State<ElectricityService>, _: SignedIn) -> Result<Json<ContractChoices>, ApiError> {
    Ok(Json(service.choices().await?))
}

async fn set_meter(
    State(service): State<ElectricityService>,
    _: Administrator,
    Json(meter): Json<HomeMeter>,
) -> Result<StatusCode, ApiError> {
    service.set_meter(meter).await.map_err(ApiError::refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Without times, the last 24 hours.
#[derive(Deserialize)]
struct Time {
    from: Option<Timestamp>,
    until: Option<Timestamp>,
    /// Into how many parts of the same length it's divided.
    columns: Option<u32>,
}

async fn used(
    State(service): State<ElectricityService>,
    _: SignedIn,
    Query(Time { from, until, columns }): Query<Time>,
) -> Result<Json<ElectricityUse>, ApiError> {
    let until = until.unwrap_or_else(Timestamp::now);
    let from = from.unwrap_or_else(|| until - SignedDuration::from_hours(24));
    if until <= from {
        return Err(ApiError::bad_request("until has to be after from"));
    }
    Ok(Json(service.used(from, until, columns.unwrap_or(1)).await?))
}
