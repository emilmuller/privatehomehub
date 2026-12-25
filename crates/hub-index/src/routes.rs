use axum::{
    Json, Router,
    extract::{FromRef, State},
    routing::post,
};
use hub_protocol::search::{Find, Finds};
use hub_web::{ApiError, Body, Gate, SignedIn};

use crate::{Index, Reader};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    index: Index,
}

/// What somebody looks for does not belong into an address, because those are written down in too many places.
pub fn router(gate: Gate, index: Index) -> Router {
    Router::new().route("/search", post(search)).with_state(RouterState { gate, index })
}

async fn search(who: SignedIn, State(index): State<Index>, Body(find): Body<Find>) -> Result<Json<Finds>, ApiError> {
    index.search(&Reader::from(&who), &find).await.map(Json).map_err(ApiError::internal)
}
