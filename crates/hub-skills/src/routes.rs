use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::header::CONTENT_TYPE,
    response::IntoResponse,
    routing::{get, post},
};
use hub_connectors::Who;
use hub_home::Home;
use hub_protocol::{
    Audience,
    skills::{AddSkills, AddedSkill, FoundSkills, LookForSkills, Package, SkillFolder},
    wiki::WikiPage,
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use hub_wiki::{Sight, WikiError, Wikis};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Error, Skills, folder, link, picked::add as add_page};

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
        .route("/wiki/{of}/pages/{id}/skill", get(as_folder))
        .route("/wiki/{of}/pages/{id}/skill.zip", get(as_zip))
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

async fn look(
    State(skills): State<Skills>,
    State(wikis): State<Wikis>,
    me: SignedIn,
    Body(what): Body<LookForSkills>,
) -> Reply<FoundSkills> {
    let mut found = skills.look(person(&me)?, &what.text).await?;
    if found.leads.iter().any(|lead| !lead.is_collection) {
        let mut known = Vec::new();
        for wiki in wikis.all_there(me.user_id, me.person_id).await? {
            known.extend(wiki.brought().await?);
        }
        for lead in &mut found.leads {
            lead.is_added = known.iter().any(|known| link::is_same(&known.origin.from, &lead.link));
        }
    }
    Ok(Json(found))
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

/// The skill on this page the way other programs take it, with the page.
async fn folder_of(wikis: &Wikis, me: &SignedIn, of: Audience, id: Uuid) -> Result<(WikiPage, SkillFolder), ApiError> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    let page = wiki.page(id, None, Sight::All).await?;
    let name = folder::name(id, wiki.cards(Sight::All).await?).ok_or_else(ApiError::not_found)?;
    let page = wiki.with_values(wiki.with_blocks_as_text(page).await, Some(me.person_id), None).await;
    let folder = folder::folder(name, &page, wiki.files(id, Sight::All).await?);
    Ok((page, folder))
}

async fn as_folder(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
) -> Reply<SkillFolder> {
    Ok(Json(folder_of(&wikis, &me, of, id).await?.1))
}

async fn as_zip(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let (page, folder) = folder_of(&wikis, &me, of, id).await?;
    let zip = folder::zipped(&folder, page.card.changed_at).map_err(ApiError::internal)?;
    Ok(([(CONTENT_TYPE, "application/zip")], zip))
}
