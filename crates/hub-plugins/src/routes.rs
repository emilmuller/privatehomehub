use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, patch, post},
};
use hub_protocol::{
    house::{ChangeDevice, Device, UseDevice},
    plugins::{BuildPlugin, ChangePlugin, NewPlugin, PluginProgram, Plugins as List, Step},
};
use hub_web::{Administrator, ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Plugins, PluginsError};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    plugins: Plugins,
}

pub fn router(gate: Gate, plugins: Plugins) -> Router {
    Router::new()
        .route("/house", get(house))
        .route("/house/{id}", patch(change_device))
        .route("/house/{id}/do", post(use_device))
        .route("/plugins", get(list).post(add))
        .route("/plugins/build", post(build))
        .route("/plugins/{id}", post(change).delete(remove))
        .route("/plugins/{id}/program", get(program))
        .with_state(RouterState { gate, plugins })
}

impl From<PluginsError> for ApiError {
    fn from(error: PluginsError) -> Self {
        match error {
            PluginsError::NotFound => Self::not_found(),
            PluginsError::Refused(why) => Self::refused(why),
            PluginsError::Program(why) => Self::bad_request(why),
            other => Self::internal(other),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

async fn house(State(plugins): State<Plugins>, _: SignedIn) -> Reply<Vec<Device>> {
    Ok(Json(plugins.devices().await?))
}

async fn change_device(
    State(plugins): State<Plugins>,
    _: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeDevice>,
) -> Reply<Device> {
    Ok(Json(plugins.change_device(id, change).await?))
}

async fn use_device(
    State(plugins): State<Plugins>,
    _: SignedIn,
    Path(id): Path<Uuid>,
    Body(does): Body<UseDevice>,
) -> Result<StatusCode, ApiError> {
    plugins.use_device(id, does.command, does.confirmed).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list(State(plugins): State<Plugins>, _: Administrator) -> Reply<List> {
    Ok(Json(plugins.list().await))
}

async fn add(State(plugins): State<Plugins>, me: Administrator, Body(new): Body<NewPlugin>) -> Reply<Step> {
    Ok(Json(plugins.add(me.0.user_id, new).await?))
}

async fn build(State(plugins): State<Plugins>, me: Administrator, Body(new): Body<BuildPlugin>) -> Reply<Step> {
    Ok(Json(plugins.build(me.0.user_id, new).await?))
}

async fn change(
    State(plugins): State<Plugins>,
    _: Administrator,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangePlugin>,
) -> Reply<Step> {
    Ok(Json(plugins.change(id, change).await?))
}

async fn remove(
    State(plugins): State<Plugins>,
    _: Administrator,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    plugins.remove(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn program(State(plugins): State<Plugins>, _: Administrator, Path(id): Path<Uuid>) -> Reply<PluginProgram> {
    Ok(Json(plugins.program(id).await?))
}
