use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    routing::get,
};
use hub_protocol::about::Fact;
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{Facts, FactsError};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    facts: Facts,
}

pub fn router(gate: Gate, facts: Facts) -> Router {
    Router::new()
        .route("/facts", get(about).post(add))
        .route("/facts/{id}", get(one).put(save).delete(remove))
        .with_state(RouterState { gate, facts })
}

impl From<FactsError> for ApiError {
    fn from(error: FactsError) -> Self {
        match error {
            FactsError::NotFound => Self::not_found(),
            FactsError::Refused(words) => Self::refused(words),
            FactsError::Home(error) => error.into(),
            FactsError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<T, ApiError>;

#[derive(Deserialize)]
struct About {
    /// Everybody if it is left out.
    person: Option<Uuid>,
}

async fn about(State(facts): State<Facts>, me: SignedIn, Query(of): Query<About>) -> Reply<Json<Vec<Fact>>> {
    Ok(Json(facts.about((&me).into(), of.person).await?))
}

async fn one(State(facts): State<Facts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Json<Fact>> {
    Ok(Json(facts.one((&me).into(), id).await?))
}

async fn add(State(facts): State<Facts>, me: SignedIn, Body(fact): Body<Fact>) -> Reply<Json<Fact>> {
    Ok(Json(facts.save((&me).into(), Fact { id: Uuid::now_v7(), ..fact }).await?))
}

async fn save(
    State(facts): State<Facts>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(fact): Body<Fact>,
) -> Reply<Json<Fact>> {
    Ok(Json(facts.save((&me).into(), Fact { id, ..fact }).await?))
}

async fn remove(State(facts): State<Facts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<StatusCode> {
    facts.remove((&me).into(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}
