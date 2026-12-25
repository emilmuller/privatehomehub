use axum::{
    Json, Router,
    extract::{FromRef, State},
    routing::post,
};
use hub_protocol::search::{Entry, Find, Finds, Named};
use hub_web::{ApiError, Body, Gate, SignedIn};

use crate::{Index, Key, Reader};

/// What somebody looks for does not belong into an address, because those are written down in too many places.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    Index: FromRef<S>,
{
    Router::new().route("/search", post(search)).route("/search/entry", post(entry))
}

async fn search(who: SignedIn, State(index): State<Index>, Body(find): Body<Find>) -> Result<Json<Finds>, ApiError> {
    index.search(&Reader::from(&who), &find).await.map(Json).map_err(ApiError::internal)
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
