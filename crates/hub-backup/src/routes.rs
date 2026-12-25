use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post, put},
};
use hub_protocol::{Backup, BackupOverview, Disk, MoveFiles, NewBackup, Offer, RecoveryKey, Secret};
use hub_web::{Administrator, ApiError, Body, Gate, Owner};
use uuid::Uuid;

use crate::Backups;

type Reply<T> = Result<Json<T>, ApiError>;

/// Everything under `/v1` that has to do with backups. Only for the owner of the hub.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Backups: FromRef<S>,
    Gate: FromRef<S>,
{
    Router::new()
        .route("/backups", get(overview).post(add))
        .route("/backups/home", put(move_files).delete(turn_around))
        .route("/backups/{id}", delete(remove))
        .route("/backups/{id}/bring-back", post(bring_back))
        .route("/backups/run", post(run))
        .route("/backups/offers", get(offers))
        .route("/backups/disks", get(disks))
        .route("/backups/recovery-key", get(recovery_key))
}

async fn overview(State(backups): State<Backups>, _: Administrator) -> Reply<BackupOverview> {
    backups.overview().await.map(Json).map_err(ApiError::internal)
}

async fn add(State(backups): State<Backups>, _: Administrator, Body(new): Body<NewBackup>) -> Reply<Backup> {
    // Whatever goes wrong here is about the place, and the owner has to know what it is.
    backups.add(new).await.map(Json).map_err(|error| ApiError::bad_request(format!("{error:#}")))
}

async fn move_files(
    State(backups): State<Backups>,
    _: Administrator,
    Body(to): Body<MoveFiles>,
) -> Result<StatusCode, ApiError> {
    // As above.
    backups.move_files(to).await.map_err(|error| ApiError::bad_request(format!("{error:#}")))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn turn_around(State(backups): State<Backups>, _: Administrator) -> Result<StatusCode, ApiError> {
    backups.turn_around().await.map_err(|error| ApiError::bad_request(format!("{error:#}")))?;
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
    backups.run_now();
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
    Json(RecoveryKey { key: Secret::new(backups.0.key.reveal().as_str()) })
}
