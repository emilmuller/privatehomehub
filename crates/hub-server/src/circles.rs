//! Some of the people at home, who can see things that the others do not know of. People call it a group.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use hub_home::{Home, PrivateHomes};
use hub_protocol::{Circle, EditCircle, NewCircle};
use hub_web::{ApiError, SignedIn};
use uuid::Uuid;

use crate::app::App;

pub fn router() -> Router<App> {
    Router::new().route("/circles", get(circles).post(choose)).route("/circles/{id}", put(change))
}

/// Only those that whoever asks is in.
async fn circles(State(private): State<PrivateHomes>, me: SignedIn) -> Json<Vec<Circle>> {
    Json(private.circles().of(me.person_id))
}

async fn choose(
    State(private): State<PrivateHomes>,
    State(home): State<Home>,
    me: SignedIn,
    Json(new): Json<NewCircle>,
) -> Result<(StatusCode, Json<Circle>), ApiError> {
    live_here(&home, &new.people).await?;
    let circle = match &new.name {
        Some(name) => private.circles().add(me.person_id, name, new.people).await?,
        None => private.circles().with(me.person_id, new.people).await?,
    };
    // It takes a moment to make its database, so that is done by the time somebody puts something in.
    let id = circle.id;
    tokio::spawn(async move {
        if let Err(error) = private.open(id).await {
            tracing::error!("The database of a group could not be made: {error}");
        }
    });
    Ok((StatusCode::CREATED, Json(circle)))
}

/// Gives it another name or other people. Whoever comes in sees everything in it.
async fn change(
    State(private): State<PrivateHomes>,
    State(home): State<Home>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Json(edit): Json<EditCircle>,
) -> Result<Json<Circle>, ApiError> {
    live_here(&home, &edit.people).await?;
    Ok(Json(private.circles().change(me.person_id, id, &edit.name, edit.people).await?))
}

async fn live_here(home: &Home, people: &[Uuid]) -> Result<(), ApiError> {
    let known = home.people().await?;
    match people.iter().all(|id| known.iter().any(|person| person.id == *id)) {
        true => Ok(()),
        false => Err(ApiError::refused("Select people from this home")),
    }
}
