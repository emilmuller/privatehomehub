use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    routing::get,
};
use hub_notice::Here;
use hub_protocol::day::Day;
use hub_web::{ApiError, Gate, SignedIn};

use crate::{DayError, Days};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    Days: FromRef<S>,
{
    Router::new().route("/day", get(day))
}

async fn day(State(days): State<Days>, me: SignedIn, Query(here): Query<Here>) -> Result<Json<Day>, ApiError> {
    Ok(Json(days.day(&here.asked(&me)?).await.map_err(DayError)?))
}
