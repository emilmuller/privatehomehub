use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    routing::get,
};
use hub_home::{Doer, Home};
use hub_protocol::tables::{NamedThing, SetField, TableCard, TableChanged, TableRows, TableView, ThingFields};
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::Things;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    things: Things,
    home: Home,
}

/// The tables that somebody may see, and the fields of anything that has an id.
pub fn router(gate: Gate, home: Home, things: Things) -> Router {
    Router::new()
        .route("/tables", get(tables))
        .route("/tables/rows", get(table))
        .route("/things", get(called))
        .route("/things/{id}/fields", get(fields).put(set))
        .with_state(RouterState { gate, things, home })
}

type Reply<T> = Result<Json<T>, ApiError>;

/// Where whoever asks is, for times. That of the home if nobody says so.
#[derive(Deserialize)]
struct Here {
    time_zone: Option<String>,
}

impl Here {
    async fn zone(self, home: &Home) -> Result<String, ApiError> {
        match self.time_zone {
            Some(zone) => Ok(zone),
            None => Ok(home.time_zone().await?.unwrap_or_else(|| "UTC".into())),
        }
    }
}

async fn tables(State(things): State<Things>, me: SignedIn) -> Reply<Vec<TableCard>> {
    Ok(Json(things.tables((&me).into()).await?))
}

/// A name can have any letters, so it is no part of the address.
#[derive(Deserialize)]
struct Called {
    name: String,
}

async fn table(
    State(things): State<Things>,
    State(home): State<Home>,
    me: SignedIn,
    Query(Called { name }): Query<Called>,
    Query(view): Query<TableView>,
    Query(here): Query<Here>,
) -> Reply<TableRows> {
    Ok(Json(things.table((&me).into(), &name, &view, &here.zone(&home).await?).await?))
}

async fn called(
    State(things): State<Things>,
    me: SignedIn,
    Query(Called { name }): Query<Called>,
) -> Reply<Vec<NamedThing>> {
    Ok(Json(things.called((&me).into(), &name).await?))
}

async fn fields(
    State(things): State<Things>,
    State(home): State<Home>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(here): Query<Here>,
) -> Reply<ThingFields> {
    Ok(Json(things.fields((&me).into(), id, &here.zone(&home).await?).await?))
}

async fn set(
    State(things): State<Things>,
    State(home): State<Home>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(here): Query<Here>,
    Body(field): Body<SetField>,
) -> Reply<TableChanged> {
    things.set((&me).into(), id, &field, &here.zone(&home).await?).await?;
    // Where it was until now, nothing is left that could bring it back.
    let has_moved = field.before.is_some_and(|before| before.of != field.of);
    Ok(Json(TableChanged { deed: Doer::now().filter(|_| !has_moved).map(|doer| doer.deed) }))
}
