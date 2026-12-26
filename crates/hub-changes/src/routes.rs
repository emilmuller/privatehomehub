use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    routing::{get, post},
};
use hub_dates::time_zone;
use hub_protocol::{
    ProblemCode,
    activity::{Activity, Area, Filter, ModelRequest},
    changes::{Change, Changes, Reverted},
};
use hub_web::{ApiError, Gate, SignedIn};
use jiff::Timestamp;
use serde::Deserialize;
use uuid::Uuid;

use crate::{ChangesError, History, Viewer};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    history: History,
}

pub fn router(gate: Gate, history: History) -> Router {
    Router::new()
        .route("/changes", get(all))
        .route("/changes/{id}", get(one))
        .route("/changes/{id}/undo", post(undo))
        .route("/changes/{id}/redo", post(redo))
        .route("/activity", get(activity))
        .route("/activity/{id}/requests", get(requests))
        .route("/activity/requests/{id}", get(request))
        .with_state(RouterState { gate, history })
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
            ChangesError::Elsewhere(error) => Self::internal(error),
        }
    }
}

/// How many changes somebody can ask for by their ids.
const MOST: usize = 200;

type Reply<T> = Result<Json<T>, ApiError>;

#[derive(Deserialize)]
struct AskedChanges {
    time_zone: String,
    before: Option<Timestamp>,
    /// Only these, with commas between them.
    only: Option<String>,
}

async fn all(State(history): State<History>, me: SignedIn, Query(asked): Query<AskedChanges>) -> Reply<Changes> {
    let zone = time_zone(&asked.time_zone).map_err(|error| ApiError::refused(error.to_string()))?;
    let viewer = Viewer::from(&me.device);
    let Some(only) = asked.only else { return Ok(Json(history.all(viewer, asked.before, &zone).await?)) };
    let ids: Vec<Uuid> = only.split(',').filter_map(|id| id.parse().ok()).take(MOST).collect();
    Ok(Json(Changes { changes: history.among(viewer, &ids, &zone).await?, next: None }))
}

#[derive(Deserialize)]
struct Zone {
    time_zone: String,
}

async fn one(
    State(history): State<History>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(asked): Query<Zone>,
) -> Reply<Change> {
    let zone = time_zone(&asked.time_zone).map_err(|error| ApiError::refused(error.to_string()))?;
    Ok(Json(history.one(Viewer::from(&me.device), id, &zone).await?))
}

#[derive(Deserialize)]
struct AskedActivity {
    time_zone: String,
    before: Option<Timestamp>,
    #[serde(default)]
    show: Filter,
    /// Only what happened in this app.
    area: Option<Area>,
}

async fn activity(State(history): State<History>, me: SignedIn, Query(asked): Query<AskedActivity>) -> Reply<Activity> {
    let zone = time_zone(&asked.time_zone).map_err(|error| ApiError::refused(error.to_string()))?;
    Ok(Json(history.activity(Viewer::from(&me.device), asked.before, asked.show, asked.area, &zone).await?))
}

async fn requests(State(history): State<History>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Vec<ModelRequest>> {
    Ok(Json(history.requests(Viewer::from(&me.device), id).await?))
}

async fn request(State(history): State<History>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<ModelRequest> {
    Ok(Json(history.request(Viewer::from(&me.device), id).await?))
}

async fn undo(State(history): State<History>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Reverted> {
    Ok(Json(history.undo(Viewer::from(&me.device), id).await?))
}

async fn redo(State(history): State<History>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Reverted> {
    Ok(Json(history.redo(Viewer::from(&me.device), id).await?))
}
