use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    routing::get,
};
use hub_index::{Key, Reader};
use hub_protocol::attachments::{Attachments as Around, ChangeAttachments, WithAttachments};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Attachments, AttachmentsError};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    attachments: Attachments,
}

/// It is the same for everything that the search knows, with the same names for the parts of the hub.
pub fn router(gate: Gate, attachments: Attachments) -> Router {
    Router::new()
        .route("/attachments", get(all))
        .route("/attachments/{source}/{id}", get(around).post(change))
        .with_state(RouterState { gate, attachments })
}

impl From<AttachmentsError> for ApiError {
    fn from(error: AttachmentsError) -> Self {
        match error {
            AttachmentsError::NotFound => Self::not_found(),
            AttachmentsError::Refused(words) => Self::refused(words),
            AttachmentsError::Index(error) => error.into(),
            AttachmentsError::Home(error) => error.into(),
            AttachmentsError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

async fn all(State(attachments): State<Attachments>, me: SignedIn) -> Reply<Vec<WithAttachments>> {
    Ok(Json(attachments.all(&Reader::from(&me)).await?))
}

async fn around(
    State(attachments): State<Attachments>,
    me: SignedIn,
    Path((source, id)): Path<(String, Uuid)>,
) -> Reply<Around> {
    Ok(Json(attachments.around(&Reader::from(&me), &Key::new(source, id)).await?))
}

/// Answers with all that is there afterwards.
async fn change(
    State(attachments): State<Attachments>,
    me: SignedIn,
    Path((source, id)): Path<(String, Uuid)>,
    Body(change): Body<ChangeAttachments>,
) -> Reply<Around> {
    let (reader, to) = (Reader::from(&me), Key::new(source, id));
    attachments.change(&reader, Some(me.user_id), &to, &change).await?;
    Ok(Json(attachments.around(&reader, &to).await?))
}
