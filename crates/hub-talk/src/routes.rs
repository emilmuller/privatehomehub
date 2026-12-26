use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post, put},
};
use hub_homes::{FromHome, Homes};
use hub_protocol::{Comment, List, NewComment, SaidSince, Talk, changes::DeletedBy};
use hub_web::{ApiError, Body, Gate, SignedIn};
use jiff::Timestamp;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    Me, Subject,
    between::{self, BATCH, LentTalk, Outline, Word},
    said, say, set_heart, show, unsay,
};

type Reply<T> = Result<Json<T>, ApiError>;

impl From<&SignedIn> for Me {
    fn from(device: &SignedIn) -> Self {
        Self { user: device.user_id, person: device.person_id, is_owner: device.role.is_in_charge() }
    }
}

/// What apps can ask about the talk on the things of a subject. `things` is the path under which it has them, such as
/// `/posts`.
pub fn router<T, S>(things: &str) -> Router<S>
where
    T: Subject + FromRef<S>,
    S: Clone + Send + Sync + 'static,
    Gate: FromRef<S>,
{
    Router::new()
        .route(&format!("{things}/said"), get(since::<T>))
        .route(&format!("{things}/{{id}}/talk"), get(talk::<T>))
        .route(&format!("{things}/{{id}}/comments"), post(add::<T>))
        .route(&format!("{things}/{{id}}/comments/{{comment}}"), delete(remove::<T>))
        .route(&format!("{things}/{{id}}/heart"), put(love::<T>).delete(unlove::<T>))
}

#[derive(Deserialize)]
struct Since {
    since: Option<Timestamp>,
}

/// Without a moment, it only says which one is now.
async fn since<T: Subject>(State(subject): State<T>, me: SignedIn, Query(q): Query<Since>) -> Reply<SaidSince> {
    Ok(Json(said::said_since(&subject, &Me::from(&me), q.since.unwrap_or(Timestamp::MAX)).await?))
}

async fn talk<T: Subject>(State(subject): State<T>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Talk> {
    Ok(Json(show::talk(&subject, &Me::from(&me), id).await?))
}

async fn add<T: Subject>(
    State(subject): State<T>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(new): Body<NewComment>,
) -> Reply<Comment> {
    Ok(Json(say(&subject, &Me::from(&me), id, new).await?))
}

async fn remove<T: Subject>(
    State(subject): State<T>,
    me: SignedIn,
    Path((id, comment)): Path<(Uuid, Uuid)>,
) -> Reply<DeletedBy> {
    Ok(Json(DeletedBy { change: unsay(&subject, &Me::from(&me), id, comment).await? }))
}

async fn love<T: Subject>(
    State(subject): State<T>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    set_heart(&subject, &Me::from(&me), id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlove<T: Subject>(
    State(subject): State<T>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    set_heart(&subject, &Me::from(&me), id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What hubs of other homes can ask and say about the things of a subject. `area` is the one of its [`crate::Books`].
pub fn between_homes<T, S>(area: &str) -> Router<S>
where
    T: Subject + FromRef<S>,
    S: Clone + Send + Sync + 'static,
    Homes: FromRef<S>,
{
    Router::new()
        .route(&format!("/talk/{area}"), get(outlines::<T>).post(lent::<T>))
        .route(&format!("/talk/{area}/{{id}}"), post(hear::<T>))
        .layer(DefaultBodyLimit::max(64 * 1024))
}

async fn outlines<T: Subject>(State(subject): State<T>, home: FromHome) -> Reply<List<Outline>> {
    Ok(Json(List::whole(between::outlines(&subject, home.id, None).await?)))
}

async fn lent<T: Subject>(
    State(subject): State<T>,
    home: FromHome,
    Body(List { items: things, .. }): Body<List<Uuid>>,
) -> Reply<List<LentTalk>> {
    Ok(Json(List::whole(between::lent(&subject, home.id, &things[..things.len().min(BATCH)]).await?)))
}

async fn hear<T: Subject>(
    State(subject): State<T>,
    home: FromHome,
    Path(id): Path<Uuid>,
    Body(word): Body<Word>,
) -> Reply<LentTalk> {
    Ok(Json(between::hear(&subject, &home, id, word).await?))
}
