use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_protocol::screens::{Glances, Look, Screen, Touch};
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Asking, Screens};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    Screens: FromRef<S>,
{
    Router::new()
        .route("/screens", get(list))
        .route("/screens/glances", get(glances))
        .route("/screens/{id}", post(touch).delete(remove))
}

impl From<&SignedIn> for Asking {
    fn from(SignedIn(device): &SignedIn) -> Self {
        Self { user: device.user_id, person: device.person_id }
    }
}

async fn list(State(screens): State<Screens>, who: SignedIn) -> Result<Json<Vec<Screen>>, ApiError> {
    Ok(Json(screens.list((&who).into()).await?))
}

#[derive(Deserialize)]
struct Here {
    time_zone: Option<String>,
}

async fn glances(
    State(screens): State<Screens>,
    who: SignedIn,
    Query(here): Query<Here>,
) -> Result<Json<Glances>, ApiError> {
    Ok(Json(screens.glances((&who).into(), here.time_zone.as_deref()).await?))
}

async fn touch(
    State(screens): State<Screens>,
    who: SignedIn,
    Path(id): Path<Uuid>,
    Body(touch): Body<Touch>,
) -> Result<Json<Look>, ApiError> {
    Ok(Json(screens.touch((&who).into(), id, touch).await?))
}

async fn remove(State(screens): State<Screens>, who: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    screens.remove((&who).into(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}
