use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    routing::{get, post},
};
use hub_connectors::Who;
use hub_home::Home;
use hub_protocol::skills::{AddSkills, AddedSkill, FoundSkills, LookForSkills, Package};
use hub_web::{ApiError, Body, Gate, SignedIn};
use hub_wiki::{WikiError, Wikis};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Error, Skills, picked::add as add_page};

/// The largest file that somebody can choose.
const LARGEST: usize = 64 * 1024 * 1024;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    skills: Skills,
    wikis: Wikis,
    home: Home,
}

pub fn router(gate: Gate, skills: Skills, wikis: Wikis, home: Home) -> Router {
    Router::new()
        .route("/packages/look", post(look))
        .route("/packages/open", post(open).layer(DefaultBodyLimit::max(LARGEST)))
        .route("/packages/{id}", get(package))
        .route("/packages/{id}/file", get(file))
        .route("/packages/{id}/add", post(add))
        .with_state(RouterState { gate, skills, wikis, home })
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

/// If one of them fails, those before it are there. Whoever tries again doesn't get them twice.
async fn add(
    State(skills): State<Skills>,
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(AddSkills { paths, audience }): Body<AddSkills>,
) -> Reply<Vec<AddedSkill>> {
    let picked = skills.picked(person(&me)?, id, &paths)?;
    let wiki = wikis.of(audience, me.user_id, me.person_id).await?;
    let who = hub_wiki::person(&home, &me).await?;
    let mut added = Vec::new();
    for one in picked {
        let name = one.name.clone();
        added.push(add_page(&wiki, &who, one).await.map_err(|error| match error {
            WikiError::Refused(why) => WikiError::Refused(format!("Couldn't add “{name}”. {why}")),
            other => other,
        })?);
    }
    Ok(Json(added))
}
