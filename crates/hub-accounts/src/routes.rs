use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hub_protocol::accounts::{
    BeginSignIn, ConnectedAccount, FinishSignIn, FoundService, NewAccount, OpenedAccount, Part, Registration, Service,
    SignInPage, TurnOn,
};
use hub_web::{Administrator, ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Connections, Error, Who};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    connections: Connections,
}

/// Everybody only gets to see their own accounts.
pub fn router(gate: Gate, connections: Connections) -> Router {
    Router::new()
        .route("/accounts", get(all).post(open))
        .route("/accounts/services", get(services))
        .route("/accounts/services/{id}", put(register).delete(unregister))
        .route("/accounts/find", post(find))
        .route("/accounts/begin", post(begin_sign_in))
        .route("/accounts/finish", post(finish_sign_in))
        .route("/accounts/{id}", get(one).delete(remove))
        .route("/accounts/{id}/parts/{part}", post(turn_on).delete(turn_off))
        .with_state(RouterState { gate, connections })
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound => Self::not_found(),
            Error::SignIn(words) | Error::Later(words) | Error::Invalid(words) => Self::bad_request(words),
            Error::Here(_) | Error::Safe(_) => Self::internal(error),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;
type Done = Result<StatusCode, ApiError>;

/// Which accounts there are is up to people alone.
fn person(me: &SignedIn) -> Result<Who, ApiError> {
    match me.is_assistant {
        true => Err(ApiError::refused("Only people can connect and change accounts")),
        false => Ok(Who { user: me.user_id, person: me.person_id }),
    }
}

async fn services(State(connections): State<Connections>, _: SignedIn) -> Json<Vec<Service>> {
    Json(connections.services())
}

async fn register(
    State(connections): State<Connections>,
    _: Administrator,
    Path(service): Path<String>,
    Body(registration): Body<Registration>,
) -> Done {
    connections.register(&service, Some(&registration))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unregister(State(connections): State<Connections>, _: Administrator, Path(service): Path<String>) -> Done {
    connections.register(&service, None)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn find(
    State(connections): State<Connections>,
    me: SignedIn,
    Body(username): Body<String>,
) -> Reply<FoundService> {
    Ok(Json(connections.find(person(&me)?, &username).await?))
}

async fn all(State(connections): State<Connections>, me: SignedIn) -> Reply<Vec<ConnectedAccount>> {
    Ok(Json(connections.all(person(&me)?).await?))
}

async fn one(State(connections): State<Connections>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<ConnectedAccount> {
    Ok(Json(connections.one(person(&me)?, id).await?))
}

async fn open(
    State(connections): State<Connections>,
    me: SignedIn,
    Body(new): Body<NewAccount>,
) -> Reply<OpenedAccount> {
    Ok(Json(connections.open(person(&me)?, &new).await?))
}

async fn begin_sign_in(
    State(connections): State<Connections>,
    me: SignedIn,
    Body(wanted): Body<BeginSignIn>,
) -> Reply<SignInPage> {
    Ok(Json(connections.begin_sign_in(person(&me)?, &wanted)?))
}

async fn finish_sign_in(
    State(connections): State<Connections>,
    me: SignedIn,
    Body(finish): Body<FinishSignIn>,
) -> Reply<OpenedAccount> {
    Ok(Json(connections.finish_sign_in(person(&me)?, &finish).await?))
}

async fn turn_on(
    State(connections): State<Connections>,
    me: SignedIn,
    Path((id, part)): Path<(Uuid, Part)>,
    Body(wanted): Body<TurnOn>,
) -> Reply<OpenedAccount> {
    Ok(Json(connections.turn_on(person(&me)?, id, part, &wanted.places).await?))
}

async fn turn_off(State(connections): State<Connections>, me: SignedIn, Path((id, part)): Path<(Uuid, Part)>) -> Done {
    connections.turn_off(person(&me)?, id, part).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(State(connections): State<Connections>, me: SignedIn, Path(id): Path<Uuid>) -> Done {
    connections.remove(person(&me)?, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
