use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    routing::{get, post},
};
use hub_dates::time_zone;
use hub_protocol::{
    ProblemCode,
    changes::{Changes, Reverted},
};
use hub_web::{ApiError, Gate, SignedIn};
use jiff::Timestamp;
use serde::Deserialize;
use uuid::Uuid;

use crate::{ChangesError, History, Viewer};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
    History: FromRef<S>,
{
    Router::new()
        .route("/changes", get(all))
        .route("/changes/{id}/undo", post(undo))
        .route("/changes/{id}/redo", post(redo))
}

impl From<ChangesError> for ApiError {
    fn from(error: ChangesError) -> Self {
        match error {
            ChangesError::NotFound => Self::not_found(),
            ChangesError::Refused(words) => Self::refused(words),
            ChangesError::NotAllowed => {
                Self::new(ProblemCode::NotAllowed, "Only administrators can undo what others changed")
            }
            ChangesError::Home(error) => error.into(),
            ChangesError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

#[derive(Deserialize)]
struct Asked {
    time_zone: String,
    before: Option<Timestamp>,
}

async fn all(State(history): State<History>, me: SignedIn, Query(asked): Query<Asked>) -> Reply<Changes> {
    let zone = time_zone(&asked.time_zone).map_err(|error| ApiError::refused(error.to_string()))?;
    Ok(Json(history.all(Viewer::from(&me.device), asked.before, &zone).await?))
}

async fn undo(State(history): State<History>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Reverted> {
    Ok(Json(history.undo(Viewer::from(&me.device), id).await?))
}

async fn redo(State(history): State<History>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Reverted> {
    Ok(Json(history.redo(Viewer::from(&me.device), id).await?))
}
