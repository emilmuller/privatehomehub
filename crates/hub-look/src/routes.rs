use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    http::StatusCode,
    routing::{get, put},
};
use hub_themes::{Choice, Year};
use hub_web::{ApiError, Body, Gate, SignedIn};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{LookError, Looks};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    looks: Looks,
}

pub fn router(gate: Gate, looks: Looks) -> Router {
    Router::new()
        .route("/themes", get(themes))
        .route("/themes/choice", put(choose))
        .with_state(RouterState { gate, looks })
}

impl From<LookError> for ApiError {
    fn from(error: LookError) -> Self {
        match error {
            LookError::NotFound => Self::not_found(),
            LookError::Home(error) => error.into(),
            LookError::Database(error) => error.into(),
        }
    }
}

#[derive(Deserialize)]
struct Where {
    /// Such as `Europe/Oslo`.
    time_zone: String,
}

#[derive(Serialize)]
struct Themes {
    #[serde(flatten)]
    year: Year,
    /// For whoever does not have them, such as the AI. The apps do.
    themes: Vec<Named>,
}

#[derive(Serialize)]
struct Named {
    id: &'static str,
    name: &'static str,
    about: &'static str,
}

async fn themes(State(looks): State<Looks>, me: SignedIn, Query(here): Query<Where>) -> Result<Json<Themes>, ApiError> {
    let zone = hub_dates::time_zone(&here.time_zone).map_err(|error| ApiError::bad_request(error.to_string()))?;
    let today = zone.to_datetime(Timestamp::now()).date();
    let year = looks.of(me.user_id, today, &zone).await?;
    let named = |theme: &hub_themes::Theme| Named { id: theme.id, name: theme.name, about: theme.about };
    Ok(Json(Themes { year, themes: hub_themes::themes().iter().map(named).collect() }))
}

async fn choose(State(looks): State<Looks>, me: SignedIn, Body(choice): Body<Choice>) -> Result<StatusCode, ApiError> {
    looks.choose(me.user_id, &choice).await?;
    Ok(StatusCode::NO_CONTENT)
}
