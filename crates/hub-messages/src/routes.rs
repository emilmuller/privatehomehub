use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::{StatusCode, header::CONTENT_LENGTH},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use futures::{StreamExt, TryStreamExt};
use hub_protocol::{
    Bytes,
    chats::*,
    meet::{Decision, Guest, GuestDoor, NewGuestLink},
};
use hub_reach::FlowsWith;
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{GuestWish, Messages, Sender};

/// The door of a chat with hundreds of devices is a few megabytes.
pub(crate) const LARGEST_LETTER: usize = 8 * 1024 * 1024;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    messages: Messages,
}

pub fn router(gate: Gate, messages: Messages) -> Router {
    Router::new()
        .route("/chats", get(chats).post(start))
        .route("/chats/contacts", get(contacts))
        .route("/chats/contacts/ask", post(ask_for_contacts))
        .route("/chats/identity", put(set_identity))
        .route("/chats/archive", get(archive).post(put_away))
        .route("/chats/positions", get(positions))
        .route("/chats/{id}/positions/{share}", put(put_position).delete(end_position))
        .route("/chats/signals", get(signals))
        .route("/chats/{id}/signals", post(signal))
        .route("/chats/calls", get(going_calls))
        .route("/chats/{id}/call", post(join_call).delete(leave_call))
        .route("/chats/guests", get(guests))
        .route("/chats/{id}/guests/door", get(guest_door))
        .route("/chats/{id}/guests/links", post(keep_link))
        .route("/chats/{id}/guests/links/{link}", delete(revoke_link))
        .route("/chats/{id}/guests/{guest}", put(decide_guest))
        .route("/chats/{id}/guests/{guest}/room", put(tell_guest))
        .route("/old-chats", get(old_chats))
        .route("/old-chats/{id}", post(begin_old_chat).put(cover_old_chat).delete(delete_old_chat))
        .route("/old-chats/{id}/pages/{page}", get(old_page).put(put_old_page))
        .route("/chats/{id}/letters", get(letters).post(post_letter))
        .route("/chats/{id}/door", get(door))
        .route("/chats/{id}/read", post(read))
        .route("/chats/{id}/options", put(set_options))
        .route("/chats/{id}/writing", post(writing))
        .layer(DefaultBodyLimit::max(LARGEST_LETTER))
        .merge(
            Router::new()
                .route("/chats/{id}/files/{file}", get(file).put(keep_file).delete(take_back_file))
                .layer(DefaultBodyLimit::disable()),
        )
        .with_state(RouterState { gate, messages })
}

type Result<T> = std::result::Result<T, ApiError>;

fn sender(messages: &Messages, me: &SignedIn) -> Sender {
    Sender { address: messages.here(me.user_id), device: me.device_id }
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: i64,
}

async fn chats(State(messages): State<Messages>, me: SignedIn) -> Result<Json<Vec<Chat>>> {
    Ok(Json(messages.chats(sender(&messages, &me)).await?))
}

async fn start(State(messages): State<Messages>, me: SignedIn, Body(new): Body<NewChat>) -> Result<StatusCode> {
    messages.start(sender(&messages, &me), &new).await?;
    Ok(StatusCode::CREATED)
}

async fn contacts(State(messages): State<Messages>, _: SignedIn) -> Result<Json<Vec<Contact>>> {
    Ok(Json(messages.contacts().await?))
}

async fn set_identity(
    State(messages): State<Messages>,
    me: SignedIn,
    Body(identity): Body<PublicIdentity>,
) -> Result<StatusCode> {
    messages.set_identity(me.user_id, &identity, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn letters(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    Query(After { after }): Query<After>,
) -> Result<Json<Vec<Letter>>> {
    Ok(Json(messages.letters(sender(&messages, &me), chat, after).await?))
}

async fn post_letter(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    Body(letter): Body<NewLetter>,
) -> Result<Json<Posted>> {
    Ok(Json(messages.post(sender(&messages, &me), chat, &letter).await?))
}

async fn door(State(messages): State<Messages>, me: SignedIn, Path(chat): Path<Uuid>) -> Result<Json<ChatDoor>> {
    Ok(Json(messages.door(sender(&messages, &me), chat).await?))
}

async fn ask_for_contacts(
    State(messages): State<Messages>,
    me: SignedIn,
    Body(people): Body<Vec<Address>>,
) -> Result<StatusCode> {
    messages.ask_for_contacts(sender(&messages, &me), &people).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn read(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    Body(up_to): Body<ReadUpTo>,
) -> Result<StatusCode> {
    messages.read(sender(&messages, &me), chat, up_to.number).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_options(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    Body(options): Body<ChatOptions>,
) -> Result<StatusCode> {
    messages.set_options(sender(&messages, &me), chat, options).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn writing(State(messages): State<Messages>, me: SignedIn, Path(chat): Path<Uuid>) -> Result<StatusCode> {
    messages.writing(sender(&messages, &me), chat).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn positions(State(messages): State<Messages>, me: SignedIn) -> Result<Json<Vec<SealedPosition>>> {
    Ok(Json(messages.positions(sender(&messages, &me)).await?))
}

async fn put_position(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, share)): Path<(Uuid, Uuid)>,
    Body(position): Body<NewPosition>,
) -> Result<StatusCode> {
    messages.put_position(sender(&messages, &me), chat, share, &position).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn end_position(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, share)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    messages.end_position(sender(&messages, &me), chat, share).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn signals(
    State(messages): State<Messages>,
    me: SignedIn,
    Query(After { after }): Query<After>,
) -> Result<Json<Vec<SealedSignal>>> {
    Ok(Json(messages.signals(sender(&messages, &me), after).await?))
}

async fn signal(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    Body(new): Body<NewSignal>,
) -> Result<StatusCode> {
    messages.signal(sender(&messages, &me), chat, &new).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn going_calls(State(messages): State<Messages>, me: SignedIn) -> Result<Json<Vec<GoingCall>>> {
    Ok(Json(messages.going_calls(sender(&messages, &me)).await?))
}

async fn join_call(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    away: Option<Extension<FlowsWith>>,
    Body(join): Body<JoinCall>,
) -> Result<Json<JoinedCall>> {
    Ok(Json(messages.join_call(sender(&messages, &me), chat, join, away.map(|it| it.0)).await?))
}

async fn leave_call(State(messages): State<Messages>, me: SignedIn, Path(chat): Path<Uuid>) -> Result<Json<LeftCall>> {
    Ok(Json(messages.leave_call(sender(&messages, &me), chat).await?))
}

async fn guest_door(State(messages): State<Messages>, me: SignedIn, Path(chat): Path<Uuid>) -> Result<Json<GuestDoor>> {
    Ok(Json(messages.guest_door(sender(&messages, &me), chat).await?))
}

async fn guests(State(messages): State<Messages>, me: SignedIn) -> Result<Json<Vec<Guest>>> {
    Ok(Json(messages.guests(sender(&messages, &me)).await?))
}

async fn keep_link(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    Body(link): Body<NewGuestLink>,
) -> Result<StatusCode> {
    messages.with_guests(sender(&messages, &me), chat, GuestWish::Link(link)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke_link(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, link)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    messages.with_guests(sender(&messages, &me), chat, GuestWish::Revoke(link)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn decide_guest(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, guest)): Path<(Uuid, Uuid)>,
    Body(decision): Body<Decision>,
) -> Result<StatusCode> {
    messages.with_guests(sender(&messages, &me), chat, GuestWish::Decide { guest, decision }).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn tell_guest(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, guest)): Path<(Uuid, Uuid)>,
    Body(room): Body<Bytes>,
) -> Result<StatusCode> {
    messages.with_guests(sender(&messages, &me), chat, GuestWish::Tell { guest, room }).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn archive(
    State(messages): State<Messages>,
    me: SignedIn,
    Query(After { after }): Query<After>,
) -> Result<Json<ArchivePage>> {
    Ok(Json(messages.archive(sender(&messages, &me), after).await?))
}

async fn put_away(
    State(messages): State<Messages>,
    me: SignedIn,
    Body(items): Body<Vec<Archived>>,
) -> Result<StatusCode> {
    messages.put_away(sender(&messages, &me), &items).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn old_chats(State(messages): State<Messages>, me: SignedIn) -> Result<Json<Vec<OldChatCover>>> {
    Ok(Json(messages.old_chats(sender(&messages, &me)).await?))
}

async fn begin_old_chat(State(messages): State<Messages>, me: SignedIn, Path(chat): Path<Uuid>) -> Result<StatusCode> {
    messages.begin_old_chat(sender(&messages, &me), chat).await?;
    Ok(StatusCode::CREATED)
}

async fn cover_old_chat(
    State(messages): State<Messages>,
    me: SignedIn,
    Path(chat): Path<Uuid>,
    Body(cover): Body<NewOldChatCover>,
) -> Result<StatusCode> {
    messages.cover_old_chat(sender(&messages, &me), chat, &cover).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_old_chat(State(messages): State<Messages>, me: SignedIn, Path(chat): Path<Uuid>) -> Result<StatusCode> {
    messages.delete_old_chat(sender(&messages, &me), chat).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn old_page(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, page)): Path<(Uuid, Uuid)>,
) -> Result<Json<hub_protocol::Bytes>> {
    Ok(Json(messages.old_page(sender(&messages, &me), chat, page).await?))
}

async fn put_old_page(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, page)): Path<(Uuid, Uuid)>,
    Body(data): Body<hub_protocol::Bytes>,
) -> Result<StatusCode> {
    messages.put_old_page(sender(&messages, &me), chat, page, data.as_ref()).await?;
    Ok(StatusCode::CREATED)
}

async fn keep_file(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, file)): Path<(Uuid, Uuid)>,
    body: axum::body::Body,
) -> Result<StatusCode> {
    let sealed = body.into_data_stream().map_err(|error| std::io::Error::other(error).into()).boxed();
    messages.keep_file(sender(&messages, &me), chat, file, sealed).await?;
    Ok(StatusCode::CREATED)
}

async fn file(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, file)): Path<(Uuid, Uuid)>,
) -> Result<Response> {
    let (size, sealed) = messages.file(sender(&messages, &me), chat, file).await?;
    let mut response = axum::body::Body::from_stream(sealed).into_response();
    response.headers_mut().insert(CONTENT_LENGTH, size.into());
    Ok(response)
}

async fn take_back_file(
    State(messages): State<Messages>,
    me: SignedIn,
    Path((chat, file)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    messages.take_back_file(sender(&messages, &me), chat, file).await?;
    Ok(StatusCode::NO_CONTENT)
}
