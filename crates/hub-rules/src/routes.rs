use axum::{
    Json, Router,
    body::Body as Content,
    extract::{DefaultBodyLimit, FromRef, FromRequestParts, Path, Query, State},
    http::{StatusCode, request::Parts},
    routing::{delete, get, patch, post, put},
};
use hub_protocol::{
    Role,
    house::{
        AskPreview, Automation, AutomationInside, AutomationTest, CheckAutomation, CheckedAutomation, FinishImport,
        HomeScene, ImportState, InBackup, NewImport, Preview, RoomHeating, SaveAutomation, SavedAutomation,
        SetRoomHeating, SetScene, SetSchedule, UseDevice, WaitingAutomation, WeekSchedule,
    },
};
use hub_web::{Administrator, ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Automations, RulesError, Saved, Who};

#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    automations: Automations,
}

pub fn router(gate: Gate, automations: Automations) -> Router {
    Router::new()
        .route("/house/import", post(begin_import))
        .route("/house/import/{id}", patch(receive_import).delete(cancel_import))
        .route("/house/import/{id}/look", post(look_into_import))
        .route("/house/import/{id}/finish", post(finish_import))
        // The pieces are as large as the app makes them.
        .layer(DefaultBodyLimit::disable())
        .route("/house/heating", get(heating))
        .route("/house/rooms/{id}/heating", put(heat))
        .route("/house/scenes", get(scenes).post(add_scene))
        .route("/house/scenes/{id}", put(change_scene))
        .route("/house/schedules", get(schedules).post(add_schedule))
        .route("/house/schedules/{id}", put(change_schedule))
        .route("/house/automations/old", get(waiting))
        .route("/house/automations/old/{id}", delete(dismiss))
        .route("/house/automations/old/{id}/set-up", post(set_up))
        .route("/house/automations", get(list).post(save))
        .route("/house/automations/check", post(check))
        .route("/house/automations/preview", post(preview))
        .route("/house/automations/{id}", get(one).delete(remove))
        .route("/house/automations/{id}/tests", get(tests))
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

/// Runs the tests that are in its code.
async fn tests(State(all): State<Automations>, Asks(who): Asks, Path(id): Path<Uuid>) -> Reply<Vec<AutomationTest>> {
    Ok(Json(all.tests(&who, id).await?))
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

/// What keeps the temperature of each room that has something for it.
async fn heating(State(all): State<Automations>, Asks(who): Asks) -> Reply<Vec<RoomHeating>> {
    Ok(Json(all.heating(&who).await?))
}

async fn heat(
    State(all): State<Automations>,
    Asks(who): Asks,
    Path(room): Path<Uuid>,
    Body(new): Body<SetRoomHeating>,
) -> Reply<RoomHeating> {
    Ok(Json(all.heat(&who, room, new).await?))
}

async fn scenes(State(all): State<Automations>, Asks(who): Asks) -> Reply<Vec<HomeScene>> {
    Ok(Json(all.scenes(&who).await?))
}

async fn add_scene(State(all): State<Automations>, Asks(who): Asks, Body(new): Body<SetScene>) -> Reply<HomeScene> {
    Ok(Json(all.set_scene(&who, None, new).await?))
}

/// The id is that of its automation.
async fn change_scene(
    State(all): State<Automations>,
    Asks(who): Asks,
    Path(id): Path<Uuid>,
    Body(new): Body<SetScene>,
) -> Reply<HomeScene> {
    Ok(Json(all.set_scene(&who, Some(id), new).await?))
}

async fn schedules(State(all): State<Automations>, Asks(who): Asks) -> Reply<Vec<WeekSchedule>> {
    Ok(Json(all.schedules(&who).await?))
}

async fn add_schedule(
    State(all): State<Automations>,
    Asks(who): Asks,
    Body(new): Body<SetSchedule>,
) -> Reply<Option<WeekSchedule>> {
    Ok(Json(all.set_schedule(&who, None, new).await?))
}

/// The id is that of its automation. Without any changes in it, the schedule is removed.
async fn change_schedule(
    State(all): State<Automations>,
    Asks(who): Asks,
    Path(id): Path<Uuid>,
    Body(new): Body<SetSchedule>,
) -> Reply<Option<WeekSchedule>> {
    Ok(Json(all.set_schedule(&who, Some(id), new).await?))
}

/// Those of Home Assistant that nobody has set up here yet.
async fn waiting(State(all): State<Automations>, Asks(who): Asks) -> Reply<Vec<WaitingAutomation>> {
    Ok(Json(all.waiting(&who).await?))
}

async fn set_up(State(all): State<Automations>, Asks(who): Asks, Path(id): Path<Uuid>) -> Reply<Automation> {
    Ok(Json(all.set_up(&who, id).await?))
}

async fn dismiss(
    State(all): State<Automations>,
    Asks(who): Asks,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    all.is_done(&who, id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn begin_import(
    State(all): State<Automations>,
    _: Administrator,
    Body(NewImport { size }): Body<NewImport>,
) -> Reply<ImportState> {
    Ok(Json(all.begin_import(size).await?))
}

#[derive(Deserialize)]
struct Offset {
    offset: u64,
}

async fn receive_import(
    State(all): State<Automations>,
    _: Administrator,
    Path(id): Path<Uuid>,
    Query(Offset { offset }): Query<Offset>,
    piece: Content,
) -> Reply<ImportState> {
    Ok(Json(all.receive_import(id, offset, piece.into_data_stream()).await?))
}

async fn look_into_import(State(all): State<Automations>, _: Administrator, Path(id): Path<Uuid>) -> Reply<InBackup> {
    Ok(Json(all.look_into_import(id).await?))
}

/// An older app doesn't say what somebody has chosen.
async fn finish_import(
    State(all): State<Automations>,
    me: Administrator,
    Path(id): Path<Uuid>,
    chosen: Option<Json<FinishImport>>,
) -> Reply<InBackup> {
    let (by, chosen) = (me.user_id, chosen.map(|Json(chosen)| chosen).unwrap_or_default());
    // Runs to the end even if the app hangs up.
    let finishing = tokio::spawn(async move { all.finish_import(id, by, chosen).await });
    Ok(Json(finishing.await.map_err(ApiError::internal)??))
}

async fn cancel_import(State(all): State<Automations>, _: Administrator, Path(id): Path<Uuid>) -> StatusCode {
    all.cancel_import(id).await;
    StatusCode::NO_CONTENT
}
