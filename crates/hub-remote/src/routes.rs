use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::get,
};
use hub_protocol::{Role, house::PhoneRemote};
use hub_web::{ApiError, Gate, SignedIn};
use uuid::Uuid;

use crate::{RemoteError, Remotes};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    remotes: Remotes,
}

pub fn router(gate: Gate, remotes: Remotes) -> Router {
    Router::new()
        .route("/house/{id}/phone-remote", get(show).post(make).delete(end))
        .with_state(RouterState { gate, remotes })
}

impl From<RemoteError> for ApiError {
    fn from(error: RemoteError) -> Self {
        match error {
            RemoteError::Refused(words) => Self::bad_request(words),
            RemoteError::Plugins(error) => error.into(),
            RemoteError::Door(error) => Self::internal(error),
        }
    }
}

/// Whoever has the code can give it to anybody, also to somebody who doesn't live here.
fn not_for_children(me: &SignedIn) -> Result<(), ApiError> {
    if me.role == Role::Child { Err(ApiError::bad_request("Ask a parent to do this")) } else { Ok(()) }
}

/// The code of a device, or null.
async fn show(
    State(remotes): State<Remotes>,
    me: SignedIn,
    Path(device): Path<Uuid>,
) -> Result<Json<Option<PhoneRemote>>, ApiError> {
    not_for_children(&me)?;
    Ok(Json(remotes.get(device).await?))
}

async fn make(
    State(remotes): State<Remotes>,
    me: SignedIn,
    Path(device): Path<Uuid>,
) -> Result<Json<PhoneRemote>, ApiError> {
    not_for_children(&me)?;
    Ok(Json(remotes.make(device).await?))
}

async fn end(State(remotes): State<Remotes>, me: SignedIn, Path(device): Path<Uuid>) -> Result<StatusCode, ApiError> {
    not_for_children(&me)?;
    remotes.end(device).await;
    Ok(StatusCode::NO_CONTENT)
}
