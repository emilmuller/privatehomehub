use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{delete, get, post},
};
use hub_protocol::{Backup, BackupOverview, NewBackup, Offer, RecoveryKey, Secret};
use hub_web::{ApiError, Body, Gate, Owner};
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
        .route("/backups/{id}", delete(remove))
        .route("/backups/{id}/bring-back", post(bring_back))
        .route("/backups/run", post(run))
        .route("/backups/offers", get(offers))
        .route("/backups/recovery-key", get(recovery_key))
}

async fn overview(State(backups): State<Backups>, _: Owner) -> Reply<BackupOverview> {
    backups.overview().await.map(Json).map_err(ApiError::internal)
}

async fn add(State(backups): State<Backups>, _: Owner, Body(new): Body<NewBackup>) -> Reply<Backup> {
    // Whatever goes wrong here is about the place, and the owner has to know what it is.
    backups.add(new).await.map(Json).map_err(|error| ApiError::bad_request(format!("{error:#}")))
}

fn found(found: anyhow::Result<bool>) -> Result<StatusCode, ApiError> {
    if found.map_err(ApiError::internal)? { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::not_found()) }
}

async fn remove(State(backups): State<Backups>, _: Owner, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    found(backups.remove(id))
}

async fn bring_back(State(backups): State<Backups>, _: Owner, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    found(backups.bring_back(id))
}

async fn run(State(backups): State<Backups>, _: Owner) -> StatusCode {
    backups.run_now();
    StatusCode::ACCEPTED
}

async fn offers(State(backups): State<Backups>, _: Owner) -> Reply<Vec<Offer>> {
    backups.offers().await.map(Json).map_err(ApiError::internal)
}

async fn recovery_key(State(backups): State<Backups>, _: Owner) -> Json<RecoveryKey> {
    Json(RecoveryKey { key: Secret::new(backups.0.key.reveal().as_str()) })
}
