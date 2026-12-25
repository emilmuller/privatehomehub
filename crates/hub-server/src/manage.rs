use std::collections::HashMap;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{StatusCode, header::CONTENT_TYPE},
    response::IntoResponse,
    routing::{delete, get, post, put},
};
use hub_home::{ASSISTANT, Home, RestorePoints};
use hub_live::{Live, To};
use hub_protocol::{
    Carers, ChangeRole, Device, HubLink, InviteCreated, NewHubName, NewPerson, NewRestorePoint, Person, PersonPicture,
    PersonSummary, Place, ProblemCode, RestorePoint, RestorePointReason, Role, clean_name,
};
use hub_vault::{Vault, VaultError};
use hub_web::{Administrator, ApiError, Owner, SignedIn};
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
        .route("/assistant", get(assistant))
        .route("/assistant/name", put(name_assistant))
        .route("/people", get(people).post(add_person))
        .route("/people/{id}", delete(remove_person))
        .route("/people/{id}/name", put(rename_person))
        .route("/people/{id}/carers", put(look_after))
        .route("/people/{id}/role", put(change_role))
        .route("/people/{id}/invite", post(invite))
        .route("/people/{id}/account", delete(remove_account))
        .route("/people/{id}/account/restore", post(restore_account))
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
    vault.sign_out(&me, id).await?;
    live.tell(To::User(me.user_id), DEVICES);
    Ok(StatusCode::NO_CONTENT)
}

async fn rename_hub(
    State(vault): State<Vault>,
    State(live): State<Live>,
    _: Administrator,
    Json(new): Json<NewHubName>,
) -> Result<StatusCode, ApiError> {
    vault.rename_hub(&clean_name(&new.name)?).await?;
    live.tell(To::Everyone, ACCOUNTS);
    Ok(StatusCode::NO_CONTENT)
}

/// The AI as the family calls it.
async fn assistant(State(home): State<Home>, _: SignedIn) -> Result<Json<Person>, ApiError> {
    Ok(Json(home.assistant().await?))
}

/// It belongs to everybody at home, so anybody can name it.
async fn name_assistant(
    State(home): State<Home>,
    _: SignedIn,
    Json(new): Json<NewPerson>,
) -> Result<StatusCode, ApiError> {
    home.name_assistant(&clean_name(&new.name)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn people(
    State(home): State<Home>,
    State(vault): State<Vault>,
    _: SignedIn,
) -> Result<Json<Vec<PersonSummary>>, ApiError> {
    let mut accounts: HashMap<_, _> = vault.accounts().await?.into_iter().collect();
    let mut carers = vault.carers().await?;
    let mut removed: HashMap<_, _> = vault.removed_accounts().await?.into_iter().collect();
    let summary = |person: Person| PersonSummary {
        account: accounts.remove(&person.id),
        carers: carers.remove(&person.id).unwrap_or_default(),
        removed: removed.remove(&person.id),
        person,
    };
    Ok(Json(home.people().await?.into_iter().map(summary).collect()))
}

/// Whoever adds somebody looks after them, until somebody says otherwise or they have an account.
async fn add_person(
    State(home): State<Home>,
    State(vault): State<Vault>,
    me: SignedIn,
    Json(new): Json<NewPerson>,
) -> Result<(StatusCode, Json<Person>), ApiError> {
    let id = Uuid::now_v7();
    vault.look_after(id, &[me.person_id]).await?;
    let person = home.ensure_person(id, &clean_name(&new.name)?).await?;
    Ok((StatusCode::CREATED, Json(person)))
}

async fn rename_person(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    Json(new): Json<NewPerson>,
) -> Result<StatusCode, ApiError> {
    may_decide_for(&app, &me, person).await?;
    let renamed = [Person { id: person, name: clean_name(&new.name)? }];
    app.home.rename_people(&renamed).await?;
    // Private databases know people as well, if something in there is about them. The ones that nobody has opened yet
    // hear of it when somebody does.
    for private in app.private_homes.opened() {
        private.home.rename_people(&renamed).await?;
    }
    app.live.tell(To::Everyone, ACCOUNTS);
    Ok(StatusCode::NO_CONTENT)
}

/// Only for those without an account. What others made about them stays, such as photos and events.
async fn remove_person(State(app): State<App>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    may_look_after(&app, &me, person).await?;
    app.vault.has_no_removed_account(person).await?;
    app.files.forget_person(person).await?;
    for (user, _) in app.vault.owners().await? {
        app.private_homes.open(user).await?.home.remove_person(person).await?;
    }
    app.home.remove_person(person).await?;
    app.vault.forget_person(person).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn look_after(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    Json(carers): Json<Carers>,
) -> Result<StatusCode, ApiError> {
    may_look_after(&app, &me, person).await?;
    app.vault.look_after(person, &carers.people).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Only the owner says who the administrators are, so that none of them can shut the others out.
async fn change_role(
    State(app): State<App>,
    me: Owner,
    Path(person): Path<Uuid>,
    Json(change): Json<ChangeRole>,
) -> Result<StatusCode, ApiError> {
    let user = app.vault.change_role(&me, person, change.role).await?;
    if let Some(user) = user.filter(|_| change.role == Role::Administrator) {
        let by = app.home.person(me.person_id).await?.map_or_else(|| me.username.clone(), |person| person.name);
        let words = format!(
            "{by} made you an administrator. You can now invite people under “People”, and change the hub's settings, \
             backups and connections under “Settings”."
        );
        if let Err(error) = app.agents.tell(user, person, "You're an administrator now", &words).await {
            tracing::warn!("Somebody was not told that they are an administrator: {error:#}");
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// For somebody who moves out, or a device in the wrong hands. Everything of theirs waits for them, and the hub does
/// nothing more for them until the account is restored.
async fn remove_account(
    State(app): State<App>,
    me: Administrator,
    Path(person): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let user = app.vault.remove_account(&me, person).await?;
    // Ends what their devices still listen to.
    app.live.tell(To::User(user), DEVICES);
    app.agents.let_go(user);
    app.mail.let_go(user);
    app.sources.set_resting(user, true);
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_account(
    State(app): State<App>,
    me: Administrator,
    Path(person): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let user = app.vault.restore_account(&me, person).await?;
    app.mail.take_up(user).await;
    app.sources.set_resting(user, false);
    app.agents.clone().resume(vec![(user, person)]).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn invite(
    State(app): State<App>,
    me: Administrator,
    Path(person): Path<Uuid>,
) -> Result<(StatusCode, Json<InviteCreated>), ApiError> {
    app.home.person(person).await?.ok_or(VaultError::NotFound)?;
    let (secret, expires_at) = app.vault.join_link(person, me.user_id).await?;
    // They may live elsewhere.
    let link = HubLink { place: app.away.place().await.map(short), ..app.about.link(secret) };
    Ok((StatusCode::CREATED, Json(InviteCreated { link: link.to_string(), expires_at })))
}

/// People send links to each other, so they should not get longer than they have to be. Whoever finds the hub at a relay
/// hears the rest there.
fn short(place: Place) -> Place {
    if place.relays.is_empty() { place } else { Place { addresses: vec![], ..place } }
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
    may_decide_for(&app, &me, person).await?;
    let picture = tokio::task::spawn_blocking(move || hub_media::face(&picture))
        .await
        .map_err(ApiError::internal)?
        .map_err(|_| ApiError::refused("The hub can't read this picture"))?;
    app.vault.set_picture(person, &picture).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_picture(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    may_decide_for(&app, &me, person).await?;
    app.vault.remove_picture(person).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Everybody decides for themselves, and whoever looks after them for those who have no account.
async fn may_decide_for(app: &App, me: &SignedIn, person: Uuid) -> Result<(), ApiError> {
    if person == me.person_id || person == ASSISTANT {
        return Ok(());
    }
    let person = app.home.person(person).await?.ok_or(VaultError::NotFound)?;
    if !app.vault.decides_for(me.user_id, &[person.id]).await?.is_empty() {
        return Ok(());
    }
    let words = match app.vault.account_of(person.id).await? {
        Some(_) => format!("Only {} can change this", person.name),
        None => format!("Only people who manage {} can change this", person.name),
    };
    Err(ApiError::new(ProblemCode::NotAllowed, words))
}

/// For what makes no sense for somebody who has an account.
async fn may_look_after(app: &App, me: &SignedIn, person: Uuid) -> Result<(), ApiError> {
    if app.vault.account_of(person).await?.is_some() {
        return Err(ApiError::new(ProblemCode::NotAllowed, "People with an account manage themselves"));
    }
    may_decide_for(app, me, person).await
}

async fn restore_points(
    State(points): State<RestorePoints>,
    _: Administrator,
) -> Result<Json<Vec<RestorePoint>>, ApiError> {
    Ok(Json(points.list().await?))
}

async fn create_restore_point(
    State(points): State<RestorePoints>,
    State(live): State<Live>,
    _: Administrator,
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
    _: Administrator,
    Path(id): Path<Uuid>,
) -> Result<Json<RestorePoint>, ApiError> {
    let replaced = tokio::spawn(async move { points.restore(id).await }).await.map_err(ApiError::internal)??;
    live.tell_everything(To::Everyone);
    tracing::info!("Went back to restore point {id}");
    Ok(Json(replaced))
}
