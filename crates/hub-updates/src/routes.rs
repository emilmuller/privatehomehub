use std::sync::Arc;

use axum::{
    Json, Router,
    body::Body,
    extract::{FromRef, Path, State},
    http::{StatusCode, header::CONTENT_LENGTH},
    response::IntoResponse,
    routing::{get, post, put},
};
use hub_protocol::{
    ProblemCode,
    updates::{AutomaticUpdates, Updates as Overview},
};
use hub_release::{Error, Part, Sealed};
use hub_web::{Administrator, ApiError, Gate};

use crate::{Updates, apps::File};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    updates: Updates,
}

/// For the owner, who decides about the hub.
pub fn router(gate: Gate, updates: Updates) -> Router {
    Router::new()
        .route("/hub/updates", get(overview))
        .route("/hub/updates/automatic", put(set_automatic))
        .route("/hub/updates/look", post(look))
        .route("/hub/updates/install", post(install))
        .with_state(RouterState { gate, updates })
}

/// For every app, also before anybody has signed in: an app that is too old to sign in has to be able to get its new
/// version. Everything here is public anyway. **These never change**, because old apps know no others.
pub fn open_router(updates: Updates) -> Router {
    Router::new()
        .route("/app/release", get(release))
        .route("/app/package/{target}", get(app))
        .route("/app/extra/{fingerprint}", get(extra))
        .route("/helper/package/{target}", get(helper))
        .with_state(updates)
}

async fn overview(State(updates): State<Updates>, _: Administrator) -> Json<Overview> {
    Json(updates.overview())
}

async fn set_automatic(
    State(updates): State<Updates>,
    _: Administrator,
    Json(AutomaticUpdates { on }): Json<AutomaticUpdates>,
) -> Result<StatusCode, ApiError> {
    updates.set_automatic(on).map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn look(State(updates): State<Updates>, _: Administrator) -> Result<Json<Overview>, ApiError> {
    updates.look().await.map_err(|error| ApiError::refused(format!("{error:#}")))?;
    Ok(Json(updates.overview()))
}

/// Answers at once. How it goes on is in the overview, and in the end the hub is gone for a moment.
async fn install(State(updates): State<Updates>, _: Administrator) -> StatusCode {
    tokio::spawn(async move {
        if let Err(error) = updates.install().await {
            tracing::warn!("The update did not begin: {error:#}");
        }
    });
    StatusCode::ACCEPTED
}

async fn release(State(updates): State<Updates>) -> Result<Json<Sealed>, ApiError> {
    updates.for_apps().await.map(Json).map_err(|error| problem(error.into()))
}

async fn app(State(updates): State<Updates>, Path(target): Path<String>) -> Result<impl IntoResponse, ApiError> {
    updates.package_for(Part::App, &target).await.map(sent).map_err(problem)
}

async fn helper(State(updates): State<Updates>, Path(target): Path<String>) -> Result<impl IntoResponse, ApiError> {
    updates.package_for(Part::Helper, &target).await.map(sent).map_err(problem)
}

async fn extra(State(updates): State<Updates>, Path(fingerprint): Path<String>) -> Result<impl IntoResponse, ApiError> {
    updates.extra_for(&fingerprint).await.map(sent).map_err(problem)
}

fn sent(File { size, pieces }: File) -> impl IntoResponse {
    ([(CONTENT_LENGTH, size)], Body::from_stream(pieces))
}

fn problem(error: Arc<Error>) -> ApiError {
    match &*error {
        Error::Nothing | Error::NothingForThisSystem | Error::NotGenuine => ApiError::not_found(),
        Error::Web(error) => {
            tracing::warn!(%error, "the hub cannot get the app for a device");
            ApiError::new(ProblemCode::Away, "The hub can't download this right now")
        }
        _ => ApiError::internal(error),
    }
}
