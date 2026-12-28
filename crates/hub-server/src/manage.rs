use std::collections::HashMap;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{StatusCode, header::CONTENT_TYPE},
    response::IntoResponse,
    routing::{delete, get, post, put},
};
use hub_contacts::{MovedIn, NewPicture};
use hub_home::{ASSISTANT, Home, RestorePoints};
use hub_live::{Live, To};
use hub_protocol::{
    Carers, ChangeRole, Device, HubLink, InviteCreated, NewDeviceName, NewHubName, NewInvite, NewPerson,
    NewRestorePoint, Person, PersonPicture, PersonSummary, Place, ProblemCode, RestorePoint, RestorePointReason, Role,
    clean_name,
    contacts::{AtHome, PictureFrom, Ways},
};
use hub_vault::{DEVICES, SignedInDevice, Vault, VaultError};
use hub_web::{Administrator, ApiError, Owner, SignedIn};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{app::App, databases::know_everybody, erase, live::ACCOUNTS};

/// Apps cut out the face before they send it, so nobody ever sends more.
const LARGEST_PICTURE: usize = 8 << 20;

pub fn router() -> Router<App> {
    Router::new()
        .route("/devices", get(devices))
        .route("/devices/{id}", delete(sign_out_device))
        .route("/devices/{id}/name", put(rename_device))
        .route("/hub/name", put(rename_hub))
        .route("/assistant", get(assistant))
        .route("/assistant/name", put(name_assistant))
        .route("/people", get(people).post(add_person))
        .route("/people/{id}", delete(remove_person))
        .route("/people/{id}/name", put(rename_person))
        .route("/people/{id}/ways", put(save_ways))
        .route("/people/{id}/at-home", put(set_at_home))
        .route("/people/{id}/carers", put(look_after).delete(hand_over))
        .route("/people/{id}/role", put(change_role))
        .route("/people/{id}/invite", post(invite))
        .route("/people/{id}/password-link", post(password_link))
        .route("/people/{id}/devices", get(devices_of))
        .route("/people/{id}/devices/{device}", delete(sign_out_device_of))
        .route("/people/{id}/account", delete(remove_account))
        .route("/people/{id}/account/restore", post(restore_account))
        .route("/people/{id}/account/permanently", delete(delete_account))
        .route("/people/pictures", get(pictures))
        .route(
            "/people/{id}/picture",
            get(picture).put(choose_picture).delete(remove_picture).layer(DefaultBodyLimit::max(LARGEST_PICTURE)),
        )
        .route("/restore-points", get(restore_points).post(create_restore_point))
        .route("/restore-points/{id}", delete(delete_restore_point))
        .route("/restore-points/{id}/restore", post(restore))
}

async fn devices(State(vault): State<Vault>, me: SignedIn) -> Result<Json<Vec<Device>>, ApiError> {
    Ok(Json(vault.devices(me.user_id, me.device_id).await?))
}

async fn sign_out_device(State(app): State<App>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    app.vault.sign_out(&me, id).await?;
    app.devices_changed(me.user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn rename_device(
    State(app): State<App>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Json(new): Json<NewDeviceName>,
) -> Result<StatusCode, ApiError> {
    app.vault.rename_device(me.user_id, id, &clean_name(&new.name)?).await?;
    app.agents.devices_renamed(me.user_id, me.person_id).await.map_err(ApiError::internal)?;
    app.devices_changed(me.user_id).await?;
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
    Ok(Json(everybody(&home, &vault).await?))
}

/// Whom the home knows, and who of them has an account.
pub async fn everybody(home: &Home, vault: &Vault) -> anyhow::Result<Vec<PersonSummary>> {
    let mut accounts: HashMap<_, _> = vault.accounts().await?.into_iter().collect();
    let mut carers = vault.carers().await?;
    let mut removed: HashMap<_, _> = vault.removed_accounts().await?.into_iter().collect();
    let mut birthdays = home.birthdays().await?;
    let summary = |person: Person| PersonSummary {
        birthday: birthdays.remove(&person.id),
        account: accounts.remove(&person.id),
        carers: carers.remove(&person.id).unwrap_or_default(),
        removed: removed.remove(&person.id),
        person,
    };
    Ok(home.people().await?.into_iter().map(summary).collect())
}

/// Whoever adds somebody looks after them, until somebody says otherwise or they have an account. If a child does, it is
/// whoever looks after that child.
async fn add_person(
    State(home): State<Home>,
    State(vault): State<Vault>,
    me: SignedIn,
    Json(new): Json<NewPerson>,
) -> Result<(StatusCode, Json<Person>), ApiError> {
    let id = Uuid::now_v7();
    vault.look_after(id, &carers_for(&vault, &me).await?).await?;
    let person = home.ensure_person(id, &clean_name(&new.name)?).await?;
    Ok((StatusCode::CREATED, Json(person)))
}

async fn carers_for(vault: &Vault, me: &SignedInDevice) -> Result<Vec<Uuid>, ApiError> {
    Ok(match me.role {
        Role::Child => vault.carers().await?.remove(&me.person_id).unwrap_or_default(),
        _ => vec![me.person_id],
    })
}

/// Somebody whom people know moves in, or somebody at home moves out. They stay the same person, with everything about them.
async fn set_at_home(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    Json(AtHome { at_home }): Json<AtHome>,
) -> Result<StatusCode, ApiError> {
    if at_home == app.home.person(person).await?.is_some() {
        return Ok(StatusCode::NO_CONTENT);
    }
    // On its own task, so that all of it is done even if the app hangs up in the meantime.
    let moving = tokio::spawn(async move {
        if at_home { move_in(&app, &me, person).await } else { move_out(&app, &me, person).await }
    });
    moving.await.map_err(ApiError::internal)??;
    Ok(StatusCode::NO_CONTENT)
}

/// Whoever says so looks after them, like somebody who is new.
async fn move_in(app: &App, me: &SignedIn, person: Uuid) -> Result<(), ApiError> {
    let MovedIn { person, picture, comes_to } = app.contacts.move_in(me.into(), person).await?;
    app.vault.look_after(person.id, &carers_for(&app.vault, me).await?).await?;
    if let Some(picture) = picture {
        app.vault.set_picture(person.id, &picture).await?;
    }
    app.files.moved_in(&person).await?;
    hub_calendar::moved_in(&app.home, person.id, &comes_to).await?;
    for owner in owners(app).await? {
        if let Some(own) = app.private_homes.open_if_there(owner).await? {
            hub_calendar::moved_in(&own.home, person.id, &comes_to).await?;
        }
    }
    app.live.tell(To::Everyone, ACCOUNTS);
    Ok(())
}

/// Only for those without an account. Everyone at home still knows them, but they are in no group any more, and nobody
/// recognizes their face.
async fn move_out(app: &App, me: &SignedIn, person: Uuid) -> Result<(), ApiError> {
    may_look_after(app, me, person).await?;
    if app.vault.account_of(person).await?.is_some() {
        return Err(ApiError::refused("Remove the account first"));
    }
    app.vault.has_no_removed_account(person).await?;
    let there = app.home.person(person).await?.ok_or(VaultError::NotFound)?;
    let picture = app.vault.picture(person).await?;
    app.contacts.move_out(&there).await?;
    app.files.moved_out(person).await?;
    leave_groups(app, person).await?;
    if let Some(content) = picture {
        let contact = app.contacts.one(me.into(), person).await?;
        let picture = NewPicture { content, from: PictureFrom::Chosen };
        app.contacts.keep_picture(me.into(), &contact, picture).await?;
    }
    app.vault.forget_person(person).await?;
    app.live.tell(To::Everyone, ACCOUNTS);
    Ok(())
}

/// Whoever has something private, and every group.
async fn owners(app: &App) -> Result<Vec<Uuid>, ApiError> {
    let accounts = app.vault.owners().await?.into_iter().map(|(user, _)| user);
    Ok(accounts.chain(app.private_homes.circles().all().into_iter().map(|circle| circle.id)).collect())
}

async fn leave_groups(app: &App, person: Uuid) -> Result<(), ApiError> {
    let circles = app.private_homes.circles();
    circles.forget(person).await?;
    // Nobody could ever get to what is in these again.
    for circle in circles.expired(Timestamp::now()) {
        erase::group(app, circle).await?;
    }
    Ok(())
}

async fn rename_person(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    Json(new): Json<NewPerson>,
) -> Result<StatusCode, ApiError> {
    may_decide_for(&app, &me, person).await?;
    app.home.rename_person(person, &clean_name(&new.name)?).await?;
    app.live.tell(To::Everyone, ACCOUNTS);
    Ok(StatusCode::NO_CONTENT)
}

/// How to reach somebody who lives here. Everyone at home sees it.
async fn save_ways(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    Json(ways): Json<Ways>,
) -> Result<StatusCode, ApiError> {
    may_decide_for(&app, &me, person).await?;
    app.contacts.save_person(person, ways).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Only for those without an account. What others made about them stays, such as photos and events.
async fn remove_person(State(app): State<App>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    may_look_after(&app, &me, person).await?;
    if app.vault.account_of(person).await?.is_some() {
        return Err(ApiError::refused("Remove the account first"));
    }
    app.vault.has_no_removed_account(person).await?;
    app.files.forget_person(person).await?;
    leave_groups(&app, person).await?;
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

/// A child is old enough. The account is like any other from now on.
async fn hand_over(State(app): State<App>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    may_look_after(&app, &me, person).await?;
    let user = app.vault.hand_over(&me, person).await?;
    app.permissions().changed(user).await;
    let words = format!(
        "{} handed your account over to you. From now on, nobody else can change your profile, reset your password or \
         decide who can contact you.",
        name_of(&app, &me).await?
    );
    say(&app, user, person, "You manage your account now", &words).await;
    Ok(StatusCode::NO_CONTENT)
}

/// For a child that has forgotten the password. Whoever has the link gets into the account, so the child hears of it.
async fn password_link(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
) -> Result<(StatusCode, Json<InviteCreated>), ApiError> {
    let child = child(&app, &me, person).await?;
    let (secret, expires_at) = app.vault.recover_link(&child.username, Some(me.user_id)).await?;
    let words = format!(
        "{} created a link to choose a new password for your account. Whoever uses it can sign in as you.",
        name_of(&app, &me).await?
    );
    say(&app, child.user_id, person, "Someone can reset your password", &words).await;
    Ok((StatusCode::CREATED, Json(created(&app, secret, expires_at).await)))
}

/// Where a child is signed in.
async fn devices_of(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
) -> Result<Json<Vec<Device>>, ApiError> {
    let child = child(&app, &me, person).await?;
    Ok(Json(app.vault.devices(child.user_id, child.device_id).await?))
}

/// Such as a tablet that was left on the bus.
async fn sign_out_device_of(
    State(app): State<App>,
    me: SignedIn,
    Path((person, device)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let child = child(&app, &me, person).await?;
    app.vault.sign_out(&child, device).await?;
    app.devices_changed(child.user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The account of a child that whoever asks looks after.
async fn child(app: &App, me: &SignedIn, person: Uuid) -> Result<SignedInDevice, ApiError> {
    may_look_after(app, me, person).await?;
    let account = app.vault.owners().await?.into_iter().find(|(_, owner)| *owner == person);
    let (user, _) = account.ok_or(VaultError::NotFound)?;
    Ok(app.vault.without_device(user).await?.ok_or(VaultError::NotFound)?)
}

pub(crate) async fn name_of(app: &App, me: &SignedInDevice) -> Result<String, ApiError> {
    Ok(app.home.person(me.person_id).await?.map_or_else(|| me.username.clone(), |person| person.name))
}

/// Tells somebody what was done with their account. It is done either way.
pub(crate) async fn say(app: &App, user: Uuid, person: Uuid, title: &str, words: &str) {
    if let Err(error) = app.agents.tell(user, person, title, words).await {
        tracing::warn!("Somebody was not told about their account: {error:#}");
    }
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
        let words = format!(
            "{} made you an administrator. You can now invite people under “People”, and change the hub's settings, \
             backups and connections under “Settings”.",
            name_of(&app, &me).await?
        );
        say(&app, user, person, "You're an administrator now", &words).await;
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
    rest(&app, person, user).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The hub does nothing more for an account that was removed, and nobody gets into the groups of this person with another
/// one, unless somebody there says so.
async fn rest(app: &App, person: Uuid, user: Uuid) -> Result<(), ApiError> {
    // Ends what their devices still listen to.
    app.live.tell(To::User(user), DEVICES);
    app.agents.let_go(user);
    app.mail.let_go(user);
    app.sources.set_resting(user, true);
    app.connectors.set_resting(user, true);
    app.private_homes.circles().account_removed(person, user).await?;
    Ok(())
}

async fn restore_account(
    State(app): State<App>,
    me: Administrator,
    Path(person): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let (user, replaced) = app.vault.restore_account(&me, person).await?;
    if let Some(replaced) = replaced {
        rest(&app, person, replaced).await?;
    }
    app.private_homes.circles().account_restored(person, user).await?;
    app.mail.take_up(user).await;
    app.sources.set_resting(user, false);
    app.connectors.set_resting(user, false);
    app.agents.clone().resume(vec![(user, person)]).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Everything that only this account could see goes with it.
async fn delete_account(
    State(app): State<App>,
    me: Administrator,
    Path(person): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let user = app.vault.begin_deleting(&me, person).await?;
    // Goes on if whoever asked for it closes the app in the meantime.
    let deleting = tokio::spawn(async move { erase::account(&app, user).await });
    deleting.await.map_err(anyhow::Error::from)??;
    Ok(StatusCode::NO_CONTENT)
}

async fn invite(
    State(app): State<App>,
    me: Administrator,
    Path(person): Path<Uuid>,
    Json(new): Json<NewInvite>,
) -> Result<(StatusCode, Json<InviteCreated>), ApiError> {
    app.home.person(person).await?.ok_or(VaultError::NotFound)?;
    let (secret, expires_at) = app.vault.join_link(person, new.is_child, me.user_id).await?;
    Ok((StatusCode::CREATED, Json(created(&app, secret, expires_at).await)))
}

async fn created(app: &App, secret: String, expires_at: Timestamp) -> InviteCreated {
    // They may live elsewhere.
    let link = HubLink { place: app.away.place().await.map(short), ..app.about.link(secret) };
    InviteCreated { link: link.to_string(), expires_at }
}

/// People send links to each other, so they should not get longer than they have to be. Whoever finds the hub at a relay
/// hears the rest there.
pub(crate) fn short(place: Place) -> Place {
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

/// Everybody decides for themselves, and whoever looks after them for children and those who have no account. A child says
/// as well what it is called and looks like.
async fn may_decide_for(app: &App, me: &SignedIn, person: Uuid) -> Result<(), ApiError> {
    if person == me.person_id || person == ASSISTANT {
        return Ok(());
    }
    let person = app.home.person(person).await?.ok_or(VaultError::NotFound)?;
    if !app.vault.decides_for(me.user_id, &[person.id]).await?.is_empty() {
        return Ok(());
    }
    let words = match app.vault.account_of(person.id).await? {
        Some(account) if account.role != Role::Child => format!("Only {} can change this", person.name),
        _ => format!("Only people who manage {} can change this", person.name),
    };
    Err(ApiError::new(ProblemCode::NotAllowed, words))
}

/// For what is only up to those who look after somebody, so also not to a child itself.
async fn may_look_after(app: &App, me: &SignedIn, person: Uuid) -> Result<(), ApiError> {
    if app.vault.account_of(person).await?.is_some_and(|account| account.role != Role::Child) {
        return Err(ApiError::new(ProblemCode::NotAllowed, "People with their own account manage their own profile"));
    }
    if person == me.person_id {
        return Err(ApiError::new(ProblemCode::NotAllowed, "Only people who manage you can change this"));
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
    _: Administrator,
    Json(new): Json<NewRestorePoint>,
) -> Result<(StatusCode, Json<RestorePoint>), ApiError> {
    let label = clean_name(&new.label)?;
    // On its own task, so that the copy is finished even if the app hangs up in the meantime.
    let point = tokio::spawn(async move { points.create(&label, RestorePointReason::Manual).await })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(point)))
}

async fn delete_restore_point(
    State(points): State<RestorePoints>,
    _: Administrator,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    points.delete(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore(
    State(points): State<RestorePoints>,
    State(vault): State<Vault>,
    State(home): State<Home>,
    State(live): State<Live>,
    _: Administrator,
    Path(id): Path<Uuid>,
) -> Result<Json<RestorePoint>, ApiError> {
    let replaced = points.restore(id).await?;
    know_everybody(&vault, &home).await.map_err(ApiError::internal)?;
    live.tell_everything(To::Everyone);
    tracing::info!("Went back to restore point {id}");
    Ok(Json(replaced))
}
