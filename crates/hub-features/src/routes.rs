use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, put},
};
use hub_protocol::features::{
    EditFeature, FeatureRequest, Features as Overview, FollowIssue, IssueDraft, IssuePage, KnownIssue, NewIssue,
    SettleFeature,
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Features, FeaturesError};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    features: Features,
}

pub fn router(gate: Gate, features: Features) -> Router {
    Router::new()
        .route("/features", get(all).post(add))
        .route("/features/{id}", get(one).put(change).delete(remove))
        .route("/features/{id}/restore", put(restore))
        .route("/features/{id}/state", put(settle))
        .route("/features/{id}/issue", get(draft).post(issue_page).put(follow))
        .route("/features/{id}/similar", get(similar))
        .with_state(RouterState { gate, features })
}

impl From<FeaturesError> for ApiError {
    fn from(error: FeaturesError) -> Self {
        match error {
            FeaturesError::NotFound => Self::not_found(),
            FeaturesError::Refused(words) => Self::refused(words),
            FeaturesError::Home(error) => error.into(),
            FeaturesError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

async fn all(State(features): State<Features>, me: SignedIn) -> Reply<Overview> {
    Ok(Json(features.all((&me).into()).await?))
}

async fn one(State(features): State<Features>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<FeatureRequest> {
    Ok(Json(features.one((&me).into(), id).await?))
}

async fn add(State(features): State<Features>, me: SignedIn, Body(new): Body<EditFeature>) -> Reply<FeatureRequest> {
    Ok(Json(features.add((&me).into(), new).await?))
}

async fn change(
    State(features): State<Features>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(edit): Body<EditFeature>,
) -> Reply<FeatureRequest> {
    Ok(Json(features.change((&me).into(), id, edit).await?))
}

async fn restore(
    State(features): State<Features>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(before): Body<FeatureRequest>,
) -> Reply<FeatureRequest> {
    Ok(Json(features.restore((&me).into(), FeatureRequest { id, ..before }).await?))
}

async fn settle(
    State(features): State<Features>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(SettleFeature { state }): Body<SettleFeature>,
) -> Reply<FeatureRequest> {
    Ok(Json(features.settle((&me).into(), id, state).await?))
}

async fn remove(State(features): State<Features>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    features.remove((&me).into(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn draft(State(features): State<Features>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<IssueDraft> {
    Ok(Json(features.draft((&me).into(), id).await?))
}

async fn issue_page(
    State(features): State<Features>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(issue): Body<NewIssue>,
) -> Reply<IssuePage> {
    // Whoever publishes something has read it.
    if me.is_assistant {
        return Err(ApiError::refused("Only a person can publish something on GitHub"));
    }
    Ok(Json(features.issue_page((&me).into(), id, issue).await?))
}

async fn follow(
    State(features): State<Features>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(FollowIssue { number }): Body<FollowIssue>,
) -> Reply<FeatureRequest> {
    Ok(Json(features.follow((&me).into(), id, number).await?))
}

async fn similar(State(features): State<Features>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Vec<KnownIssue>> {
    Ok(Json(features.similar((&me).into(), id).await?))
}
