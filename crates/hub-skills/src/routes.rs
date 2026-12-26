use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    routing::{get, post},
};
use hub_connectors::Who;
use hub_protocol::skills::{FoundSkills, LookForSkills, Package};
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Error, Skills};

/// The largest file that somebody can choose.
const LARGEST: usize = 64 * 1024 * 1024;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    skills: Skills,
}

pub fn router(gate: Gate, skills: Skills) -> Router {
    Router::new()
        .route("/packages/look", post(look))
        .route("/packages/open", post(open).layer(DefaultBodyLimit::max(LARGEST)))
        .route("/packages/{id}", get(package))
        .route("/packages/{id}/file", get(file))
        .with_state(RouterState { gate, skills })
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        // All of them are words for people.
        Self::bad_request(error.to_string())
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

fn who(me: &SignedIn) -> Who {
    Who { user: me.user_id, person: me.person_id, is_in_charge: me.role.is_in_charge() }
}

/// The assistant proposes, and people look for themselves. So nothing that it has read can send it to an address.
fn person(me: &SignedIn) -> Result<Who, ApiError> {
    match me.is_assistant {
        true => Err(ApiError::refused("Only people can add skills")),
        false => Ok(who(me)),
    }
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct At {
    path: String,
}

async fn look(State(skills): State<Skills>, me: SignedIn, Body(what): Body<LookForSkills>) -> Reply<FoundSkills> {
    Ok(Json(skills.look(person(&me)?, &what.text).await?))
}

async fn open(State(skills): State<Skills>, me: SignedIn, Query(file): Query<Named>, bytes: Bytes) -> Reply<Package> {
    Ok(Json(skills.open(person(&me)?, &file.name, bytes.into()).await?))
}

async fn package(State(skills): State<Skills>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Package> {
    Ok(Json(skills.package(who(&me), id)?))
}

async fn file(
    State(skills): State<Skills>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(at): Query<At>,
) -> Reply<Option<String>> {
    Ok(Json(skills.file(who(&me), id, &at.path)?))
}
