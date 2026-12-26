//! What members who live here can do with an answer of the AI: look into its steps, and use what it made.

use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::header::CONTENT_TYPE,
    response::IntoResponse,
    routing::{get, post},
};
use hub_agent::TouchError;
use hub_home::Asking;
use hub_protocol::{
    activity::ModelRequest,
    ai::ChatStep,
    screens::{Look, Touch},
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::ChatAi;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    chat_ai: ChatAi,
}

pub fn router(gate: Gate, chat_ai: ChatAi) -> Router {
    Router::new()
        .route("/chats/{id}/ai/steps/{call}", get(step))
        .route("/chats/{id}/ai/kept/{kept}", get(kept))
        .route("/chats/{id}/ai/answers/{answer}/request", get(model_request))
        .route("/chats/{id}/ai/pieces/{call}", post(touch_piece))
        .with_state(RouterState { gate, chat_ai })
}

type Result<T> = std::result::Result<Json<T>, ApiError>;

async fn step(State(ai): State<ChatAi>, me: SignedIn, Path((chat, call)): Path<(Uuid, String)>) -> Result<ChatStep> {
    let memory = ai.memory_for(chat, me.user_id).await.ok_or_else(ApiError::not_found)?;
    Ok(Json(ai.0.agents.step_in_room(memory, &call).await?.ok_or_else(ApiError::not_found)?))
}

async fn kept(
    State(ai): State<ChatAi>,
    me: SignedIn,
    Path((chat, kept)): Path<(Uuid, Uuid)>,
) -> std::result::Result<impl IntoResponse, ApiError> {
    let memory = ai.memory_for(chat, me.user_id).await.ok_or_else(ApiError::not_found)?;
    let (media_type, content) = ai.0.agents.kept_in_room(memory, kept).await?.ok_or_else(ApiError::not_found)?;
    Ok(([(CONTENT_TYPE, media_type)], content))
}

async fn model_request(
    State(ai): State<ChatAi>,
    me: SignedIn,
    Path((chat, answer)): Path<(Uuid, Uuid)>,
) -> Result<ModelRequest> {
    let memory = ai.memory_for(chat, me.user_id).await.ok_or_else(ApiError::not_found)?;
    Ok(Json(ai.0.agents.request_in_room(memory, answer).await?.ok_or_else(ApiError::not_found)?))
}

async fn touch_piece(
    State(ai): State<ChatAi>,
    me: SignedIn,
    Path((chat, call)): Path<(Uuid, String)>,
    Body(touch): Body<Touch>,
) -> Result<Look> {
    let memory = ai.memory_for(chat, me.user_id).await.ok_or_else(ApiError::not_found)?;
    let look =
        ai.0.agents.touch_in_room(memory, &call, touch, Asking::from(&me)).await.map_err(|error| match error {
            TouchError::Screen(error) => ApiError::from(error),
            TouchError::Other(error) => ApiError::from(error),
        })?;
    Ok(Json(look.ok_or_else(ApiError::not_found)?))
}
