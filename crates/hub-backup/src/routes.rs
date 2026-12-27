use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post, put},
};
use hub_protocol::{Backup, BackupOverview, Disk, KeyCheck, MoveFiles, NewBackup, Offer, PlaceConfig, RecoveryKey};
use hub_web::{Administrator, ApiError, Body, Gate, Owner};
use uuid::Uuid;

use crate::{Backups, problem};

type Reply<T> = Result<Json<T>, ApiError>;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    backups: Backups,
}

/// Everything under `/v1` that has to do with backups. Only for administrators.
pub fn router(gate: Gate, backups: Backups) -> Router {
    Router::new()
        .route("/backups", get(overview).post(add))
        .route("/backups/home", put(move_files).delete(turn_around))
        .route("/backups/{id}", delete(remove))
        .route("/backups/{id}/bring-back", post(bring_back))
        .route("/backups/run", post(run))
        .route("/backups/offers", get(offers))
        .route("/backups/disks", get(disks))
        .route("/backups/recovery-key", get(recovery_key).put(check_copy))
        .with_state(RouterState { gate, backups })
}

async fn overview(State(backups): State<Backups>, _: Administrator) -> Reply<BackupOverview> {
    backups.overview().await.map(Json).map_err(ApiError::internal)
}

/// Whatever goes wrong with a place, the owner has to know what it is.
fn about_place(error: &anyhow::Error, place: &PlaceConfig) -> ApiError {
    tracing::warn!("A place for files can't be used: {error:#}");
    ApiError::bad_request(problem(error, place))
}

async fn add(State(backups): State<Backups>, _: Administrator, Body(new): Body<NewBackup>) -> Reply<Backup> {
    let place = new.place.clone();
    backups.add(new).await.map(Json).map_err(|error| about_place(&error, &place))
}

async fn move_files(
    State(backups): State<Backups>,
    _: Administrator,
    Body(to): Body<MoveFiles>,
) -> Result<StatusCode, ApiError> {
    let place = to.place.clone().unwrap_or_else(|| backups.place_of_files());
    backups.move_files(to).await.map_err(|error| about_place(&error, &place))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn turn_around(State(backups): State<Backups>, _: Administrator) -> Result<StatusCode, ApiError> {
    backups.turn_around().await.map_err(|error| about_place(&error, &backups.place_of_files()))?;
    Ok(StatusCode::NO_CONTENT)
}

fn found(found: anyhow::Result<bool>) -> Result<StatusCode, ApiError> {
    if found.map_err(ApiError::internal)? { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found()) }
}

async fn remove(
    State(backups): State<Backups>,
    _: Administrator,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    found(backups.remove(id))
}

async fn bring_back(
    State(backups): State<Backups>,
    _: Administrator,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    found(backups.bring_back(id))
}

async fn run(State(backups): State<Backups>, _: Administrator) -> StatusCode {
    backups.back_up_now();
    StatusCode::ACCEPTED
}

#[derive(serde::Deserialize)]
struct Amount {
    /// As much as there is now, if it is missing.
    bytes: Option<u64>,
}

async fn offers(State(backups): State<Backups>, _: Administrator, Query(amount): Query<Amount>) -> Reply<Vec<Offer>> {
    backups.offers(amount.bytes).await.map(Json).map_err(ApiError::internal)
}

async fn disks(State(backups): State<Backups>, _: Administrator) -> Reply<Vec<Disk>> {
    // A disk that sleeps can take seconds to answer.
    tokio::task::spawn_blocking(move || crate::disks::disks(&backups.0.data))
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .map_err(ApiError::internal)
}

async fn recovery_key(State(backups): State<Backups>, _: Owner) -> Json<RecoveryKey> {
    Json(backups.recovery_key())
}

async fn check_copy(
    State(backups): State<Backups>,
    _: Owner,
    Body(check): Body<KeyCheck>,
) -> Result<StatusCode, ApiError> {
    match backups.check_copy(check.ending.expose()).map_err(ApiError::internal)? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::bad_request("These aren't the last characters of the recovery key")),
    }
}
