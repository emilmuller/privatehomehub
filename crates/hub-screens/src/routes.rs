use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::{
        StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE},
    },
    response::IntoResponse,
    routing::{get, post},
};
use hub_protocol::{
    customize::{ArrangedPage, Arrangement, Customization, Customize},
    screens::{Glances, Look, Screen, Touch, Widget},
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Maker, ScreenError, Screens};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    screens: Screens,
}

pub fn router(gate: Gate, screens: Screens) -> Router {
    Router::new()
        .route("/screens", get(list))
        .route("/screens/glances", get(glances))
        .route("/screens/widgets", get(widgets))
        .route("/screens/showing/{thing}", get(showing))
        .route("/screens/{id}", post(touch).delete(remove))
        .route("/libraries/{bundle}/{file}", get(library))
        .route("/arrangement", get(arrangement))
        .route("/arrangement/pages", get(pages))
        .route("/customizations", get(customizations).post(customize))
        .route("/customizations/{id}/undo", post(undo))
        .route("/customizations/{id}/restore", post(restore))
        .with_state(RouterState { gate, screens })
}

async fn list(State(screens): State<Screens>, who: SignedIn) -> Result<Json<Vec<Screen>>, ApiError> {
    Ok(Json(screens.list((&who).into()).await?))
}

/// The page on which people find something from the database.
async fn showing(
    State(screens): State<Screens>,
    who: SignedIn,
    Path(thing): Path<Uuid>,
) -> Result<Json<Option<Uuid>>, ApiError> {
    Ok(Json(screens.showing((&who).into(), thing).await?))
}

/// A file that a program on the device imports. It never changes, because its address says what is in it.
async fn library(
    State(screens): State<Screens>,
    _: SignedIn,
    Path((bundle, file)): Path<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let file = screens.libraries.file(&bundle, &file).await.map_err(ScreenError::from)?;
    let headers =
        [(CONTENT_TYPE, "text/javascript; charset=utf-8"), (CACHE_CONTROL, "private, max-age=31536000, immutable")];
    Ok((headers, file.ok_or(ScreenError::NotFound)?))
}

#[derive(Deserialize)]
struct Here {
    time_zone: Option<String>,
}

async fn glances(
    State(screens): State<Screens>,
    who: SignedIn,
    Query(here): Query<Here>,
) -> Result<Json<Glances>, ApiError> {
    Ok(Json(screens.glances((&who).into(), here.time_zone.as_deref()).await?))
}

async fn widgets(
    State(screens): State<Screens>,
    who: SignedIn,
    Query(here): Query<Here>,
) -> Result<Json<Vec<Widget>>, ApiError> {
    Ok(Json(screens.widgets((&who).into(), here.time_zone.as_deref()).await?))
}

async fn touch(
    State(screens): State<Screens>,
    who: SignedIn,
    Path(id): Path<Uuid>,
    Body(touch): Body<Touch>,
) -> Result<Json<Look>, ApiError> {
    Ok(Json(screens.touch((&who).into(), id, touch).await?))
}

async fn remove(State(screens): State<Screens>, who: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    screens.remove((&who).into(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Whose {
    /// Leaves out what this person has changed for themselves.
    #[serde(default)]
    for_everyone: bool,
}

async fn arrangement(
    State(screens): State<Screens>,
    who: SignedIn,
    Query(whose): Query<Whose>,
) -> Result<Json<Arrangement>, ApiError> {
    let arrangement = match whose.for_everyone {
        true => screens.arrangement_of_everyone().await?,
        false => screens.arrangement((&who).into()).await?,
    };
    Ok(Json(arrangement))
}

async fn pages(State(screens): State<Screens>, who: SignedIn) -> Result<Json<Vec<ArrangedPage>>, ApiError> {
    Ok(Json(screens.pages((&who).into()).await?))
}

fn maker(who: &SignedIn) -> Maker {
    Maker { person: Some(who.person_id), assistant: who.is_assistant }
}

fn is_administrator(who: &SignedIn) -> bool {
    who.role.is_in_charge()
}

async fn customizations(State(screens): State<Screens>, who: SignedIn) -> Result<Json<Vec<Customization>>, ApiError> {
    Ok(Json(screens.customizations((&who).into()).await?))
}

async fn customize(
    State(screens): State<Screens>,
    who: SignedIn,
    Body(wanted): Body<Customize>,
) -> Result<Json<Customization>, ApiError> {
    Ok(Json(screens.customize((&who).into(), maker(&who), is_administrator(&who), wanted).await?))
}

async fn undo(State(screens): State<Screens>, who: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    screens.settle((&who).into(), maker(&who), is_administrator(&who), id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore(State(screens): State<Screens>, who: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    screens.settle((&who).into(), maker(&who), is_administrator(&who), id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}
