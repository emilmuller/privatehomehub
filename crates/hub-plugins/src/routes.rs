use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::{
        StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE},
    },
    response::IntoResponse,
    routing::{get, patch, post},
};
use hub_home::Doer;
use hub_protocol::{
    ProblemCode, Role,
    changes::DeletedBy,
    children::{ChildArea, Lasts},
    house::{
        AddDevice, AddNearby, AddedNearby, Adding, AirReport, AirTasks, AskAir, AskGraph, ChangeAppliance, ChangeDevice,
        ChangeFloor, ChangeNearby, ChangeOtherApps, ChangeRoom, Device, Floor, Graph, Inside, Invitation, Layout, Nearby, NewAppliance,
        NewFloor, NewRoom, OtherApps, Removed, Room, ThreadNetwork, UseDevice,
    },
    plugins::{BuildPlugin, ChangePlugin, NewPlugin, PluginProgram, Plugins as List, Step},
};
use hub_web::{Administrator, ApiError, Body, Gate, SignedIn, Wish};
use hub_words::capital;
use serde::Deserialize;
use uuid::Uuid;

use crate::{Plugins, PluginsError, layout};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    plugins: Plugins,
}

pub fn router(gate: Gate, plugins: Plugins) -> Router {
    Router::new()
        .route("/house", get(house))
        .route("/house/rooms", get(rooms).post(add_room))
        .route("/house/rooms/{id}", patch(change_room).delete(remove_room))
        .route("/house/floors", post(add_floor))
        .route("/house/floors/{id}", patch(change_floor).delete(remove_floor))
        .route("/house/appliances", post(add_appliance))
        .route("/house/appliances/{id}", patch(change_appliance).delete(remove_appliance))
        .route("/house/nearby", get(nearby).post(add_nearby).patch(change_nearby))
        .route("/house/other-apps", get(other_apps).patch(change_other_apps))
        .route("/house/adding", get(adding).post(add_device).delete(stop_adding))
        .route("/house/adding/{id}/air", get(air_tasks).post(air_heard))
        .route("/house/network", get(thread_network))
        .route("/house/updates", post(check_updates))
        .route("/house/{id}/update", post(update_device).delete(stop_update))
        .route("/house/{id}", patch(change_device).delete(remove_device))
        .route("/house/{id}/invite", post(invite))
        .route("/house/{id}/do", post(use_device))
        .route("/house/{id}/inside", get(inside))
        .route("/house/{id}/graph", get(graph))
        .route("/house/{id}/cover/{cover}", get(cover))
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
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeDevice>,
) -> Reply<Device> {
    let may_add_rooms = is_adult(&me).is_ok();
    Ok(Json(plugins.change_device(id, change, may_add_rooms).await?))
}

async fn inside(State(plugins): State<Plugins>, _: SignedIn, Path(id): Path<Uuid>) -> Reply<Inside> {
    Ok(Json(plugins.inside(id).await?))
}

/// The same name always means the same picture, so an app needs it only once.
async fn cover(
    State(plugins): State<Plugins>,
    _: SignedIn,
    Path((id, cover)): Path<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let picture = plugins.cover(id, cover).await?;
    Ok(([(CONTENT_TYPE, "image/jpeg"), (CACHE_CONTROL, "private, max-age=86400")], picture))
}

#[derive(Deserialize)]
struct Look {
    #[serde(default)]
    peek: bool,
}

async fn thread_network(
    State(plugins): State<Plugins>,
    _: SignedIn,
    Query(Look { peek }): Query<Look>,
) -> Reply<ThreadNetwork> {
    Ok(Json(plugins.thread_network(peek).await?))
}

async fn graph(
    State(plugins): State<Plugins>,
    _: SignedIn,
    Path(id): Path<Uuid>,
    Query(graph): Query<AskGraph>,
) -> Reply<Graph> {
    Ok(Json(plugins.graph(id, graph).await?))
}

/// Which devices and rooms there are is up to the adults at home.
fn is_adult(me: &SignedIn) -> Result<(), ApiError> {
    match me.role {
        Role::Child => Err(ApiError::new(ProblemCode::NotAllowed, "Ask a parent to do this")),
        _ => Ok(()),
    }
}

async fn rooms(State(plugins): State<Plugins>, _: SignedIn) -> Reply<Layout> {
    Ok(Json(plugins.layout().await?))
}

async fn add_room(State(plugins): State<Plugins>, me: SignedIn, Body(new): Body<NewRoom>) -> Reply<Room> {
    is_adult(&me)?;
    Ok(Json(layout::add_room(plugins.home(), new).await?))
}

async fn change_room(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeRoom>,
) -> Reply<Room> {
    is_adult(&me)?;
    Ok(Json(layout::change_room(plugins.home(), id, change).await?))
}

async fn remove_room(State(plugins): State<Plugins>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<DeletedBy> {
    is_adult(&me)?;
    layout::remove_room(plugins.home(), id).await?;
    Ok(Json(DeletedBy { change: Doer::change() }))
}

async fn add_floor(State(plugins): State<Plugins>, me: SignedIn, Body(new): Body<NewFloor>) -> Reply<Floor> {
    is_adult(&me)?;
    Ok(Json(layout::add_floor(plugins.home(), new).await?))
}

async fn change_floor(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeFloor>,
) -> Reply<Floor> {
    is_adult(&me)?;
    Ok(Json(layout::change_floor(plugins.home(), id, change).await?))
}

async fn remove_floor(State(plugins): State<Plugins>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<DeletedBy> {
    is_adult(&me)?;
    layout::remove_floor(plugins.home(), id).await?;
    Ok(Json(DeletedBy { change: Doer::change() }))
}

async fn add_appliance(State(plugins): State<Plugins>, me: SignedIn, Body(new): Body<NewAppliance>) -> Reply<Device> {
    is_adult(&me)?;
    Ok(Json(plugins.add_appliance(new).await?))
}

async fn change_appliance(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeAppliance>,
) -> Reply<Device> {
    is_adult(&me)?;
    Ok(Json(plugins.change_appliance(id, change).await?))
}

async fn remove_appliance(State(plugins): State<Plugins>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<DeletedBy> {
    is_adult(&me)?;
    plugins.remove_appliance(id).await?;
    Ok(Json(DeletedBy { change: Doer::change() }))
}

#[derive(Deserialize)]
struct AskNearby {
    #[serde(default)]
    looks: bool,
}

async fn nearby(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Query(AskNearby { looks }): Query<AskNearby>,
) -> Reply<Vec<Nearby>> {
    is_adult(&me)?;
    Ok(Json(plugins.nearby(looks).await?))
}

async fn change_nearby(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Body(change): Body<ChangeNearby>,
) -> Result<StatusCode, ApiError> {
    is_adult(&me)?;
    plugins.change_nearby(change).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_nearby(State(plugins): State<Plugins>, me: SignedIn, Body(new): Body<AddNearby>) -> Reply<AddedNearby> {
    is_adult(&me)?;
    Ok(Json(plugins.add_nearby(new).await?))
}

/// Without the code for adding another one, which only whoever asks for one gets.
async fn other_apps(State(plugins): State<Plugins>, me: SignedIn) -> Reply<OtherApps> {
    is_adult(&me)?;
    let now = plugins.other_apps(ChangeOtherApps::default()).await?;
    Ok(Json(OtherApps { invitation: None, ..now }))
}

async fn change_other_apps(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Body(change): Body<ChangeOtherApps>,
) -> Reply<OtherApps> {
    is_adult(&me)?;
    Ok(Json(plugins.other_apps(change).await?))
}

async fn adding(State(plugins): State<Plugins>, _: SignedIn) -> Json<Option<Adding>> {
    Json(plugins.adding())
}

async fn add_device(State(plugins): State<Plugins>, me: SignedIn, Body(new): Body<AddDevice>) -> Reply<Adding> {
    is_adult(&me)?;
    Ok(Json(plugins.add_device(new).await?))
}

async fn stop_adding(State(plugins): State<Plugins>, me: SignedIn) -> Result<StatusCode, ApiError> {
    is_adult(&me)?;
    plugins.stop_adding().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Waits until there is something to do, for a while.
async fn air_tasks(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(AskAir { from }): Query<AskAir>,
) -> Reply<AirTasks> {
    is_adult(&me)?;
    Ok(Json(plugins.air_tasks(id, from).await?))
}

async fn air_heard(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(report): Body<AirReport>,
) -> Result<StatusCode, ApiError> {
    is_adult(&me)?;
    plugins.air_heard(id, report).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_device(State(plugins): State<Plugins>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Removed> {
    is_adult(&me)?;
    Ok(Json(plugins.remove_device(id).await?))
}

async fn check_updates(State(plugins): State<Plugins>, me: SignedIn) -> Result<StatusCode, ApiError> {
    is_adult(&me)?;
    plugins.check_updates().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_device(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    is_adult(&me)?;
    plugins.update_device(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stop_update(
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    is_adult(&me)?;
    plugins.stop_update(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn invite(State(plugins): State<Plugins>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Invitation> {
    is_adult(&me)?;
    Ok(Json(plugins.invite(id).await?))
}

/// Whoever manages a child decides whether it opens a lock or anything else that needs care.
async fn use_device(
    State(gate): State<Gate>,
    State(plugins): State<Plugins>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(does): Body<UseDevice>,
) -> Result<StatusCode, ApiError> {
    let command = does.command.does().to_owned();
    let careful = match me.role {
        Role::Child => plugins.devices().await?.into_iter().find(|one| one.id == id && one.needs_care(&does.command)),
        _ => None,
    };
    let Some(device) = careful else {
        plugins.use_device(id, does.command, does.confirmed).await?;
        return Ok(StatusCode::NO_CONTENT);
    };
    let wish = Wish {
        area: ChildArea::Devices,
        key: &format!("device/{id}/{command}"),
        what: &format!("use “{}”", device.name),
        details: &capital(&command.replace('_', " ")),
        lasts: Lasts::Once,
    };
    gate.child_may(&me, wish).await?;
    plugins.use_device(id, does.command, does.confirmed).await?;
    gate.child_did(&me, wish).await?;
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
