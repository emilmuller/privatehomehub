use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use hub_protocol::{
    Audience,
    contacts::{self, Contact, ImportContacts, ImportedContacts},
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Contacts, ContactsError};

/// Phones put a photo of everybody into the file.
const LARGEST_FILE: usize = 64 * 1024 * 1024;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    contacts: Contacts,
}

pub fn router(gate: Gate, contacts: Contacts) -> Router {
    Router::new()
        .route("/contacts", get(all))
        .route("/contacts/{id}", put(save).delete(remove))
        .route("/contacts/export/{audience}", get(export))
        .route("/contacts/import", post(import).layer(DefaultBodyLimit::max(LARGEST_FILE)))
        .with_state(RouterState { gate, contacts })
}

impl From<ContactsError> for ApiError {
    fn from(error: ContactsError) -> Self {
        match error {
            ContactsError::NotFound => Self::not_found(),
            ContactsError::Name(error) => Self::refused(format!("A name {error}")),
            ContactsError::Refused(words) => Self::refused(words),
            ContactsError::Home(error) => error.into(),
            ContactsError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<T, ApiError>;

async fn all(State(contacts): State<Contacts>, me: SignedIn) -> Reply<Json<contacts::Contacts>> {
    Ok(Json(contacts.all((&me).into()).await?))
}

async fn save(
    State(contacts): State<Contacts>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(contact): Body<Contact>,
) -> Reply<StatusCode> {
    contacts.save((&me).into(), Contact { id, ..contact }).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(State(contacts): State<Contacts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<StatusCode> {
    contacts.remove((&me).into(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// As a file that phones and other services can read.
async fn export(State(contacts): State<Contacts>, me: SignedIn, Path(audience): Path<Audience>) -> Reply<Response> {
    let file = contacts.export((&me).into(), audience).await?;
    Ok(([(header::CONTENT_TYPE, "text/vcard; charset=utf-8")], file).into_response())
}

async fn import(
    State(contacts): State<Contacts>,
    me: SignedIn,
    Body(file): Body<ImportContacts>,
) -> Reply<Json<ImportedContacts>> {
    Ok(Json(contacts.import((&me).into(), &file).await?))
}
