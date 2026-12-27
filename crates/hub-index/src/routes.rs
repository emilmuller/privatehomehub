use axum::{
    Json, Router,
    extract::{FromRef, State},
    routing::post,
};
use hub_protocol::search::{Closest, Entry, Find, Finds, Named};
use hub_web::{ApiError, Body, Gate, SignedIn};

use crate::{Index, Key, Reader};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    index: Index,
}

/// What somebody looks for does not belong into an address, because those are written down in too many places.
pub fn router(gate: Gate, index: Index) -> Router {
    let routes = Router::new()
        .route("/search", post(search))
        .route("/search/closest", post(closest))
        .route("/search/entry", post(entry));
    routes.with_state(RouterState { gate, index })
}

async fn search(who: SignedIn, State(index): State<Index>, Body(find): Body<Find>) -> Result<Json<Finds>, ApiError> {
    index.search(&Reader::from(&who), &find).await.map(Json).map_err(ApiError::internal)
}

async fn closest(
    _: SignedIn,
    State(index): State<Index>,
    Body(Closest { text, among }): Body<Closest>,
) -> Result<Json<Vec<f32>>, ApiError> {
    index.closest(text, among).await.map(Json).map_err(ApiError::internal)
}

/// All that the hub can tell about one thing, for whatever has no page of its own in the app.
async fn entry(
    who: SignedIn,
    State(index): State<Index>,
    Body(Named { source, id }): Body<Named>,
) -> Result<Json<Entry>, ApiError> {
    let entry = index.entry(&Reader::from(&who), &Key::new(source, id)).await.map_err(ApiError::internal)?;
    entry.map(Json).ok_or_else(ApiError::not_found)
}
