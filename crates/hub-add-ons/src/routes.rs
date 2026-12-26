use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hub_libraries::LibraryError;
use hub_protocol::add_ons::{
    AddAddOn, AddOns as Overview, Added, DismissHomeRequest, HomeRequests, Review, SendAddOn, SendHomeRequest,
    Sendable, Trial,
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{AddOns, AddOnsError};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    add_ons: AddOns,
}

pub fn router(gate: Gate, add_ons: AddOns) -> Router {
    Router::new()
        .route("/add-ons", get(all))
        .route("/add-ons/send", post(send))
        .route("/add-ons/send/{screen}", get(sendable))
        .route("/add-ons/requests", get(requests).post(send_request))
        .route("/add-ons/requests/{id}", put(dismiss_request))
        .route("/add-ons/{id}", get(review).delete(decline))
        .route("/add-ons/{id}/try", post(try_out).delete(end_trial))
        .route("/add-ons/{id}/add", post(add))
        .with_state(RouterState { gate, add_ons })
}

impl From<AddOnsError> for ApiError {
    fn from(error: AddOnsError) -> Self {
        match error {
            AddOnsError::NotFound => Self::not_found(),
            AddOnsError::Refused(words) => Self::refused(words),
            AddOnsError::Screen(error) => error.into(),
            AddOnsError::Home(error) => error.into(),
            AddOnsError::Homes(error) => error.into(),
            AddOnsError::Features(error) => error.into(),
            AddOnsError::Library(LibraryError::Offline(_)) => {
                Self::refused("Couldn't download the libraries of this add-on. Check the hub's internet connection")
            }
            AddOnsError::Library(LibraryError::Database(error)) | AddOnsError::Database(error) => error.into(),
            AddOnsError::Library(error) => {
                Self::refused(format!("The libraries of this add-on can't be used. {error}"))
            }
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

/// What leaves the home and what another home gets to in here is for a person who has read it.
fn is_a_person(me: &SignedIn, what: &str) -> Result<(), ApiError> {
    if me.is_assistant { Err(ApiError::refused(format!("Only a person can {what}"))) } else { Ok(()) }
}

async fn all(State(add_ons): State<AddOns>, me: SignedIn) -> Reply<Overview> {
    Ok(Json(add_ons.all((&me).into()).await?))
}

async fn sendable(State(add_ons): State<AddOns>, me: SignedIn, Path(screen): Path<Uuid>) -> Reply<Sendable> {
    Ok(Json(add_ons.sendable((&me).into(), screen).await?))
}

async fn send(
    State(add_ons): State<AddOns>,
    me: SignedIn,
    Body(this): Body<SendAddOn>,
) -> Result<StatusCode, ApiError> {
    is_a_person(&me, "send something to another home")?;
    add_ons.send((&me).into(), this).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn requests(State(add_ons): State<AddOns>, _: SignedIn) -> Reply<HomeRequests> {
    Ok(Json(add_ons.requests().await?))
}

async fn send_request(
    State(add_ons): State<AddOns>,
    me: SignedIn,
    Body(this): Body<SendHomeRequest>,
) -> Result<StatusCode, ApiError> {
    is_a_person(&me, "send something to another home")?;
    add_ons.send_request((&me).into(), this).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn dismiss_request(
    State(add_ons): State<AddOns>,
    _: SignedIn,
    Path(id): Path<Uuid>,
    Body(this): Body<DismissHomeRequest>,
) -> Result<StatusCode, ApiError> {
    add_ons.dismiss_request(id, this.is_dismissed).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn review(State(add_ons): State<AddOns>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Review> {
    Ok(Json(add_ons.review((&me).into(), id).await?))
}

async fn decline(State(add_ons): State<AddOns>, _: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    add_ons.decline(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn try_out(
    State(add_ons): State<AddOns>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(AddAddOn { audience }): Body<AddAddOn>,
) -> Reply<Trial> {
    is_a_person(&me, "try an add-on")?;
    Ok(Json(add_ons.try_out((&me).into(), id, audience).await?))
}

async fn end_trial(State(add_ons): State<AddOns>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    add_ons.end_trial((&me).into(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add(
    State(add_ons): State<AddOns>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(AddAddOn { audience }): Body<AddAddOn>,
) -> Reply<Added> {
    is_a_person(&me, "add something from another home")?;
    Ok(Json(add_ons.add((&me).into(), id, audience).await?))
}
