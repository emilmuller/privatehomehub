use axum::{
    Json, Router,
    extract::{FromRef, FromRequestParts, Path, State},
    http::{StatusCode, request::Parts},
    routing::{get, post},
};
use hub_protocol::{
    Role,
    house::{
        AskPreview, Automation, AutomationInside, CheckAutomation, CheckedAutomation, Preview, SaveAutomation,
        SavedAutomation, UseDevice,
    },
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Automations, RulesError, Saved, Who};

#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    automations: Automations,
}

pub fn router(gate: Gate, automations: Automations) -> Router {
    Router::new()
        .route("/house/automations", get(list).post(save))
        .route("/house/automations/check", post(check))
        .route("/house/automations/preview", post(preview))
        .route("/house/automations/{id}", get(one).delete(remove))
        .route("/house/automations/{id}/devices/{device}/do", post(use_own))
        .route("/house/automations/versions/{id}/restore", post(restore))
        .with_state(RouterState { gate, automations })
}

impl From<RulesError> for ApiError {
    fn from(error: RulesError) -> Self {
        match error {
            RulesError::NotFound => Self::not_found(),
            RulesError::Refused(why) => Self::refused(why),
            RulesError::Plugins(error) => error.into(),
            other => Self::internal(other),
        }
    }
}

/// Whoever asks, with what they see.
struct Asks(Who);

impl FromRequestParts<RouterState> for Asks {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &RouterState) -> Result<Self, ApiError> {
        let me = SignedIn::from_request_parts(parts, state).await?;
        let is_child = me.role == Role::Child;
        Ok(Self(state.automations.somebody(me.user_id, me.person_id, is_child, me.is_assistant).await?))
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

async fn list(State(all): State<Automations>, Asks(who): Asks) -> Reply<Vec<Automation>> {
    Ok(Json(all.list(&who).await?))
}

async fn one(State(all): State<Automations>, Asks(who): Asks, Path(id): Path<Uuid>) -> Reply<AutomationInside> {
    Ok(Json(all.look(&who, id).await?))
}

async fn check(
    State(all): State<Automations>,
    Asks(who): Asks,
    Body(check): Body<CheckAutomation>,
) -> Reply<CheckedAutomation> {
    Ok(Json(all.check(&who, &check).await?))
}

async fn preview(State(all): State<Automations>, Asks(who): Asks, Body(ask): Body<AskPreview>) -> Reply<Preview> {
    Ok(Json(all.preview(&who, &ask).await?))
}

async fn save(
    State(all): State<Automations>,
    Asks(who): Asks,
    Body(new): Body<SaveAutomation>,
) -> Reply<SavedAutomation> {
    let Saved { automation, checked, .. } = all.save(&who, new).await?;
    Ok(Json(SavedAutomation { automation, checked }))
}

async fn remove(State(all): State<Automations>, Asks(who): Asks, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    all.remove(&who, id, "Deleted").await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn use_own(
    State(all): State<Automations>,
    Asks(who): Asks,
    Path((id, device)): Path<(Uuid, Uuid)>,
    Body(does): Body<UseDevice>,
) -> Result<StatusCode, ApiError> {
    all.use_own(&who, id, device, does).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore(State(all): State<Automations>, Asks(who): Asks, Path(version): Path<Uuid>) -> Reply<Automation> {
    Ok(Json(all.restore(&who, version).await?))
}
