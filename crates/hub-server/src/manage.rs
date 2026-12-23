use std::collections::HashMap;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{StatusCode, header::CONTENT_TYPE},
    response::IntoResponse,
    routing::{delete, get, post, put},
};
use hub_home::{Home, RestorePoints};
use hub_live::{Live, To};
use hub_protocol::{
    Device, InviteCreated, NewHubName, NewPerson, NewRestorePoint, Person, PersonPicture, PersonSummary, ProblemCode,
    RestorePoint, RestorePointReason, Role, clean_name,
};
use hub_vault::{Vault, VaultError};
use hub_web::{ApiError, Owner, SignedIn};
use uuid::Uuid;

use crate::{
    app::App,
    live::{ACCOUNTS, DEVICES},
};

/// Apps cut out the face before they send it, so nobody ever sends more.
const LARGEST_PICTURE: usize = 8 << 20;

pub fn router() -> Router<App> {
    Router::new()
        .route("/devices", get(devices))
        .route("/devices/{id}", delete(sign_out_device))
        .route("/hub/name", put(rename_hub))
        .route("/people", get(people).post(add_person))
        .route("/people/{id}/invite", post(invite))
        .route("/people/pictures", get(pictures))
        .route(
            "/people/{id}/picture",
            get(picture).put(choose_picture).delete(remove_picture).layer(DefaultBodyLimit::max(LARGEST_PICTURE)),
        )
        .route("/restore-points", get(restore_points).post(create_restore_point))
        .route("/restore-points/{id}/restore", post(restore))
}

async fn devices(State(vault): State<Vault>, me: SignedIn) -> Result<Json<Vec<Device>>, ApiError> {
    Ok(Json(vault.devices(me.user_id, me.device_id).await?))
}

async fn sign_out_device(
    State(vault): State<Vault>,
    State(live): State<Live>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    vault.sign_out(me.user_id, id).await?;
    live.tell(To::User(me.user_id), DEVICES);
    Ok(StatusCode::NO_CONTENT)
}

async fn rename_hub(
    State(vault): State<Vault>,
    State(live): State<Live>,
    _: Owner,
    Json(new): Json<NewHubName>,
) -> Result<StatusCode, ApiError> {
    vault.rename_hub(&clean_name(&new.name)?).await?;
    live.tell(To::Everyone, ACCOUNTS);
    Ok(StatusCode::NO_CONTENT)
}

async fn people(
    State(home): State<Home>,
    State(vault): State<Vault>,
    _: SignedIn,
) -> Result<Json<Vec<PersonSummary>>, ApiError> {
    let mut accounts: HashMap<_, _> = vault.accounts().await?.into_iter().collect();
    let people = home.people().await?;
    Ok(Json(people.into_iter().map(|person| PersonSummary { account: accounts.remove(&person.id), person }).collect()))
}

async fn add_person(
    State(home): State<Home>,
    _: SignedIn,
    Json(new): Json<NewPerson>,
) -> Result<(StatusCode, Json<Person>), ApiError> {
    let person = home.ensure_person(Uuid::now_v7(), &clean_name(&new.name)?).await?;
    Ok((StatusCode::CREATED, Json(person)))
}

async fn invite(
    State(app): State<App>,
    me: Owner,
    Path(person): Path<Uuid>,
) -> Result<(StatusCode, Json<InviteCreated>), ApiError> {
    app.home.person(person).await?.ok_or(VaultError::NotFound)?;
    let (secret, expires_at) = app.vault.join_link(person, me.user_id).await?;
    Ok((StatusCode::CREATED, Json(InviteCreated { link: app.about.link(secret).to_string(), expires_at })))
}

async fn pictures(State(vault): State<Vault>, _: SignedIn) -> Result<Json<Vec<PersonPicture>>, ApiError> {
    Ok(Json(vault.pictures().await?))
}

async fn picture(
    State(vault): State<Vault>,
    _: SignedIn,
    Path(person): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let picture = vault.picture(person).await?.ok_or_else(ApiError::not_found)?;
    Ok(([(CONTENT_TYPE, "image/jpeg")], picture))
}

async fn choose_picture(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    picture: Bytes,
) -> Result<StatusCode, ApiError> {
    may_choose_for(&app, &me, person).await?;
    let picture = tokio::task::spawn_blocking(move || hub_media::face(&picture))
        .await
        .map_err(ApiError::internal)?
        .map_err(|_| ApiError::refused("The hub cannot read this picture"))?;
    app.vault.set_picture(person, &picture).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_picture(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    may_choose_for(&app, &me, person).await?;
    app.vault.remove_picture(person).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Everybody chooses their own picture. The owner does it for those who cannot, because they have no account.
async fn may_choose_for(app: &App, me: &SignedIn, person: Uuid) -> Result<(), ApiError> {
    if person == me.person_id {
        return Ok(());
    }
    let person = app.home.person(person).await?.ok_or(VaultError::NotFound)?;
    let words = match app.vault.account_of(person.id).await? {
        Some(_) => format!("Only {} can choose this picture", person.name),
        None if me.role != Role::Owner => "Only the owner of the hub can do this".into(),
        None => return Ok(()),
    };
    Err(ApiError::new(ProblemCode::NotAllowed, words))
}

async fn restore_points(State(points): State<RestorePoints>, _: Owner) -> Result<Json<Vec<RestorePoint>>, ApiError> {
    Ok(Json(points.list().await?))
}

async fn create_restore_point(
    State(points): State<RestorePoints>,
    State(live): State<Live>,
    _: Owner,
    Json(new): Json<NewRestorePoint>,
) -> Result<(StatusCode, Json<RestorePoint>), ApiError> {
    let label = clean_name(&new.label)?;
    // On its own task, so that the copy is finished even if the app hangs up in the meantime.
    let point = tokio::spawn(async move { points.create(&label, RestorePointReason::Manual).await })
        .await
        .map_err(ApiError::internal)??;
    live.tell_everything(To::Everyone);
    Ok((StatusCode::CREATED, Json(point)))
}

async fn restore(
    State(points): State<RestorePoints>,
    State(live): State<Live>,
    _: Owner,
    Path(id): Path<Uuid>,
) -> Result<Json<RestorePoint>, ApiError> {
    let replaced = tokio::spawn(async move { points.restore(id).await }).await.map_err(ApiError::internal)??;
    live.tell_everything(To::Everyone);
    tracing::info!("Went back to restore point {id}");
    Ok(Json(replaced))
}
