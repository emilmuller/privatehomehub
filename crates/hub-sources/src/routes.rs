use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_protocol::sources::{ChangeSource, NewSource, Source};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Sources, SourcesError, Who};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    sources: Sources,
}

pub fn router(gate: Gate, sources: Sources) -> Router {
    Router::new()
        .route("/sources", get(list).post(add))
        .route("/sources/{id}", post(change).delete(remove))
        .route("/sources/{id}/look", post(look))
        .with_state(RouterState { gate, sources })
}

impl From<SourcesError> for ApiError {
    fn from(error: SourcesError) -> Self {
        match error {
            SourcesError::NotFound => Self::not_found(),
            SourcesError::Refused(why) => Self::refused(why),
            other => Self::internal(other),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

fn who(me: &SignedIn) -> Who {
    Who { user: me.user_id, person: me.person_id }
}

async fn list(State(sources): State<Sources>, me: SignedIn) -> Reply<Vec<Source>> {
    Ok(Json(sources.list(who(&me)).await?))
}

async fn add(State(sources): State<Sources>, me: SignedIn, Body(new): Body<NewSource>) -> Reply<Source> {
    Ok(Json(sources.add(who(&me), new).await?))
}

async fn change(
    State(sources): State<Sources>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeSource>,
) -> Reply<Source> {
    Ok(Json(sources.change(who(&me), id, change).await?))
}

async fn look(State(sources): State<Sources>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    sources.look_now(who(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(State(sources): State<Sources>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    sources.remove(who(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}
