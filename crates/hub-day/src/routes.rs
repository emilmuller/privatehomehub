use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    routing::get,
};
use hub_notice::Here;
use hub_protocol::day::Day;
use hub_web::{ApiError, Gate, SignedIn};

use crate::{DayError, Days};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    days: Days,
}

pub fn router(gate: Gate, days: Days) -> Router {
    Router::new().route("/day", get(day)).with_state(RouterState { gate, days })
}

async fn day(State(days): State<Days>, me: SignedIn, Query(here): Query<Here>) -> Result<Json<Day>, ApiError> {
    let mut day = days.day(&here.asked(&me)?).await.map_err(DayError)?;
    days.0.setup.notices.keep_for(&me, &mut day.notices);
    Ok(Json(day))
}
