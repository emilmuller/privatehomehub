use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hub_notice::Here;
use hub_protocol::front::{HomeAutomatic, HomeOpened, HomePage, HomeWish};
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;

use crate::{FrontError, Fronts};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    fronts: Fronts,
}

pub fn router(gate: Gate, fronts: Fronts) -> Router {
    Router::new()
        .route("/home/page", get(page))
        .route("/home/page/wish", put(want))
        .route("/home/page/automatic", put(set_automatic))
        .route("/home/page/opened", post(opened))
        .with_state(RouterState { gate, fronts })
}

impl From<FrontError> for ApiError {
    fn from(error: FrontError) -> Self {
        match error {
            FrontError::Home(error) => error.into(),
            FrontError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

#[derive(Deserialize)]
struct Visit {
    /// Nobody looks at it. The hub only wants to know whether it works, so nothing is prepared for the next days.
    #[serde(default)]
    is_check: bool,
}

async fn page(
    State(fronts): State<Fronts>,
    me: SignedIn,
    Query(here): Query<Here>,
    Query(Visit { is_check }): Query<Visit>,
) -> Reply<HomePage> {
    let asked = here.asked(&me)?;
    let page = fronts.page(&asked).await?;
    if !is_check {
        fronts.looked(&asked).await?;
    }
    Ok(Json(page))
}

/// Answers with what they wanted before, which undoes it.
async fn want(State(fronts): State<Fronts>, me: SignedIn, Body(new): Body<HomeWish>) -> Reply<HomeWish> {
    let wish = fronts.want(me.user_id, &new).await?;
    Ok(Json(HomeWish { wish, ..new }))
}

async fn set_automatic(
    State(fronts): State<Fronts>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(new): Body<HomeAutomatic>,
) -> Result<StatusCode, ApiError> {
    fronts.set_automatic(&here.asked(&me)?, new.automatic).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn opened(
    State(fronts): State<Fronts>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(opened): Body<HomeOpened>,
) -> Result<StatusCode, ApiError> {
    fronts.opened(&here.asked(&me)?, &opened.thing).await?;
    Ok(StatusCode::NO_CONTENT)
}
