use axum::{
    Json, Router,
    extract::{FromRef, Path, State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, post},
};
use hub_protocol::house::{ChangePlaying, Play, Playing};
use hub_web::{ApiError, Gate, SignedIn};
use uuid::Uuid;

use crate::{PlayingError, PlayingService, Who};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    service: PlayingService,
}

pub fn router(gate: Gate, service: PlayingService) -> Router {
    Router::new()
        .route("/house/playing", get(all))
        .route("/house/{id}/playing", post(play).patch(change).delete(stop))
        .with_state(RouterState { gate, service })
}

impl From<PlayingError> for ApiError {
    fn from(error: PlayingError) -> Self {
        match error {
            PlayingError::Refused(words) => Self::bad_request(words),
            PlayingError::Files(error) => error.into(),
            PlayingError::Plugins(error) => error.into(),
            PlayingError::Door(error) => Self::internal(error),
        }
    }
}

async fn all(State(service): State<PlayingService>, me: SignedIn) -> Json<Vec<Playing>> {
    Json(service.all(me.user_id))
}

async fn play(
    State(service): State<PlayingService>,
    me: SignedIn,
    Path(device): Path<Uuid>,
    body: Result<Json<Play>, JsonRejection>,
) -> Result<Json<Playing>, ApiError> {
    let who = Who { user: me.user_id, person: me.person_id, is_owner: me.role.is_in_charge() };
    Ok(Json(service.play(who, device, body?.0).await?))
}

async fn change(
    State(service): State<PlayingService>,
    _: SignedIn,
    Path(device): Path<Uuid>,
    body: Result<Json<ChangePlaying>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    service.change(device, body?.0)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stop(
    State(service): State<PlayingService>,
    _: SignedIn,
    Path(device): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    service.stop(device).await?;
    Ok(StatusCode::NO_CONTENT)
}
