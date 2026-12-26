//! What hubs of other homes can ask this one. Features add their own routes with [`between_homes`].

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, FromRef, FromRequestParts, Path, State},
    http::{StatusCode, header::CONTENT_TYPE, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use hub_bridge::{Caller, Place};
use hub_home::Doer;
use hub_protocol::{HubKey, ProblemCode, homes::PEOPLE};
use hub_web::{ApiError, Body};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Gave, Homes, sharing::Gift};

/// A home that is connected with this one, and whose hub has proven who it is. Every route for other homes takes this,
/// and asks [`Homes::given`] before it gives anything away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromHome {
    pub id: Uuid,
    pub key: HubKey,
    pub name: String,
}

impl<S: Send + Sync> FromRequestParts<S> for FromHome
where
    Homes: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let caller = parts.extensions.get::<Caller>().map(|caller| caller.0);
        let home = caller.and_then(|key| Homes::from_ref(state).known(key));
        let home = home.ok_or_else(|| ApiError::new(ProblemCode::NotAllowed, "These homes aren't connected"))?;
        // Nobody here knows more than that.
        Doer::elsewhere(&home.name).is_it();
        Ok(home)
    }
}

/// How a home introduces itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Card {
    pub name: String,
    pub place: Place,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Meet {
    pub secret: String,
    pub card: Card,
}

/// Somebody who can be found here, as other homes hear of them.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Resident {
    pub id: Uuid,
    pub account: Option<Uuid>,
    pub name: String,
    pub picture: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Changes {
    pub topics: Vec<String>,
}

/// Everything that other homes can ask for. `features` are the routes that features open for them.
pub fn between_homes(homes: Homes, features: Router) -> Router {
    let own = Router::new()
        .route("/meet", post(meet))
        .route("/ready", post(ready))
        .route("/card", post(card))
        .route("/changed", post(changed))
        .route("/goodbye", post(goodbye))
        .route("/shared", get(shared))
        .route("/people", get(people))
        .route("/people/{id}/picture", get(picture))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(homes);
    Router::new().nest("/v1", own.merge(features)).fallback(async || ApiError::not_found())
}

/// Somebody shows an invitation. This is the only thing that a hub can do that is not connected.
async fn meet(
    State(homes): State<Homes>,
    Extension(Caller(hub)): Extension<Caller>,
    Body(meet): Body<Meet>,
) -> Result<Json<Card>, ApiError> {
    Ok(Json(homes.met(hub, meet).await?))
}

/// The other hub has our card, and answers from now on.
async fn ready(State(homes): State<Homes>, home: FromHome) -> StatusCode {
    tokio::spawn(homes.came(home.key));
    StatusCode::NO_CONTENT
}

async fn card(State(homes): State<Homes>, home: FromHome, Body(card): Body<Card>) -> Result<StatusCode, ApiError> {
    homes.introduced(&home, card).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn changed(State(homes): State<Homes>, home: FromHome, Body(changes): Body<Changes>) -> StatusCode {
    homes.heard(&home, changes.topics);
    StatusCode::NO_CONTENT
}

async fn goodbye(State(homes): State<Homes>, home: FromHome) -> Result<StatusCode, ApiError> {
    homes.ended_there(home.key).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn shared(State(homes): State<Homes>, home: FromHome) -> Result<Json<Vec<Gift>>, ApiError> {
    Ok(Json(homes.gifts(home.id).await?))
}

async fn people(State(homes): State<Homes>, home: FromHome) -> Result<Json<Vec<Resident>>, ApiError> {
    let residents = homes.residents(home.id).await?;
    for resident in &residents {
        homes.gave(home.id, PEOPLE, &resident.id.to_string(), Gave::ItsState);
    }
    Ok(Json(residents))
}

async fn picture(State(homes): State<Homes>, home: FromHome, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    if !homes.may(home.id, PEOPLE, &id.to_string()).await? {
        return Err(ApiError::not_found());
    }
    let picture = homes.vault().picture(id).await?.ok_or_else(ApiError::not_found)?;
    Ok(([(CONTENT_TYPE, "image/jpeg")], picture).into_response())
}
