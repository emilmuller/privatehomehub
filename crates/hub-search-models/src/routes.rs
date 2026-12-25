use axum::{
    Json, Router,
    extract::{FromRef, State},
    routing::{get, post},
};
use hub_protocol::search::{ModelServer, SearchModels, SearchStatus};
use hub_web::{Administrator, ApiError, Body, Gate};

use crate::Models;

/// Everybody searches with these, so only administrators choose them.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    Models: FromRef<S>,
{
    Router::new().route("/search/models", get(status).put(change)).route("/search/models/offers", post(offers))
}

async fn status(State(models): State<Models>, _: Administrator) -> Json<SearchStatus> {
    Json(models.status().await)
}

/// Tries models of other computers first, so this can take a while.
async fn change(
    State(models): State<Models>,
    _: Administrator,
    Body(new): Body<SearchModels>,
) -> Result<Json<SearchStatus>, ApiError> {
    models.change(new).await.map_err(ApiError::refused)?;
    Ok(Json(models.status().await))
}

/// The names of the models that a program at home has.
async fn offers(
    State(models): State<Models>,
    _: Administrator,
    Body(server): Body<ModelServer>,
) -> Result<Json<Vec<String>>, ApiError> {
    models.offers(server).await.map(Json).map_err(ApiError::refused)
}
