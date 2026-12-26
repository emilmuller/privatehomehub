use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_protocol::{
    accounts::FinishSignIn,
    connectors::{BeginConnectorSignIn, ChangeConnector, Connector, ConnectorSignInStep, LookFor, NewConnector, Offer},
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Connectors, Error, Who};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    connectors: Connectors,
}

pub fn router(gate: Gate, connectors: Connectors) -> Router {
    Router::new()
        .route("/connectors", get(list).post(add))
        .route("/connectors/look", post(look))
        .route("/connectors/finish", post(finish_sign_in))
        .route("/connectors/{id}", get(one).post(change).delete(remove))
        .route("/connectors/{id}/refresh", post(refresh))
        .route("/connectors/{id}/begin", post(begin_sign_in))
        .route("/connectors/{id}/sign-out", post(sign_out))
        .with_state(RouterState { gate, connectors })
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound => Self::not_found(),
            Error::Refused(why) => Self::refused(why),
            Error::Invalid(why) | Error::SignIn(why) | Error::Later(why) => Self::bad_request(why),
            Error::Safe(_) => Self::internal(error),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

fn who(me: &SignedIn) -> Who {
    Who { user: me.user_id, person: me.person_id, is_in_charge: me.role.is_in_charge() }
}

/// Which servers there are and what the assistant may do there is up to people alone. Otherwise something that it has read
/// could talk it into letting itself do more.
fn person(me: &SignedIn) -> Result<Who, ApiError> {
    match me.is_assistant {
        true => Err(ApiError::refused("Only people can add and change connectors")),
        false => Ok(who(me)),
    }
}

async fn list(State(connectors): State<Connectors>, me: SignedIn) -> Reply<Vec<Connector>> {
    Ok(Json(connectors.list(who(&me))?))
}

async fn one(State(connectors): State<Connectors>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Connector> {
    Ok(Json(connectors.one(who(&me), id)?))
}

async fn look(State(connectors): State<Connectors>, me: SignedIn, Body(what): Body<LookFor>) -> Reply<Vec<Offer>> {
    Ok(Json(connectors.look(person(&me)?, &what.text).await?))
}

async fn add(State(connectors): State<Connectors>, me: SignedIn, Body(new): Body<NewConnector>) -> Reply<Connector> {
    Ok(Json(connectors.add(person(&me)?, new).await?))
}

async fn change(
    State(connectors): State<Connectors>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeConnector>,
) -> Reply<Connector> {
    Ok(Json(connectors.change(person(&me)?, id, change).await?))
}

async fn remove(
    State(connectors): State<Connectors>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    connectors.remove(person(&me)?, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh(State(connectors): State<Connectors>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Connector> {
    Ok(Json(connectors.refresh(who(&me), id).await?))
}

async fn begin_sign_in(
    State(connectors): State<Connectors>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(wanted): Body<BeginConnectorSignIn>,
) -> Reply<ConnectorSignInStep> {
    Ok(Json(connectors.begin_sign_in(person(&me)?, id, wanted).await?))
}

async fn finish_sign_in(
    State(connectors): State<Connectors>,
    me: SignedIn,
    Body(finish): Body<FinishSignIn>,
) -> Reply<Connector> {
    Ok(Json(connectors.finish_sign_in(person(&me)?, &finish).await?))
}

async fn sign_out(State(connectors): State<Connectors>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Connector> {
    Ok(Json(connectors.sign_out(person(&me)?, id).await?))
}
