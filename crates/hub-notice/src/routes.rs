use axum::{
    Json, Router,
    extract::{FromRef, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_protocol::notices::{Notice, NoticeKind, PressNotice, Pressed, TakeBack, WantNotices, WaveOff};
use hub_web::{ApiError, Body, Gate, SignedIn};

use crate::{Here, NoticeError, Notices};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    notices: Notices,
}

pub fn router(gate: Gate, notices: Notices) -> Router {
    Router::new()
        .route("/notices", get(all_notices))
        .route("/notices/press", post(press))
        .route("/notices/take-back", post(take_back))
        .route("/notices/wave-off", post(wave_off))
        .route("/notices/bring-back", post(bring_back))
        .route("/notices/kinds", get(kinds).put(want))
        .with_state(RouterState { gate, notices })
}

impl From<NoticeError> for ApiError {
    fn from(error: NoticeError) -> Self {
        match error {
            NoticeError::Gone => Self::not_found(),
            NoticeError::Invalid(why) => Self::bad_request(why),
            NoticeError::Home(error) => error.into(),
            NoticeError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

fn is_for(notices: &Notices, me: &SignedIn, id: &str) -> Result<(), NoticeError> {
    if notices.is_for(me, id) { Ok(()) } else { Err(NoticeError::Gone) }
}

async fn all_notices(State(notices): State<Notices>, me: SignedIn, Query(here): Query<Here>) -> Reply<Vec<Notice>> {
    let mut all = notices.of(&here.asked(&me)?).await?;
    notices.keep_for(&me, &mut all);
    Ok(Json(all))
}

async fn press(
    State(notices): State<Notices>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(pressed): Body<PressNotice>,
) -> Reply<Pressed> {
    is_for(&notices, &me, &pressed.id)?;
    Ok(Json(notices.press(&here.asked(&me)?, &pressed).await?))
}

async fn take_back(
    State(notices): State<Notices>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(back): Body<TakeBack>,
) -> Result<StatusCode, ApiError> {
    is_for(&notices, &me, &back.id)?;
    notices.take_back(&here.asked(&me)?, &back).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn wave_off(
    State(notices): State<Notices>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(which): Body<WaveOff>,
) -> Result<StatusCode, ApiError> {
    is_for(&notices, &me, &which.id)?;
    notices.wave_off(&here.asked(&me)?, &which.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn bring_back(
    State(notices): State<Notices>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(which): Body<WaveOff>,
) -> Result<StatusCode, ApiError> {
    is_for(&notices, &me, &which.id)?;
    notices.bring_back(&here.asked(&me)?, &which.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn kinds(State(notices): State<Notices>, me: SignedIn) -> Reply<Vec<NoticeKind>> {
    Ok(Json(notices.kinds(me.user_id).await?))
}

async fn want(
    State(notices): State<Notices>,
    me: SignedIn,
    Body(want): Body<WantNotices>,
) -> Result<StatusCode, ApiError> {
    is_for(&notices, &me, &want.kind)?;
    notices.want(me.user_id, &want).await?;
    Ok(StatusCode::NO_CONTENT)
}
