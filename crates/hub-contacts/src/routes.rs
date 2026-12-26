use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use hub_protocol::{
    Audience,
    contacts::{self, Contact, ContactsFile, EditContact, ImportContacts, ImportedContacts, Introduce, Known},
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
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
        .route("/contacts", get(all).post(add))
        .route("/contacts/find", get(find))
        .route("/contacts/{id}", get(one).put(save).delete(remove))
        .route("/contacts/known", put(introduce))
        .route("/contacts/export/{audience}", get(export))
        .route("/contacts/look", post(look_into).layer(DefaultBodyLimit::max(LARGEST_FILE)))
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

async fn one(State(contacts): State<Contacts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Json<Contact>> {
    Ok(Json(contacts.one((&me).into(), id).await?))
}

#[derive(Deserialize)]
struct Find {
    /// All of them if it is left out.
    #[serde(default)]
    text: String,
}

async fn find(State(contacts): State<Contacts>, me: SignedIn, Query(find): Query<Find>) -> Reply<Json<Vec<Contact>>> {
    Ok(Json(contacts.search((&me).into(), &find.text).await?))
}

async fn add(State(contacts): State<Contacts>, me: SignedIn, Body(new): Body<EditContact>) -> Reply<Json<Contact>> {
    Ok(Json(contacts.save((&me).into(), Uuid::now_v7(), new).await?))
}

async fn save(
    State(contacts): State<Contacts>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(edit): Body<EditContact>,
) -> Reply<Json<Contact>> {
    Ok(Json(contacts.save((&me).into(), id, edit).await?))
}

async fn remove(State(contacts): State<Contacts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<StatusCode> {
    contacts.remove((&me).into(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn introduce(
    State(contacts): State<Contacts>,
    me: SignedIn,
    Body(whose): Body<Introduce>,
) -> Reply<Json<Option<Known>>> {
    Ok(Json(contacts.introduce((&me).into(), &whose).await?))
}

/// As a file that phones and other services can read.
async fn export(State(contacts): State<Contacts>, me: SignedIn, Path(audience): Path<Audience>) -> Reply<Response> {
    let file = contacts.export((&me).into(), audience).await?;
    Ok(([(header::CONTENT_TYPE, "text/vcard; charset=utf-8")], file).into_response())
}

async fn look_into(_: SignedIn, Body(file): Body<ImportContacts>) -> Reply<Json<ContactsFile>> {
    Ok(Json(Contacts::look_into(&file)?))
}

async fn import(
    State(contacts): State<Contacts>,
    me: SignedIn,
    Body(file): Body<ImportContacts>,
) -> Reply<Json<ImportedContacts>> {
    Ok(Json(contacts.import((&me).into(), &file).await?))
}
