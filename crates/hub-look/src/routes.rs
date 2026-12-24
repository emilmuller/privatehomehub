use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    routing::{get, put},
};
use hub_protocol::Role;
use hub_themes::{Choice, Theme, Themes};
use hub_web::{ApiError, Body, Gate, SignedIn};
use jiff::Timestamp;
use serde::Deserialize;
use uuid::Uuid;

use crate::{LookError, Looks, Who};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    Looks: FromRef<S>,
{
    Router::new()
        .route("/themes", get(themes).post(make))
        .route("/themes/choice", put(choose))
        .route("/themes/{id}", put(change).delete(delete))
}

impl From<LookError> for ApiError {
    fn from(error: LookError) -> Self {
        match error {
            LookError::NotFound => Self::not_found(),
            LookError::NotYours => Self::refused("Only the person who made this theme or the owner can change it."),
            LookError::Unfit(why) => Self::bad_request(why.to_string()),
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

fn who(me: &SignedIn) -> Who {
    Who { person: me.person_id, is_owner: me.role == Role::Owner }
}

async fn themes(
    State(looks): State<Looks>,
    me: SignedIn,
    Query(here): Query<Where>,
) -> Result<Json<Themes>, ApiError> {
    let zone = hub_dates::time_zone(&here.time_zone).map_err(|error| ApiError::bad_request(error.to_string()))?;
    let today = zone.to_datetime(Timestamp::now()).date();
    Ok(Json(looks.of(me.user_id, today, &zone).await?))
}

async fn choose(
    State(looks): State<Looks>,
    me: SignedIn,
    Body(choice): Body<Choice>,
) -> Result<StatusCode, ApiError> {
    looks.choose(me.user_id, &choice).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn make(State(looks): State<Looks>, me: SignedIn, Body(theme): Body<Theme>) -> Result<Json<Theme>, ApiError> {
    Ok(Json(looks.make(who(&me), theme).await?))
}

async fn change(
    State(looks): State<Looks>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(theme): Body<Theme>,
) -> Result<Json<Theme>, ApiError> {
    Ok(Json(looks.change(who(&me), id, theme).await?))
}

async fn delete(State(looks): State<Looks>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    looks.delete(who(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}
